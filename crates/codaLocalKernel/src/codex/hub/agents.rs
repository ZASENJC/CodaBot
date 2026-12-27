//! 子代理与后台命令。Codex 把每个子代理放在自己的线程里，事件和授权请求走同一条连接；
//! 这里把它们归到启动它的会话，整理成任务清单。

use super::super::mapper::{agentLabel, modelLabel, turnFailure};
use super::*;
use crate::acp::api::{AcpTask, AcpTaskKind, AcpTaskStatus};
use crate::parts::{activityOf, clip, finishTask, headline};

const taskLimit: usize = 100;
const stopTimeout: Duration = Duration::from_secs(5);

/// 改一个线程之后各回合的权限；正在跑的那一轮不受影响。
pub(super) async fn updatePolicy(conn: &AcpConnection, threadId: &str, preset: &str) -> Result<Value, JsonRpcError> {
    let (_, approval, sandbox) = presetToCodexPolicy(preset);
    let params = json!({ "threadId": threadId, "approvalPolicy": approval, "sandboxPolicy": sandbox });
    conn.request("thread/settings/update", params, Some(rpcTimeout)).await
}

impl SessionState {
    pub(super) fn agentsOpen(&self) -> bool {
        self.tasks.iter().any(|task| task.kind == AcpTaskKind::Agent && task.status.open())
    }

    /// 没有进行中的回合，但子代理或后台命令还在跑。
    pub(super) fn inBackground(&self) -> bool {
        !self.running && self.tasks.iter().any(|task| task.status.open())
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
    fn registerAgent(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, threadId: &str, fill: impl FnOnce(&mut AcpTask)) {
        let (fresh, preset) = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if !sess.tasks.iter().any(|task| task.id == threadId) {
                sess.addTask(AcpTask::new(threadId, AcpTaskKind::Agent, nowMs()));
            }
            let fresh = !sess.agents.contains_key(threadId);
            sess.agents.entry(threadId.to_owned()).or_default();
            // 它的权限随分派它的回合来；回合中途改过权限的，要另外改成现在的。
            (fresh, (sess.turnPreset != sess.preset).then(|| sess.preset.clone()))
        };
        self.touchTask(sessionId, threadId, fill);
        if !fresh {
            return;
        }
        let (hub, conn) = (self.clone(), conn.clone());
        let (sessionId, threadId) = (sessionId.to_owned(), threadId.to_owned());
        tokio::spawn(async move {
            if let Some(preset) = preset
                && let Err(error) = updatePolicy(&conn, &threadId, &preset).await
            {
                tracing::warn!(code = error.code, "新派的 Codex 子代理没有换成会话现在的权限");
            }
            // 名字与类型只在线程信息里有。
            let params = json!({ "threadId": threadId, "includeTurns": false });
            let Ok(found) = conn.request("thread/read", params, Some(rpcTimeout)).await else { return };
            let thread = &found["thread"];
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
                    self.registerAgent(conn, sessionId, id, |task| fill(task, title));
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
                    self.registerAgent(conn, sessionId, id, |task| fill(task, label));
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
                self.registerAgent(conn, &owner, threadId, |_| {});
                owner
            }
        };
        match method {
            "turn/started" => {
                let stopped = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(&sessionId) else { return };
                    sess.agents.insert(threadId.to_owned(), turn["id"].as_str().map(str::to_owned));
                    turn["rootTurnId"].as_str().is_some_and(|root| sess.stoppedTurn.as_deref() == Some(root))
                };
                self.touchTask(&sessionId, threadId, |task| {
                    task.status = AcpTaskStatus::Running;
                    task.endedAt = None;
                });
                if stopped {
                    let hub = self.clone();
                    tokio::spawn(async move { hub.stopAgents(&sessionId).await });
                }
            }
            "turn/completed" => {
                if let Some(turnId) = self.sessions.lock().get_mut(&sessionId).and_then(|sess| sess.agents.get_mut(threadId)) {
                    *turnId = None;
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
                    sess.agents.iter().filter_map(|(id, turn)| Some((id.clone(), turn.clone()?))).collect();
                (sess.conn.clone().filter(|conn| !conn.isClosed()), running)
            };
            let Some(conn) = conn.filter(|_| !running.is_empty()) else { return };
            for (threadId, turnId) in running {
                self.stopThread(&conn, sessionId, &threadId, &turnId).await;
            }
            tokio::time::sleep(interruptGap * 3).await;
        }
    }

    /// 中断一个子代理的回合，并结束它留在后台的命令。
    pub(super) async fn stopThread(&self, conn: &AcpConnection, sessionId: &str, threadId: &str, turnId: &str) {
        let params = json!({ "threadId": threadId, "turnId": turnId });
        if conn.request("turn/interrupt", params, Some(stopTimeout)).await.is_ok()
            && let Some(turn) = self.sessions.lock().get_mut(sessionId).and_then(|sess| sess.agents.get_mut(threadId))
            && turn.as_deref() == Some(turnId)
        {
            *turn = None;
        }
        let _ = conn.request("thread/backgroundTerminals/clean", json!({ "threadId": threadId }), Some(stopTimeout)).await;
        self.closeTask(sessionId, threadId);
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
