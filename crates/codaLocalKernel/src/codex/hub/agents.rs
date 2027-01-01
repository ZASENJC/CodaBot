//! 子代理与后台命令。Codex 把每个子代理放在自己的线程里，事件和授权请求走同一条连接；
//! 这里把它们归到启动它的会话，整理成任务清单。

use super::super::mapper::{defaultPreset, agentLabel, modelLabel, turnFailure};
use super::*;
use crate::acp::api::{AcpTask, AcpTaskKind, AcpTaskStatus};
use crate::parts::{activityOf, clip, errorNotice, finishTask, headline};

const taskLimit: usize = 100;
const stopTimeout: Duration = Duration::from_secs(5);

pub(super) struct AgentThread {
    pub(super) turnId: Option<String>,
    /// 回合启动时允许的权限，晚到的线程信息也按这一轮判断。
    turnPreset: String,
    /// multi-agent v2 由 Codex 管理，不能直接发 thread/settings/update。
    managed: bool,
    parentId: Option<String>,
    inherited: String,
}

impl AgentThread {
    fn outdatedTurn(&self) -> Option<&str> {
        self.turnId.as_deref().filter(|_| self.exceeds(&self.turnPreset))
    }

    /// 已驻留的 v2 子代理可能仍用分派时的沙盒，收紧权限后不能让它按旧权限继续做事。
    pub(super) fn exceeds(&self, preset: &str) -> bool {
        self.managed && self.inherited != preset && match preset {
            askPreset | stepPreset => true,
            "read-only" => !matches!(self.inherited.as_str(), askPreset | stepPreset),
            defaultPreset => matches!(self.inherited.as_str(), nativePreset | "workspace-auto" | fullAccessPreset),
            "workspace-auto" => matches!(self.inherited.as_str(), nativePreset | fullAccessPreset),
            _ => false,
        }
    }
}

/// 改一个线程之后各回合的权限；正在跑的那一轮不受影响。
pub(super) async fn updatePolicy(conn: &AcpConnection, threadId: &str, preset: &str) -> Result<Value, JsonRpcError> {
    let mut params = json!({ "threadId": threadId });
    // 从内核默认切换失败时，已改过的子线程仍须撤回 never，保守恢复为按需询问。
    let (_, sandbox) = applyApprovalPolicy(&mut params, if preset == nativePreset { defaultPreset } else { preset });
    params["sandboxPolicy"] = sandbox;
    conn.request("thread/settings/update", params, Some(rpcTimeout)).await
}

impl SessionState {
    /// 通知和 thread/read 可能晚于首个回合。后台子代理派出的任务继承父线程的沙盒。
    fn describeAgent(&mut self, id: &str, parent: Option<&str>, managed: bool) -> Vec<(String, String)> {
        let mut stops = Vec::new();
        let inherited = parent.and_then(|key| self.agents.get(key)).map(|agent| agent.inherited.clone());
        let Some(agent) = self.agents.get_mut(id) else { return stops };
        if let Some(parent) = parent {
            agent.parentId = Some(parent.to_owned());
        }
        let preset = inherited.unwrap_or_else(|| agent.inherited.clone());
        let mut apply = |key: &str, agent: &mut AgentThread| {
            let outdated = agent.outdatedTurn().is_some();
            agent.managed |= key == id && managed;
            agent.inherited.clone_from(&preset);
            if !outdated && let Some(turn) = agent.outdatedTurn() {
                stops.push((key.to_owned(), turn.to_owned()));
            }
        };
        apply(id, agent);
        // 父线程可能比下级更晚登记。只向权限有变化的下级继续传递，同步复核已经启动的回合。
        let mut parents = vec![id.to_owned()];
        while let Some(parent) = parents.pop() {
            for (key, child) in &mut self.agents {
                if child.parentId.as_deref() == Some(&parent) && child.inherited != preset {
                    apply(key, child);
                    parents.push(key.clone());
                }
            }
        }
        stops
    }

    pub(super) fn hasAgentTurn(&self) -> bool {
        self.agents.values().any(|agent| agent.turnId.is_some())
    }

    pub(super) fn agentsOpen(&self) -> bool {
        self.hasAgentTurn() || self.tasks.iter().any(|task| task.kind == AcpTaskKind::Agent && task.status.open())
    }

    /// 没有进行中的回合，但子代理或后台命令还在跑。
    pub(super) fn inBackground(&self) -> bool {
        !self.running && (self.hasAgentTurn() || self.tasks.iter().any(|task| task.status.open()))
    }

    /// 主会话还在后台跑的命令。
    fn openJobs(&self) -> Vec<String> {
        let open = self.tasks.iter().filter(|task| task.kind == AcpTaskKind::Job && task.status.open());
        open.map(|task| task.id.clone()).collect()
    }

    fn addTask(&mut self, task: AcpTask) {
        if self.tasks.len() >= taskLimit
            && let Some(at) = self.tasks.iter().position(|old| !old.status.open())
        {
            // 只清任务清单，`agents` 照旧记着：线程还能接着用，改权限时不能漏掉。
            self.tasks.remove(at);
        }
        self.tasks.push(task);
    }

    /// 进程已退出：还没结束的都算停止，返回改动过的。
    pub(super) fn dropTasks(&mut self) -> Vec<AcpTask> {
        self.agents.clear();
        self.commands.clear();
        self.background = false;
        let open = self.tasks.iter_mut().filter(|task| task.status.open());
        open.map(|task| {
            task.status = AcpTaskStatus::Stopped;
            task.endedAt = Some(nowMs());
            task.activity = None;
            task.clone()
        })
        .collect()
    }
}

impl CodexHub {
    /// 返回是否实际改动，失败回滚时只还原写入过的线程。调用方持有会话加载锁。
    pub(super) async fn updateAgentPolicy(self: &Arc<Self>, conn: &Arc<AcpConnection>, sid: &str, id: &str, preset: &str) -> Result<bool, JsonRpcError> {
        if self.sessions.lock().get(sid).and_then(|s| s.agents.get(id)).is_none_or(|agent| agent.managed) {
            return Ok(false);
        }
        match updatePolicy(conn, id, preset).await {
            Ok(_) => Ok(true),
            Err(e) if e.message.starts_with("thread not found") => Ok(false),
            // 旧版或首个通知早于 thread/read 时可能还不知道线程能力。只认子线程上的精确拒绝。
            Err(e) if e.code == -32600 && e.message == "direct app-server input is not allowed for multi-agent v2 sub-agents" => {
                let outdated = self.sessions.lock().get_mut(sid).map(|s| s.describeAgent(id, None, true)).unwrap_or_default();
                for (key, turn) in outdated {
                    self.stopOutdated(conn, sid, &key, turn);
                }
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// 子代理线程归哪个会话。
    pub(super) fn agentOwner(&self, threadId: &str) -> Option<String> {
        let sessions = self.sessions.lock();
        sessions.values().find(|sess| sess.agents.contains_key(threadId)).map(|sess| sess.sessionId.clone())
    }

    /// 授权卡上显示的子代理名字；主会话自己的请求为空。
    pub(super) fn agentName(&self, sessionId: &str, threadId: &str) -> Option<String> {
        let sessions = self.sessions.lock();
        let task = sessions.get(sessionId)?.tasks.iter().find(|task| task.id == threadId)?;
        let name = task.name.clone().filter(|name| !name.is_empty());
        Some(name.or_else(|| Some(task.title.clone()).filter(|title| !title.is_empty())).unwrap_or_else(|| "子代理".to_owned()))
    }

    /// 改一条任务并通知页面；没有变化就不发。
    pub(super) fn touchTask(&self, sessionId: &str, taskId: &str, change: impl FnOnce(&mut AcpTask)) {
        let task = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            let Some(task) = sess.tasks.iter_mut().find(|task| task.id == taskId) else { return };
            let before = task.clone();
            change(task);
            if *task == before {
                return;
            }
            task.clone()
        };
        self.announceTask(sessionId, task);
    }

    pub(super) fn announceTask(&self, sessionId: &str, task: AcpTask) {
        self.broadcast(AcpStreamEvent::Task { sessionId: sessionId.to_owned(), task });
        self.syncBackground(sessionId);
    }

    /// 「后台仍在执行」变了就告诉页面。
    pub(super) fn syncBackground(&self, sessionId: &str) {
        let background = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            let next = sess.inBackground();
            if sess.background == next {
                return;
            }
            sess.background = next;
            next
        };
        self.broadcast(AcpStreamEvent::SessionUpdated {
            sessionId: sessionId.to_owned(),
            background: Some(background),
            title: None,
            configOptions: None,
            commands: None,
            running: None,
            usage: None,
            contextUsage: None,
            plan: None,
            focus: None,
            router: None,
            browserSessionId: None,
        });
    }

    /// 登记一个子代理线程，已登记过的只补信息。
    fn registerAgent(
        self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, threadId: &str,
        parent: Option<&str>, managed: bool, fill: impl FnOnce(&mut AcpTask),
    ) {
        let (fresh, outdated) = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if threadId.is_empty() || sess.threadId.as_deref() == Some(threadId) {
                return;
            }
            if !sess.tasks.iter().any(|task| task.id == threadId) {
                sess.addTask(AcpTask::new(threadId, AcpTaskKind::Agent, nowMs()));
            }
            let fresh = if let std::collections::hash_map::Entry::Vacant(slot) = sess.agents.entry(threadId.to_owned()) {
                let inherited = sess.turnPreset.clone();
                slot.insert(AgentThread { turnId: None, turnPreset: String::new(), managed, parentId: None, inherited });
                true
            } else { false };
            (fresh, sess.describeAgent(threadId, parent, managed))
        };
        self.touchTask(sessionId, threadId, fill);
        for (key, turn) in outdated {
            self.stopOutdated(conn, sessionId, &key, turn);
        }
        if !fresh {
            return;
        }
        let (hub, conn) = (self.clone(), conn.clone());
        let (sessionId, threadId) = (sessionId.to_owned(), threadId.to_owned());
        tokio::spawn(async move {
            // 复用取名字的请求识别线程能力。等待期间主人可能又切了权限，拿锁后只读最新选择。
            let params = json!({ "threadId": threadId, "includeTurns": false });
            let found = conn.request("thread/read", params, Some(rpcTimeout)).await.unwrap_or_default();
            let thread = &found["thread"];
            let lock = hub.sessionLoadLocks.get(&sessionId);
            let _guard = lock.lock().await;
            let (preset, outdated) = {
                let mut sessions = hub.sessions.lock();
                let Some(sess) = sessions.get_mut(&sessionId) else { return };
                if !sess.conn.as_ref().is_some_and(|live| Arc::ptr_eq(live, &conn)) {
                    return;
                }
                let managed = thread["canAcceptDirectInput"] == false;
                let outdated = sess.describeAgent(&threadId, thread["parentThreadId"].as_str(), managed);
                let Some(agent) = sess.agents.get(&threadId) else { return };
                let preset = (agent.inherited != sess.preset && !agent.managed).then(|| sess.preset.clone());
                (preset, outdated)
            };
            for (key, turn) in outdated {
                hub.stopOutdated(&conn, &sessionId, &key, turn);
            }
            if let Some(preset) = preset
                && let Err(error) = hub.updateAgentPolicy(&conn, &sessionId, &threadId, &preset).await
            {
                tracing::warn!(code = error.code, "新派的 Codex 子代理没有换成会话现在的权限");
            }
            let word = |key: &str| thread[key].as_str().map(str::trim).filter(|text| !text.is_empty());
            let name = word("agentNickname").or_else(|| word("agentRole")).map(str::to_owned);
            hub.touchTask(&sessionId, &threadId, |task| {
                task.name = task.name.take().or(name);
                if task.title.is_empty() {
                    task.title = headline(word("preview").unwrap_or_default());
                }
                task.model = task.model.take().or_else(|| modelLabel(&thread["model"]));
            });
        });
    }

    /// 从工具条目里认出子代理。`parent` 是分派它的子代理，由主会话分派时为空。
    pub(super) fn trackAgents(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, item: &Value, parent: Option<&str>) {
        let itemId = item["id"].as_str().filter(|id| !id.is_empty());
        let fill = |task: &mut AcpTask, title: String| {
            task.toolCallId = task.toolCallId.take().or_else(|| itemId.map(str::to_owned));
            task.parentId = task.parentId.take().or_else(|| parent.map(str::to_owned));
            task.model = task.model.take().or_else(|| modelLabel(&item["model"]));
            if !title.is_empty() {
                task.title = title;
            }
        };
        match item["type"].as_str() {
            Some("collabAgentToolCall") if item["tool"] == "spawnAgent" => {
                for id in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let title = headline(item["prompt"].as_str().unwrap_or_default());
                    self.registerAgent(conn, sessionId, id, parent, false, |task| fill(task, title));
                }
            }
            Some("collabAgentToolCall") => {
                for (id, state) in item["agentsStates"].as_object().into_iter().flatten() {
                    let status = match state["status"].as_str() {
                        Some("completed" | "shutdown") => AcpTaskStatus::Completed,
                        Some("errored" | "notFound") => AcpTaskStatus::Failed,
                        Some("interrupted") => AcpTaskStatus::Stopped,
                        _ => continue,
                    };
                    self.touchTask(sessionId, id, |task| {
                        if task.status.open() {
                            finishTask(task, status, state["message"].as_str());
                        }
                    });
                }
            }
            Some("subAgentActivity") => {
                let Some(id) = item["agentThreadId"].as_str() else { return };
                if item["kind"] == "started" {
                    let label = agentLabel(item["agentPath"].as_str().unwrap_or_default());
                    self.registerAgent(conn, sessionId, id, parent, true, |task| fill(task, label));
                }
            }
            _ => {}
        }
    }

    /// 子代理线程上的通知。它的第一个回合可能先于「已启动」到达，按根回合认出属于哪个会话。
    pub(super) fn onAgentEvent(self: &Arc<Self>, conn: &Arc<AcpConnection>, threadId: &str, method: &str, params: &Value) {
        let turn = &params["turn"];
        let sessionId = match self.agentOwner(threadId) {
            Some(owner) => owner,
            None => {
                let Some(root) = turn["rootTurnId"].as_str().filter(|_| method == "turn/started") else { return };
                let owner = self
                    .sessions
                    .lock()
                    .values()
                    .find(|sess| sess.lastTurnId.as_deref() == Some(root))
                    .map(|sess| sess.sessionId.clone());
                let Some(owner) = owner else { return };
                self.registerAgent(conn, &owner, threadId, None, false, |_| {});
                owner
            }
        };
        match method {
            "turn/started" => {
                let (stopped, outdated) = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(&sessionId) else { return };
                    let Some(agent) = sess.agents.get_mut(threadId) else { return };
                    agent.turnId = turn["id"].as_str().map(str::to_owned);
                    let root = turn["rootTurnId"].as_str();
                    let stopped = root.is_some() && root == sess.stoppedTurn.as_deref();
                    // 当轮中新派的子代理跟随该轮。后续回合唤醒旧子代理时才核对新沙盒。
                    let sameTurn = sess.running && root.is_some() && root == sess.activeTurnId.as_deref();
                    agent.turnPreset.clone_from(if sameTurn { &sess.turnPreset } else { &sess.preset });
                    (stopped, agent.outdatedTurn().map(str::to_owned))
                };
                self.touchTask(&sessionId, threadId, |task| {
                    task.status = AcpTaskStatus::Running;
                    task.endedAt = None;
                });
                if stopped {
                    let hub = self.clone();
                    tokio::spawn(async move { hub.stopAgents(&sessionId).await });
                } else if let Some(turnId) = outdated {
                    self.stopOutdated(conn, &sessionId, threadId, turnId);
                }
            }
            "turn/completed" => {
                if let Some(agent) = self.sessions.lock().get_mut(&sessionId).and_then(|sess| sess.agents.get_mut(threadId)) {
                    if agent.turnId.is_some() && turn["id"].as_str() != agent.turnId.as_deref() {
                        return;
                    }
                    agent.turnId = None;
                }
                self.cancelPending(|_, asker| asker == threadId);
                let answer = turn["items"].as_array().into_iter().flatten().rev().find_map(assistantText).map(str::to_owned);
                self.touchTask(&sessionId, threadId, |task| match turn["status"].as_str() {
                    Some("failed") => finishTask(task, AcpTaskStatus::Failed, turnFailure(&turn["error"]).as_deref()),
                    Some("interrupted") => finishTask(task, AcpTaskStatus::Stopped, None),
                    _ => finishTask(task, AcpTaskStatus::Completed, answer.as_deref()),
                });
            }
            "thread/status/changed" => {
                let flags = params["status"]["activeFlags"].as_array().map(Vec::as_slice).unwrap_or_default();
                let waiting = flags.iter().any(|flag| flag == "waitingOnApproval" || flag == "waitingOnUserInput");
                self.touchTask(&sessionId, threadId, |task| {
                    if task.status.open() {
                        task.status = if waiting { AcpTaskStatus::Waiting } else { AcpTaskStatus::Running };
                    }
                });
            }
            "item/started" => {
                let Some(tool) = mapItemToToolCall(&params["item"], false) else { return };
                self.touchTask(&sessionId, threadId, |task| {
                    task.activity = Some(activityOf(&tool));
                    task.toolUses = Some(task.toolUses.unwrap_or(0) + 1);
                });
                if params["item"]["type"] == "fileChange"
                    && let Some(sess) = self.sessions.lock().get_mut(&sessionId)
                {
                    sess.agentEdits.insert(tool.toolCallId.clone(), tool);
                }
            }
            "item/completed" => {
                let item = &params["item"];
                if let Some(id) = item["id"].as_str().filter(|_| item["type"] == "fileChange")
                    && let Some(sess) = self.sessions.lock().get_mut(&sessionId)
                {
                    sess.agentEdits.remove(id);
                }
                self.trackAgents(conn, &sessionId, item, Some(threadId));
                if let Some(text) = assistantText(item) {
                    self.touchTask(&sessionId, threadId, |task| {
                        task.activity = Some(headline(text));
                        task.result = Some(clip(text));
                    });
                }
            }
            "thread/tokenUsage/updated" => {
                if let Some(total) = params["tokenUsage"]["total"]["totalTokens"].as_u64() {
                    self.touchTask(&sessionId, threadId, |task| task.tokens = Some(total));
                }
            }
            _ => {}
        }
    }

    /// 跟踪主会话的命令；转到后台的那些在结束时收尾。
    pub(super) fn trackCommand(&self, sessionId: &str, item: &Value, finished: bool) {
        let Some(id) = item["id"].as_str().filter(|_| item["type"] == "commandExecution") else { return };
        if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
            if finished {
                sess.commands.remove(id);
            } else {
                sess.commands.insert(id.to_owned(), false);
            }
        }
        if finished {
            let failed = item["exitCode"].as_i64().is_some_and(|code| code != 0) || item["status"] == "failed";
            self.touchTask(sessionId, id, |task| {
                if task.status.open() {
                    finishTask(task, if failed { AcpTaskStatus::Failed } else { AcpTaskStatus::Completed }, None);
                }
            });
        }
    }

    /// 模型又请求了一轮，或回合已结束：还没停的命令算转到后台。
    pub(super) fn settleCommands(&self, sessionId: &str, turnEnded: bool) {
        let moved: Vec<AcpTask> = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            let mut left = Vec::new();
            sess.commands.retain(|id, seen| {
                let background = turnEnded || *seen;
                *seen = true;
                if background {
                    left.push(id.clone());
                }
                !background
            });
            let tools: Vec<_> = left.iter().filter_map(|id| findToolCall(&sess.messages, id)).collect();
            let mut moved = Vec::with_capacity(tools.len());
            for tool in tools {
                let mut task = AcpTask::new(&tool.toolCallId, AcpTaskKind::Job, tool.startedAt.unwrap_or_else(nowMs));
                task.title = tool.title;
                task.toolCallId = Some(tool.toolCallId);
                sess.addTask(task.clone());
                moved.push(task);
            }
            moved
        };
        for task in moved {
            self.announceTask(sessionId, task);
        }
    }

    /// 任务已经不在内核里：标成停止。
    pub(super) fn closeTask(&self, sessionId: &str, id: &str) {
        self.touchTask(sessionId, id, |task| {
            if task.status.open() {
                finishTask(task, AcpTaskStatus::Stopped, None);
            }
        });
    }

    /// 停下会话名下还在跑的子代理：Codex 停主回合时不管它们，停的过程中新冒出来的也一并停。
    pub(super) async fn stopAgents(&self, sessionId: &str) {
        for _ in 0..10 {
            let (conn, running) = {
                let sessions = self.sessions.lock();
                let Some(sess) = sessions.get(sessionId) else { return };
                let running: Vec<(String, String)> =
                    sess.agents.iter().filter_map(|(id, agent)| Some((id.clone(), agent.turnId.clone()?))).collect();
                (sess.conn.clone().filter(|conn| !conn.isClosed()), running)
            };
            let Some(conn) = conn.filter(|_| !running.is_empty()) else { return };
            for (threadId, turnId) in running {
                self.stopThread(&conn, sessionId, &threadId, &turnId).await;
            }
            tokio::time::sleep(interruptGap * 3).await;
        }
    }

    fn stopOutdated(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, threadId: &str, turn: String) {
        let (hub, conn, sid, id) = (self.clone(), conn.clone(), sessionId.to_owned(), threadId.to_owned());
        tokio::spawn(async move { hub.stopThread(&conn, &sid, &id, &turn).await });
    }

    /// 中断一个子代理的回合，并结束它留在后台的命令。
    pub(super) async fn stopThread(&self, conn: &Arc<AcpConnection>, sessionId: &str, threadId: &str, turnId: &str) {
        let params = json!({ "threadId": threadId, "turnId": turnId });
        let stopped = match conn.request("turn/interrupt", params, Some(stopTimeout)).await {
            Ok(_) => true,
            Err(e) => e.code == -32600 && e.message.starts_with("thread not found"),
        };
        let stillOutdated = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if !sess.conn.as_ref().is_some_and(|live| Arc::ptr_eq(live, conn)) {
                return;
            }
            let Some(agent) = sess.agents.get_mut(threadId) else { return };
            if agent.turnId.as_deref().is_some_and(|id| id != turnId) {
                return;
            }
            if stopped {
                agent.turnId = None;
            }
            agent.outdatedTurn() == Some(turnId)
        };
        // 只能在旧权限回合仍活跃、连接也未更换时关闭进程。普通的手动停止失败不影响其他会话。
        if stillOutdated && !conn.isClosed() {
            let message = "无法中断仍在使用旧权限的子代理，正在关闭该 Codex 进程。共用此进程的会话也会中断。";
            self.pushPart(sessionId, errorNotice(format!("error-{turnId}"), message, None));
            self.stopConnection(conn.clone());
            return;
        }
        if stopped {
            self.closeTask(sessionId, threadId);
        }
        let _ = conn.request("thread/backgroundTerminals/clean", json!({ "threadId": threadId }), Some(stopTimeout)).await;
    }

    /// 退出完全访问时结束各线程留在后台的命令：它们是按完全访问起的，改了权限也约束不到。
    /// 做完的子代理留下的命令不在任务清单里，所以每个线程都清一遍；已经退出的线程会报错，不用管。
    pub(super) async fn clearTerminals(&self, conn: &AcpConnection, sessionId: &str, threads: impl Iterator<Item = &String>) {
        for threadId in threads {
            let _ = conn.request("thread/backgroundTerminals/clean", json!({ "threadId": threadId }), Some(stopTimeout)).await;
        }
        let jobs = self.sessions.lock().get(sessionId).map(SessionState::openJobs).unwrap_or_default();
        for id in jobs {
            self.closeTask(sessionId, &id);
        }
    }

    /// 结束主会话留在后台的命令。
    pub(super) async fn stopJobs(&self, sessionId: &str) -> Result<(), AcpError> {
        let (conn, threadId, jobs) = {
            let sessions = self.sessions.lock();
            let Some(sess) = sessions.get(sessionId) else { return Ok(()) };
            (sess.conn.clone().filter(|conn| !conn.isClosed()), sess.threadId.clone(), sess.openJobs())
        };
        let (Some(conn), Some(threadId)) = (conn, threadId) else { return Ok(()) };
        if jobs.is_empty() {
            return Ok(());
        }
        actions::request(&conn, "thread/backgroundTerminals/clean", json!({ "threadId": threadId })).await?;
        for id in jobs {
            self.closeTask(sessionId, &id);
        }
        Ok(())
    }
}
