//! `dsh` 会话里 ACP 说不清的部分：内核自己接着做的回合、子代理与后台任务、提问与计划、目标、压缩、重试和斜线命令。
//! 都来自随附插件的上报（`assets/dsh/codaSession.mjs`），按不可信数据逐项取用。

use super::session::{Closing, Settlement, TurnEnd};
use super::*;
use crate::acp::api::{
    AcpContextUsage, AcpDiffBlock, AcpGoal, AcpMessagePart, AcpNotice, AcpNoticeKind, AcpPlanEntry, AcpRetry,
    AcpSlashCommand, AcpTask, AcpTaskKind, AcpTaskStatus, AcpUsage,
};
use crate::acp::dshView::{self, agentLabel, commandNotice, compactFailure, notice, ownCommands, plainFailure, wakeNotice, word};
use crate::acp::mapper::acpToolLane;
use crate::acp::prompt::plainTitle;
use crate::parts::{
    QuestionMeta, activityOf, clip, compactNotice, finishTask, headline, placePart, questionForm, readAnswers,
    unsentNotice,
};

/// 停下后等这么久再结束回合：目标的下一轮、排着的消息会马上接着开始。
const settleGap: Duration = Duration::from_millis(150);
/// 回合一直没等到「停下」的上报时去核对一次，免得上报丢了就永远不结束。
const firstCheck: Duration = Duration::from_secs(3);
const checkGap: Duration = Duration::from_secs(30);
/// 授权卡等它的理由这么久：理由走插件，授权请求走 ACP，先后不定。
const reasonGap: Duration = Duration::from_millis(200);
const openTimeout: Duration = Duration::from_secs(4);
pub(super) const askTimeout: Duration = Duration::from_secs(10);
const taskLimit: usize = 100;
const reasonLimit: usize = 64;

/// 提问怎么答复。
pub(super) enum ElicitReply {
    /// ACP 的表单，按协议回这个请求。
    Rpc(Value),
    /// Grok 的原生提问与计划审批使用独立的回执格式。
    Grok(Value, grok::Question),
    /// 插件转来的提问，答案经插件交回。
    Questions(Vec<QuestionMeta>),
    /// 计划确认：题目编号，以及「同意」「继续规划」两个选项的原文。
    Plan { questionId: String, approve: String, revise: String },
}

impl ElicitReply {
    /// 交给插件的答案；主人关掉提问时为空。
    pub(super) fn answers(&self, action: &str, content: Option<&Value>) -> Result<Option<Value>, AcpError> {
        if action != "accept" {
            return Ok(None);
        }
        // `custom` 只要出现就算主人另写了话，没写时连字段也不能带。
        let answer = |id: &str, selected: &[String], written: Option<&str>| match written {
            Some(text) => json!({ "id": id, "selected": selected, "custom": text }),
            None => json!({ "id": id, "selected": selected }),
        };
        Ok(match self {
            Self::Rpc(_) => None,
            Self::Grok(_, question) => Some(question.answer(content)?),
            Self::Questions(metas) => {
                let answers = readAnswers(metas, content).into_iter();
                Some(answers.map(|a| answer(a.questionId, &a.selected, a.written.as_deref())).collect())
            }
            Self::Plan { questionId, approve, revise } => {
                let word = |key: &str| content.and_then(|content| content[key].as_str()).map(str::trim);
                let (selected, feedback) = match word("decision") {
                    Some("approve") => (approve, None),
                    Some("revise") => (revise, word("feedback").filter(|text| !text.is_empty())),
                    _ => return Err(AcpError::bad("ACP_ELICIT_ACTION_INVALID", "无效的计划答复")),
                };
                Some(json!([answer(questionId, std::slice::from_ref(selected), feedback)]))
            }
        })
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

/// 把插件或 `dsh` 说的失败原因转成接口错误。
pub(super) fn dshFailure(reason: String) -> AcpError {
    AcpError::badGateway("DSH_ACTION_FAILED", reason)
}

/// 只带一两项变化的会话更新。
#[derive(Default)]
struct Changes {
    title: Option<String>,
    configOptions: Option<Vec<AcpConfigOption>>,
    commands: Option<Vec<AcpSlashCommand>>,
    usage: Option<AcpUsage>,
    contextUsage: Option<AcpContextUsage>,
    plan: Option<Vec<AcpPlanEntry>>,
}

impl Changes {
    fn event(self, sessionId: &str) -> AcpStreamEvent {
        AcpStreamEvent::SessionUpdated {
            sessionId: sessionId.to_owned(),
            title: self.title,
            configOptions: self.configOptions,
            commands: self.commands,
            running: None,
            usage: self.usage,
            contextUsage: self.contextUsage,
            plan: self.plan,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        }
    }
}

/// 放一条提示进消息流；编号相同的原地替换。
fn show(state: &mut SessionState, out: &mut Vec<AcpStreamEvent>, notice: AcpNotice) {
    let part = AcpMessagePart::Notice(notice);
    placePart(&mut state.messages, part.clone());
    out.push(AcpStreamEvent::TurnPart { sessionId: state.sessionId.clone(), part });
}

fn todoSteps(todos: &Value) -> Vec<AcpPlanEntry> {
    rows(todos)
        .filter_map(|todo| {
            let status = match todo["status"].as_str()? {
                "completed" => "done",
                "cancelled" => "skipped",
                "in_progress" => "in_progress",
                _ => "pending",
            };
            Some(AcpPlanEntry { title: word(&todo["content"])?.to_owned(), status: status.to_owned(), priority: None })
        })
        .collect()
}

fn goalFrom(goal: &Value) -> Option<AcpGoal> {
    let status = match goal["phase"].as_str()? {
        "active" if goal["armed"] == true => "active",
        // 停止或重新打开后目标还在，但不会自己接着跑。
        "active" | "paused" => "paused",
        "blocked" => "blocked",
        "complete" => "complete",
        _ => return None,
    };
    let reason = match goal["reason"].as_str() {
        Some("round-limit") => Some("已达到轮数上限".to_owned()),
        code => word(&goal["message"]).or(code).map(str::to_owned),
    };
    Some(AcpGoal {
        objective: word(&goal["objective"])?.to_owned(),
        status: status.to_owned(),
        tokenBudget: None,
        tokensUsed: None,
        timeUsedSeconds: None,
        rounds: goal["rounds"].as_u64(),
        maxRounds: goal["maxRounds"].as_u64(),
        reason: reason.filter(|_| status == "blocked"),
    })
}

fn endOf(end: &Value) -> Option<TurnEnd> {
    let kind = end["kind"].as_str()?;
    if kind != "error" {
        return Some(TurnEnd::Stopped(dshView::stopReason(kind).to_owned()));
    }
    let message = plainFailure(end["error"]["message"].as_str().unwrap_or_default());
    Some(TurnEnd::Failed { message, code: word(&end["error"]["code"]).map(str::to_owned) })
}

/// 找到或登记一个任务。太多时先丢掉最早结束的。
fn taskOf<'a>(tasks: &'a mut Vec<AcpTask>, id: &str, kind: AcpTaskKind, startedAt: u64) -> &'a mut AcpTask {
    let at = tasks.iter().position(|task| task.id == id).unwrap_or_else(|| {
        if tasks.len() >= taskLimit
            && let Some(old) = tasks.iter().position(|task| !task.status.open())
        {
            tasks.remove(old);
        }
        tasks.push(AcpTask::new(id, kind, startedAt));
        tasks.len() - 1
    });
    &mut tasks[at]
}

fn applyAgent(state: &mut SessionState, data: &Value, out: &mut Vec<AcpStreamEvent>) {
    let Some(id) = word(&data["id"]) else { return };
    let at = data["at"].as_u64().unwrap_or_else(nowMs);
    let task = taskOf(&mut state.tasks, id, AcpTaskKind::Agent, data["startedAt"].as_u64().unwrap_or(at));
    if let Some(label) = word(&data["label"]) {
        task.title = headline(label);
    }
    for (slot, key) in [(&mut task.name, "name"), (&mut task.parentId, "parentId"), (&mut task.toolCallId, "callId")] {
        if let Some(text) = word(&data[key]) {
            *slot = Some(text.to_owned());
        }
    }
    if data["running"] == true {
        task.status = AcpTaskStatus::Running;
        task.endedAt = None;
    }
    if let Some(name) = word(&data["tool"]["name"]) {
        let args = data["tool"]["arguments"].as_str().and_then(|raw| serde_json::from_str(raw).ok());
        task.activity = Some(activityOf(&dshView::call(name, args.unwrap_or(Value::Null), &state.directory)));
        task.toolUses = Some(task.toolUses.unwrap_or(0) + 1);
    }
    if let Some(text) = word(&data["text"]) {
        task.activity = Some(headline(text));
        task.result = Some(clip(text));
    }
    if let Some(usage) = dshView::usage(&data["usage"]) {
        task.tokens = Some(task.tokens.unwrap_or(0) + usage.totalTokens);
    }
    if data["running"] == false {
        let (status, reason) = match data["end"]["kind"].as_str() {
            Some("error") => (AcpTaskStatus::Failed, data["end"]["error"]["message"].as_str().map(plainFailure)),
            Some("aborted" | "interrupted" | "blocked") => (AcpTaskStatus::Stopped, None),
            _ => (AcpTaskStatus::Completed, None),
        };
        finishTask(task, status, reason.as_deref());
    }
    let refused = word(&data["refused"]["tool"]).map(|tool| {
        task.activity = Some(format!("{tool} 没有获准"));
        let who = task.name.as_deref().unwrap_or(&task.title);
        let text = format!("子代理「{who}」要用 {tool}，dsh 不让子代理申请授权，已拒绝");
        let reason = word(&data["refused"]["reason"]).map(dshView::approvalReason);
        let id = format!("refused-{}", Uuid::new_v4());
        AcpNotice { failed: true, ..notice(id, AcpNoticeKind::Guard, text, reason.as_deref()) }
    });
    out.push(AcpStreamEvent::Task { sessionId: state.sessionId.clone(), task: task.clone() });
    if let Some(refused) = refused {
        show(state, out, refused);
    }
}

fn applyJob(state: &mut SessionState, data: &Value, out: &mut Vec<AcpStreamEvent>) {
    let Some(id) = word(&data["id"]) else { return };
    let task = taskOf(&mut state.tasks, id, AcpTaskKind::Job, data["startedAt"].as_u64().unwrap_or_else(nowMs));
    if let Some(label) = word(&data["label"]) {
        task.title = headline(label);
    }
    if let Some(callId) = word(&data["callId"]) {
        task.toolCallId = Some(callId.to_owned());
    }
    let status = match data["status"].as_str() {
        Some("running" | "stopping") => AcpTaskStatus::Running,
        Some("completed") => AcpTaskStatus::Completed,
        Some("failed") => AcpTaskStatus::Failed,
        _ => AcpTaskStatus::Stopped,
    };
    if status.open() {
        task.status = status;
        task.activity = word(&data["progress"]).map(str::to_owned);
    } else {
        finishTask(task, status, data["detail"].as_str());
        task.endedAt = data["finishedAt"].as_u64().or(task.endedAt);
    }
    out.push(AcpStreamEvent::Task { sessionId: state.sessionId.clone(), task: task.clone() });
}

pub(super) fn setGoal(state: &mut SessionState, goal: &Value, out: &mut Vec<AcpStreamEvent>) {
    state.goal = goalFrom(goal);
    out.push(AcpStreamEvent::Goal { sessionId: state.sessionId.clone(), goal: state.goal.clone() });
}

pub(super) fn setPlanMode(state: &mut SessionState, active: bool, out: &mut Vec<AcpStreamEvent>) {
    if state.syncPlanMode(active) {
        out.push(Changes { configOptions: Some(state.configOptions.clone()), ..Changes::default() }.event(&state.sessionId));
    }
}

/// 不改变回合的上报。
fn applyReport(state: &mut SessionState, kind: &str, data: &Value, out: &mut Vec<AcpStreamEvent>) {
    let mut changes = Changes::default();
    match kind {
        "title" => {
            let Some(title) = data["title"].as_str().map(plainTitle).filter(|title| !title.is_empty()) else { return };
            state.title.clone_from(&title);
            changes.title = Some(title);
        }
        "todos" => {
            state.plan = todoSteps(&data["todos"]);
            changes.plan = Some(state.plan.clone());
        }
        "plan" => return setPlanMode(state, data["active"] == true, out),
        "usage" => {
            let (Some(more), Some(dsh)) = (dshView::usage(data), state.dsh.as_mut()) else { return };
            let spent = dsh.spent.get_or_insert_default();
            spent.add(&more);
            state.usage = Some(spent.clone());
            changes.usage = state.usage.clone();
        }
        "unsent" => return show(state, out, unsentNotice(data["text"].as_str().unwrap_or_default())),
        "goal" => return setGoal(state, &data["goal"], out),
        "agent" => return applyAgent(state, data, out),
        "job" => return applyJob(state, data, out),
        "compaction" => {
            let Some(id) = word(&data["id"]) else { return };
            let failure = word(&data["error"]).map(compactFailure);
            return show(state, out, compactNotice(format!("compact-{id}"), data["running"] == true, failure));
        }
        "retry" => {
            let number = |key: &str| data[key].as_u64().and_then(|n| u32::try_from(n).ok());
            let retry = AcpRetry {
                attempt: number("attempt").unwrap_or(1).max(1),
                max: number("max"),
                message: plainFailure(data["message"].as_str().unwrap_or_default()),
            };
            state.retry = Some(retry.clone());
            return out.push(AcpStreamEvent::Retry { sessionId: state.sessionId.clone(), retry });
        }
        "diffs" => {
            let Some(callId) = word(&data["callId"]) else { return };
            let changed = state.editTool(callId, |tool, directory| {
                tool.diffs = rows(&data["diffs"])
                    .filter_map(|diff| {
                        Some(AcpDiffBlock {
                            path: dshView::absolute(directory, word(&diff["path"])?),
                            oldText: diff["oldText"].as_str().map(str::to_owned),
                            newText: diff["newText"].as_str()?.to_owned(),
                        })
                    })
                    .collect();
                tool.lane = Some(acpToolLane(&tool.kind, &tool.name, &tool.args, !tool.diffs.is_empty()).to_owned());
            });
            if let Some(tool) = changed {
                out.push(AcpStreamEvent::TurnTool { sessionId: state.sessionId.clone(), tool });
            }
            return;
        }
        _ => return,
    }
    out.push(changes.event(&state.sessionId));
}

/// 开头的斜线命令名。
fn commandName(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix('/')?.split_whitespace().next()
}

impl AcpHub {
    /// 让插件在会话所在的进程里做一件事。
    pub(super) async fn callDsh(
        &self,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        method: &'static str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (Some(ticket), Some(host)) = (self.ticketForConn(conn), self.vendor.modelHost()) else {
            return Err(crate::acp::dshHost::pluginAbsent.to_owned());
        };
        host.call(&ticket, sessionId, method, params, timeout).await
    }

    /// 改一个会话：只认还绑在这条连接上的，广播与其他更新同序。
    pub(super) fn changeDsh<R>(
        &self,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        change: impl FnOnce(&mut SessionState, &mut Vec<AcpStreamEvent>) -> R,
    ) -> Option<R> {
        let order = self.liveOrder.lock();
        let mut out = Vec::new();
        let result = {
            let mut sessions = self.sessions.lock();
            let state = sessions.get_mut(sessionId).filter(|state| state.boundTo(conn) && !state.replaying)?;
            change(state, &mut out)
        };
        for event in out {
            self.broadcast(event);
        }
        drop(order);
        Some(result)
    }

    /// 子代理或后台任务有变化。它们的结果会马上把会话叫醒，都停了也先等一下再说后台已停。
    fn tasksChanged(self: &Arc<Self>, sessionId: &str) {
        if self.sessions.lock().get(sessionId).is_some_and(SessionState::backgroundNow) {
            return self.syncBackground(sessionId);
        }
        let (hub, sessionId) = (self.clone(), sessionId.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(settleGap).await;
            hub.syncBackground(&sessionId);
        });
    }

    /// 会话在 `dsh` 里打开后取一次现状。插件没连上时保持原样，回合只看 ACP。
    pub(super) async fn syncDsh(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) {
        if self.vendor.id() != AcpVendorId::Dsh {
            return;
        }
        let found = match self.callDsh(conn, sessionId, "open", json!({}), openTimeout).await {
            Ok(found) => found,
            Err(reason) => return tracing::warn!(reason, "没有取到 dsh 会话的现状"),
        };
        let fresh = self.changeDsh(conn, sessionId, |state, out| {
            let named = |row: &Value| Some((word(&row["name"])?.to_owned(), word(&row["description"]).unwrap_or_default().to_owned()));
            let slash = |(name, description), hint| AcpSlashCommand { name, hint, description };
            let commands: Vec<_> = rows(&found["commands"]).filter_map(|row| Some((named(row)?, word(&row["hint"]).map(str::to_owned)))).collect();
            let names: HashSet<String> = commands.iter().map(|((name, _), _)| name.clone()).collect();
            let skills = rows(&found["skills"]).filter_map(named).filter(|(name, _)| !names.contains(name));
            state.commands = commands
                .into_iter()
                .filter(|((name, _), _)| !ownCommands.contains(&name.as_str()))
                .map(|(row, hint)| slash(row, hint))
                .chain(skills.map(|row| slash(row, None)))
                .collect();
            let dsh = state.dsh.get_or_insert_default();
            dsh.commands = names;
            dsh.running.get_or_insert(false);
            if let Some(title) = found["title"].as_str().map(plainTitle).filter(|title| !title.is_empty()) {
                state.title = title;
            }
            state.syncPlanMode(found["plan"] == true);
            let steps = todoSteps(&found["todos"]);
            if !steps.is_empty() {
                state.plan = steps;
            }
            let context = &found["context"];
            if state.contextUsage.is_none() && count(&context["contextWindow"]) > 0 {
                state.contextUsage = Some(AcpContextUsage {
                    used: count(&context["pressureTokens"]),
                    size: count(&context["contextWindow"]),
                    costAmount: None,
                    costCurrency: None,
                });
            }
            out.push(
                Changes {
                    title: Some(state.title.clone()),
                    configOptions: Some(state.configOptions.clone()),
                    commands: Some(state.commands.clone()),
                    usage: None,
                    contextUsage: state.contextUsage.clone(),
                    plan: Some(state.plan.clone()),
                }
                .event(&state.sessionId),
            );
            setGoal(state, &found["goal"], out);
            for job in rows(&found["jobs"]) {
                applyJob(state, job, out);
            }
            // 已经结束的子代理在历史里就有。
            for agent in rows(&found["agents"]).filter(|agent| agent["running"] == true) {
                applyAgent(state, agent, out);
            }
            if found["running"] == true { startOwn(state, out) } else { None }
        });
        if let Some(turnId) = fresh.flatten() {
            self.watchTurn(sessionId, turnId);
        }
        self.syncBackground(sessionId);
    }

    /// 插件的会话上报。
    pub(super) fn onSession(self: &Arc<Self>, ticket: &str, sessionId: &str, kind: &str, data: &Value) {
        let Some(conn) = self.routers.lock().get(ticket).and_then(|entry| entry.conn.clone()) else {
            return;
        };
        match kind {
            "status" => self.onStatus(&conn, sessionId, data),
            "ask" => self.onAsk(&conn, sessionId, data),
            "askClosed" => {
                let gone = word(&data["askId"]).and_then(|id| self.pendingElicitations.lock().remove(id));
                if let Some(gone) = gone {
                    self.broadcast(AcpStreamEvent::ElicitResolved {
                        sessionId: gone.request.sessionId,
                        requestId: gone.request.requestId,
                        action: "cancel".to_owned(),
                    });
                }
            }
            "approval" => self.onReason(&conn, sessionId, data),
            "command" => {
                let (hub, sessionId) = (self.clone(), sessionId.to_owned());
                let (name, result) = (data["name"].as_str().unwrap_or_default().to_owned(), Ok(data.clone()));
                tokio::spawn(async move { hub.settleCommand(&conn, &sessionId, &name, result).await });
            }
            _ => {
                self.changeDsh(&conn, sessionId, |state, out| applyReport(state, kind, data, out));
                if matches!(kind, "agent" | "job") {
                    self.tasksChanged(sessionId);
                }
            }
        }
    }

    /// 模型桥在重试。子代理的请求记在它自己的任务上。
    pub(super) fn onRetry(&self, ticket: &str, sessionId: &str, retry: AcpRetry) {
        let Some(conn) = self.routers.lock().get(ticket).and_then(|entry| entry.conn.clone()) else {
            return;
        };
        let owner = {
            let sessions = self.sessions.lock();
            let owns = |state: &&SessionState| state.boundTo(&conn) && state.tasks.iter().any(|task| task.id == sessionId);
            if sessions.contains_key(sessionId) { None } else { sessions.values().find(owns).map(|state| state.sessionId.clone()) }
        };
        let target = owner.as_deref().unwrap_or(sessionId);
        self.changeDsh(&conn, target, |state, out| {
            if owner.is_none() {
                state.retry = (retry.attempt > 0).then(|| retry.clone());
                out.push(AcpStreamEvent::Retry { sessionId: target.to_owned(), retry });
            } else if let Some(task) = state.tasks.iter_mut().find(|task| task.id == sessionId && retry.attempt > 0) {
                task.activity = Some(format!("模型请求失败，第 {} 次重试", retry.attempt));
                out.push(AcpStreamEvent::Task { sessionId: target.to_owned(), task: task.clone() });
            }
        });
    }

    fn onStatus(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, data: &Value) {
        if data["running"] == true {
            let fresh = self.changeDsh(conn, sessionId, |state, out| {
                let fresh = startOwn(state, out);
                let id = format!("wake-{}", Uuid::new_v4());
                if let Some(cause) = wakeNotice(id, &data["cause"], |id| agentLabel(&state.tasks, id)) {
                    show(state, out, cause);
                }
                fresh
            });
            if let Some(turnId) = fresh.flatten() {
                self.watchTurn(sessionId, turnId);
            }
            return;
        }
        let waiting = self.changeDsh(conn, sessionId, |state, _| {
            let dsh = state.dsh.get_or_insert_default();
            dsh.running = Some(false);
            dsh.end = endOf(&data["end"]);
            state.turnState().filter(|(_, pending)| *pending == 0)
        });
        if let Some((turnId, _)) = waiting.flatten() {
            self.settleSoon(sessionId, turnId);
        }
    }

    /// 内核停下后稍等片刻再结束回合；其间又接着跑就算同一个回合。
    fn settleSoon(self: &Arc<Self>, sessionId: &str, turnId: Uuid) {
        let (hub, sessionId) = (self.clone(), sessionId.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(settleGap).await;
            let loadLock = hub.sessionLoadLocks.get(&sessionId);
            let _finish = loadLock.lock().await;
            hub.conclude(&sessionId, |state| state.settleIdle(turnId));
        });
    }

    /// 只靠上报结束的回合都要盯着，直到它结束或内核确实停下。
    pub(super) fn watchTurn(self: &Arc<Self>, sessionId: &str, turnId: Uuid) {
        let (hub, sessionId) = (self.clone(), sessionId.to_owned());
        tokio::spawn(async move {
            let mut wait = firstCheck;
            let mut missed = false;
            loop {
                tokio::time::sleep(wait).await;
                wait = checkGap;
                let conn = {
                    let sessions = hub.sessions.lock();
                    let state = sessions.get(&sessionId).filter(|state| state.turnState().is_some_and(|(id, _)| id == turnId));
                    let Some(state) = state else { return };
                    // 还有提问没答复时由答复来结束。
                    state.conn.clone().filter(|_| state.turnState().is_some_and(|(_, pending)| pending == 0))
                };
                let Some(conn) = conn else { continue };
                let found = hub.callDsh(&conn, &sessionId, "open", json!({}), openTimeout).await;
                let running = found.ok().and_then(|found| found["running"].as_bool());
                // 偶尔没回应不算停下。
                if running == Some(true) || running.is_none() && !std::mem::replace(&mut missed, true) {
                    continue;
                }
                hub.changeDsh(&conn, &sessionId, |state, _| state.dsh.get_or_insert_default().running = running);
                hub.settleSoon(&sessionId, turnId);
            }
        });
    }

    /// 结束回合：撤下卡片和没定稿的内容，再把结果告诉页面。全程占着排序锁，下一个回合的开始排在它后面。
    pub(super) fn conclude(&self, sessionId: &str, settle: impl FnOnce(&mut SessionState) -> Option<Closing>) {
        let _order = self.liveOrder.lock();
        let events = {
            let mut sessions = self.sessions.lock();
            let Some(state) = sessions.get_mut(sessionId) else { return };
            let Some(closing) = settle(state) else { return };
            let mut events = state.live.finish(sessionId);
            events.extend(closing.events(sessionId));
            events
        };
        self.cancelPendingForSession(sessionId);
        for event in events {
            self.broadcast(event);
        }
    }

    /// 一次提问或命令有了答复；内核还在接着跑时等它停下。
    pub(super) fn settleTurn(self: &Arc<Self>, sessionId: &str, turnId: Uuid, end: TurnEnd, usage: Option<&AcpUsage>) {
        let mut working = false;
        self.conclude(sessionId, |state| match state.settlePrompt(turnId, end, usage) {
            Settlement::Finished(closing) => Some(closing),
            other => {
                working = matches!(other, Settlement::Working);
                None
            }
        });
        if working {
            self.watchTurn(sessionId, turnId);
        }
    }

    /// 与插件断开：运行状态不再可信，只靠上报才能结束的回合就此收尾。
    pub(super) fn loseDsh(&self, conn: &Arc<AcpConnection>) {
        let bound: Vec<String> = {
            let sessions = self.sessions.lock();
            sessions.values().filter(|state| state.boundTo(conn)).map(|state| state.sessionId.clone()).collect()
        };
        for sessionId in bound {
            self.conclude(&sessionId, |state| {
                let dsh = state.dsh.as_mut()?;
                dsh.running = None;
                if dsh.command.take().is_some() {
                    let message = "dsh 里的 Coda 插件断开了，命令的结果不明".to_owned();
                    return Some(state.closeTurn(TurnEnd::Failed { message, code: None }));
                }
                let (id, _) = state.turnState()?;
                state.settleIdle(id)
            });
        }
    }

    /// 插件重新连上：补问断开期间的变化。
    pub(super) fn resyncDsh(self: &Arc<Self>, conn: &Arc<AcpConnection>) {
        let stale: Vec<String> = {
            let sessions = self.sessions.lock();
            let stale = sessions.values().filter(|state| state.boundTo(conn) && state.loaded && !state.tracked());
            stale.map(|state| state.sessionId.clone()).collect()
        };
        for sessionId in stale {
            let (hub, conn) = (self.clone(), conn.clone());
            tokio::spawn(async move { hub.syncDsh(&conn, &sessionId).await });
        }
    }

    // ---------- 提问、计划与授权理由 ----------

    fn onAsk(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, data: &Value) {
        let Some(askId) = word(&data["askId"]) else { return };
        let questions = data["questions"].as_array().map(Vec::as_slice).unwrap_or_default();
        let review = questions.first().filter(|question| question["intent"]["kind"] == "plan-review");
        let callId = word(&data["callId"]).or_else(|| word(&review?["intent"]["callId"])).map(str::to_owned);
        let form = match review {
            Some(question) => {
                let approve = question["intent"]["approve"].as_str().unwrap_or("Approve");
                let labels = rows(&question["options"]).filter_map(|option| option["label"].as_str());
                let revise = labels.into_iter().find(|label| *label != approve).unwrap_or("Keep planning");
                let reply = ElicitReply::Plan {
                    questionId: question["id"].as_str().unwrap_or("plan-review").to_owned(),
                    approve: approve.to_owned(),
                    revise: revise.to_owned(),
                };
                Some((reply, "计划写好了，请过目".to_owned(), None))
            }
            None => questionForm(questions).map(|(schema, metas)| {
                let message = format!("dsh 有 {} 个问题", metas.len());
                (ElicitReply::Questions(metas), message, Some(schema))
            }),
        };
        let Some((reply, message, schema)) = form else {
            return self.deliverAnswer(conn.clone(), sessionId, askId, None);
        };
        let planId = review.map(|_| callId.clone().unwrap_or_else(|| askId.to_owned()));
        let elicit = AcpElicitRequest {
            requestId: askId.to_owned(),
            sessionId: sessionId.to_owned(),
            toolCallId: callId,
            message,
            schema,
            planId: planId.clone(),
            agent: None,
        };
        let shown = self.changeDsh(conn, sessionId, |state, out| {
            if let (Some(id), Some(text)) = (planId, review.and_then(|question| word(&question["detail"]))) {
                let part = AcpMessagePart::Plan { id, text: text.to_owned() };
                placePart(&mut state.messages, part.clone());
                out.push(AcpStreamEvent::TurnPart { sessionId: state.sessionId.clone(), part });
            }
        });
        if shown.is_none() {
            // 会话已经关掉或正在重新打开，没有人能答。
            return self.deliverAnswer(conn.clone(), sessionId, askId, None);
        }
        let pending = PendingElicit { request: elicit.clone(), reply, conn: conn.clone() };
        self.pendingElicitations.lock().insert(askId.to_owned(), pending);
        self.broadcast(AcpStreamEvent::ElicitRequested { elicit });
    }

    /// 把答案交给插件；`answers` 为空表示主人关掉了提问。
    pub(super) fn deliverAnswer(self: &Arc<Self>, conn: Arc<AcpConnection>, sessionId: &str, askId: &str, answers: Option<Value>) {
        let (hub, sessionId) = (self.clone(), sessionId.to_owned());
        let params = json!({ "askId": askId, "answers": answers });
        tokio::spawn(async move {
            if let Err(reason) = hub.callDsh(&conn, &sessionId, "answer", params, askTimeout).await {
                hub.changeDsh(&conn, &sessionId, |state, out| {
                    let id = format!("answer-{}", Uuid::new_v4());
                    show(state, out, notice(id, AcpNoticeKind::Warning, "dsh 没有收到这次回答".to_owned(), Some(&reason)));
                });
            }
        });
    }

    /// 授权理由：卡片已经登记就补上并立刻显示，否则先存着等卡片。
    fn onReason(&self, conn: &Arc<AcpConnection>, sessionId: &str, data: &Value) {
        let (Some(callId), Some(reason)) = (word(&data["callId"]), word(&data["reason"])) else { return };
        self.changeDsh(conn, sessionId, |state, _| {
            let reasons = &mut state.dsh.get_or_insert_default().reasons;
            if reasons.len() >= reasonLimit {
                reasons.clear();
            }
            reasons.insert(callId.to_owned(), dshView::approvalReason(reason));
        });
        let waiting = {
            let pending = self.pendingPermissions.lock();
            let card = pending.values().find(|p| p.request.sessionId == sessionId && p.request.toolCallId == callId);
            card.map(|card| card.request.requestId.clone())
        };
        if let Some(requestId) = waiting {
            self.showPermission(&requestId);
        }
    }

    /// 显示一张授权卡，带上已经收到的理由。
    fn showPermission(&self, requestId: &str) {
        let target = {
            let pending = self.pendingPermissions.lock();
            let Some(card) = pending.get(requestId) else { return };
            (card.request.sessionId.clone(), card.request.toolCallId.clone())
        };
        let reason = self.sessions.lock().get_mut(&target.0).and_then(|state| state.dsh.as_mut()?.reasons.remove(&target.1));
        let shown = {
            let mut pending = self.pendingPermissions.lock();
            let Some(card) = pending.get_mut(requestId) else { return };
            let news = reason.is_some() || !card.shown;
            card.shown = true;
            if reason.is_some() {
                card.request.reason = reason;
            }
            news.then(|| card.request.clone())
        };
        if let Some(permission) = shown {
            self.broadcast(AcpStreamEvent::PermissionRequested { permission });
        }
    }

    /// 等一小会儿理由再显示。
    pub(super) fn showPermissionSoon(self: &Arc<Self>, requestId: String) {
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(reasonGap).await;
            hub.showPermission(&requestId);
        });
    }

    // ---------- 命令与发送 ----------

    /// 这段输入是不是 `dsh` 认得的斜线命令。技能不是：它们随提问交给模型。
    pub(super) fn isDshCommand(&self, sessionId: &str, text: &str) -> bool {
        let sessions = self.sessions.lock();
        let dsh = sessions.get(sessionId).and_then(|state| state.dsh.as_ref()).filter(|dsh| dsh.running.is_some());
        commandName(text).is_some_and(|name| dsh.is_some_and(|dsh| dsh.commands.contains(name)))
    }

    /// 执行一条斜线命令，自成一个回合。`shown` 为空时不算主人发言。调用方持有会话的载入锁。
    pub(super) fn runCommand(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        line: &str,
        shown: Option<AcpMessage>,
        promptId: Option<String>,
    ) -> Result<(), AcpError> {
        let name = commandName(line).ok_or_else(|| AcpError::bad("KERNEL_ACTION_INVALID", "命令要以 / 开头"))?.to_owned();
        let started = self.changeDsh(conn, sessionId, |state, out| {
            if let Some(hold) = state.held.as_ref().filter(|hold| hold.arriving) {
                return Err(hold.busy());
            }
            if state.running() {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            let turnId = state.beginPrompt(Uuid::new_v4(), shown.as_ref());
            state.dsh.get_or_insert_default().command = Some(turnId);
            out.push(AcpStreamEvent::TurnStart { sessionId: sessionId.to_owned(), promptId, userMessage: shown });
            out.push(turnEvent(sessionId.to_owned(), true, Some(false), None));
            Ok(())
        });
        started.unwrap_or_else(|| Err(self.connectionReset()))?;
        let (hub, conn, sessionId) = (self.clone(), conn.clone(), sessionId.to_owned());
        let params = json!({ "line": line });
        tokio::spawn(async move {
            match hub.callDsh(&conn, &sessionId, "command", params, askTimeout).await {
                // 还没做完，结果随后由 `command` 上报。
                Ok(found) if found["pending"] == true => {}
                result => hub.settleCommand(&conn, &sessionId, &name, result).await,
            }
        });
        Ok(())
    }

    async fn settleCommand(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, name: &str, result: Result<Value, String>) {
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _finish = loadLock.lock().await;
        let turnId = self.changeDsh(conn, sessionId, |state, out| {
            let turnId = state.dsh.as_mut()?.command.take()?;
            if let Some(notice) = commandNotice(name, &result) {
                show(state, out, notice);
            }
            Some(turnId)
        });
        if let Some(turnId) = turnId.flatten() {
            let stopped = result.is_ok_and(|found| found["stopped"] == true);
            let reason = if stopped { "cancelled" } else { "end_turn" };
            self.settleTurn(sessionId, turnId, TurnEnd::Stopped(reason.to_owned()), None);
        }
    }

    /// 经插件把消息交给内核：运行中追加进这一轮，空闲时由内核自己开始一轮。ACP 做不到追加，
    /// 能不能带图也只按启动时的模型判断。
    pub(super) async fn sendDsh(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        blocks: &[Value],
        message: AcpMessage,
        promptId: Option<String>,
    ) -> Result<(), AcpError> {
        let text: String = blocks.iter().filter_map(|block| block["text"].as_str()).collect();
        let images: Vec<&Value> = blocks.iter().filter(|block| block["type"] == "image").collect();
        self.callDsh(conn, sessionId, "send", json!({ "text": text, "images": images }), askTimeout)
            .await
            .map_err(|reason| AcpError::badGateway("ACP_PROMPT_FAILED", reason))?;
        let own = self.changeDsh(conn, sessionId, |state, out| {
            let fresh = state.beginOwn();
            state.modelPending = false;
            state.messages.push(message.clone());
            out.push(AcpStreamEvent::TurnStart { sessionId: sessionId.to_owned(), promptId, userMessage: Some(message) });
            if fresh {
                out.push(turnEvent(sessionId.to_owned(), true, Some(false), None));
            }
            state.turnState().filter(|_| fresh)
        });
        if let Some((turnId, _)) = own.flatten() {
            self.watchTurn(sessionId, turnId);
        }
        Ok(())
    }

    /// 停下子代理与目标，不让别的事再叫醒会话；空闲时连后台任务一起停。会话自己的回合随后由 `session/cancel` 取消。
    pub(super) async fn haltDsh(&self, conn: &Arc<AcpConnection>, sessionId: &str) {
        let idle = self.sessions.lock().get(sessionId).is_some_and(|state| !state.running());
        if let Err(reason) = self.callDsh(conn, sessionId, "stop", json!({ "jobs": idle }), openTimeout).await {
            tracing::warn!(reason, "没有停下 dsh 的子代理与目标");
        }
    }
}

/// 内核在跑：没有进行中的回合就开一个，返回新回合的编号。
fn startOwn(state: &mut SessionState, out: &mut Vec<AcpStreamEvent>) -> Option<Uuid> {
    state.dsh.get_or_insert_default().running = Some(true);
    if !state.beginOwn() {
        return None;
    }
    let sessionId = state.sessionId.clone();
    out.push(AcpStreamEvent::TurnStart { sessionId: sessionId.clone(), promptId: None, userMessage: None });
    out.push(turnEvent(sessionId, true, Some(false), None));
    state.turnState().map(|(id, _)| id)
}
