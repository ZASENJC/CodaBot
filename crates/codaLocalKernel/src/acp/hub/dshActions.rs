//! `dsh` 会话的内核操作：压缩、计划、目标、改名、分叉、历史、子代理、后台任务与技能，都经插件执行。

use super::dshSession::{askTimeout, dshFailure};
use super::*;
use crate::acp::api::{AcpGoal, AcpTaskKind, AcpTaskStatus};
use crate::acp::prompt::plainTitle;
use crate::acp::timestamp::parseTimestampValue;
use crate::action::{
    GoalStatus, KernelAction, KernelActionResult, KernelButton, KernelItem, KernelTone, ThreadList, actionText, nameLimit,
    proseLimit,
};
use crate::parts::{headline, planOptionId};

const historyScan: usize = 200;
const historyShown: usize = 50;
/// 目标的轮数上限最多能设这么大。
const roundLimit: u64 = 1000;

impl AcpHub {
    pub async fn action(self: &Arc<Self>, sessionId: &str, action: KernelAction) -> Result<KernelActionResult, AcpError> {
        use KernelAction as A;
        if self.vendor.id() != AcpVendorId::Dsh {
            return Err(self.unsupported("这个操作"));
        }
        match &action {
            A::Threads { list: ThreadList::History, query, .. } => return self.dshHistory(sessionId, query.as_deref()).await,
            A::AgentMessages { id } => return self.dshAgentMessages(sessionId, id).await,
            A::Jobs { .. } => return Ok(KernelActionResult::items(self.dshJobs(sessionId))),
            A::Branch { at } => {
                let at = at.parse().map_err(|_| AcpError::bad("KERNEL_ACTION_INVALID", "没有找到这一轮"))?;
                let forked = self.forkDsh(sessionId, Some(at)).await?;
                return Ok(KernelActionResult { sessionId: Some(forked.sessionId), ..Default::default() });
            }
            _ => {}
        }
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let conn = self.sessionConnection(sessionId).await?;
        // 命令和目标也会让内核开工，只读没生效就不能开始。
        if self.stepAccess(sessionId) == Some(StepAccess::ReadOnly) {
            self.alignPermission(&conn, sessionId).await?;
        }
        let ask = async |method, params| self.callDsh(&conn, sessionId, method, params, askTimeout).await.map_err(dshFailure);
        let goal = async |params| -> Result<KernelActionResult, AcpError> {
            let found = ask("goal", params).await?;
            Ok(KernelActionResult { goal: self.keepGoal(&conn, sessionId, &found), ..Default::default() })
        };
        match action {
            A::Compact => self.runCommand(&conn, sessionId, "/compact", None, None).map(|()| KernelActionResult::default()),
            A::Command { line } => {
                let line = actionText(&line, proseLimit, "请输入要执行的命令")?;
                if !self.isDshCommand(sessionId, line) {
                    return Err(AcpError::bad("KERNEL_ACTION_INVALID", "dsh 没有这个命令"));
                }
                let message = ownerMessage(line.to_owned());
                self.runCommand(&conn, sessionId, line, Some(message), None).map(|()| KernelActionResult::default())
            }
            A::Plan { active } => self.setDshPlan(&conn, sessionId, active).await.map(|()| KernelActionResult::default()),
            A::Goal => goal(json!({ "action": "get" })).await,
            A::SetGoal { objective, budget } => {
                let objective = actionText(&objective, proseLimit, "请写下目标")?;
                if budget.is_some_and(|rounds| rounds == 0 || rounds > roundLimit) {
                    return Err(AcpError::bad("KERNEL_ACTION_INVALID", format!("轮数上限要在 1 到 {roundLimit} 之间")));
                }
                self.refuseLetter(sessionId)?;
                goal(json!({ "action": "set", "objective": objective, "maxRounds": budget })).await
            }
            A::ChangeGoal { status: GoalStatus::Paused } => goal(json!({ "action": "pause" })).await,
            A::ChangeGoal { status: GoalStatus::Active } => {
                self.refuseLetter(sessionId)?;
                goal(json!({ "action": "resume" })).await
            }
            A::ClearGoal => goal(json!({ "action": "clear" })).await,
            A::Turns => {
                let found = ask("turns", json!({})).await?;
                let turns = found.as_array().map(Vec::as_slice).unwrap_or_default();
                Ok(KernelActionResult::items(turns.iter().enumerate().rev().filter_map(turnRow).collect()))
            }
            A::Rename { name } => {
                let name = actionText(&name, nameLimit, "请输入名字")?;
                ask("rename", json!({ "title": name })).await?;
                Ok(KernelActionResult::default())
            }
            A::JobOutput { id } => {
                let found = ask("jobOutput", json!({ "jobId": actionText(&id, nameLimit, "没有找到这个任务")? })).await?;
                let text = found["text"].as_str().unwrap_or_default();
                let lost = if found["lossy"] == true { "（更早的输出已丢弃）\n" } else { "" };
                Ok(KernelActionResult { output: Some(format!("{lost}{text}")), ..Default::default() })
            }
            A::StopJob { id } => {
                let kind = self.sessions.lock().get(sessionId).and_then(|state| {
                    state.tasks.iter().find(|task| task.id == id).map(|task| task.kind)
                });
                match kind {
                    Some(AcpTaskKind::Agent) => ask("stopAgent", json!({ "agentId": id })).await?,
                    Some(AcpTaskKind::Job) => ask("stopJob", json!({ "jobId": id })).await?,
                    None => return Err(AcpError::bad("KERNEL_ACTION_INVALID", "没有找到这个任务")),
                };
                Ok(KernelActionResult::default())
            }
            A::Skills => {
                let found = ask("commands", json!({})).await?;
                let skills = found["skills"].as_array().into_iter().flatten();
                Ok(KernelActionResult::items(
                    skills
                        .filter_map(|skill| {
                            let name = skill["name"].as_str()?;
                            let mut row = KernelItem::new(format!("/{name}"));
                            row.id = Some(name.to_owned());
                            row.detail = skill["description"].as_str().map(headline).filter(|text| !text.is_empty());
                            Some(row)
                        })
                        .collect(),
                ))
            }
            _ => Err(self.unsupported("这个操作")),
        }
    }

    /// 来信的回合还没开始时，主人不能抢着让内核开工。
    fn refuseLetter(&self, sessionId: &str) -> Result<(), AcpError> {
        let sessions = self.sessions.lock();
        let arriving = sessions.get(sessionId).and_then(|state| state.held.as_ref()).filter(|hold| hold.arriving);
        arriving.map_or(Ok(()), |hold| Err(hold.busy()))
    }

    fn keepGoal(&self, conn: &Arc<AcpConnection>, sessionId: &str, goal: &Value) -> Option<AcpGoal> {
        self.changeDsh(conn, sessionId, |state, out| {
            dshSession::setGoal(state, goal, out);
            state.goal.clone()
        })
        .flatten()
    }

    pub(super) async fn setDshPlan(&self, conn: &Arc<AcpConnection>, sessionId: &str, active: bool) -> Result<(), AcpError> {
        self.callDsh(conn, sessionId, "plan", json!({ "active": active }), askTimeout).await.map_err(dshFailure)?;
        self.changeDsh(conn, sessionId, |state, out| dshSession::setPlanMode(state, active, out));
        Ok(())
    }

    /// 工程里的历史会话，按标题筛选。
    async fn dshHistory(self: &Arc<Self>, sessionId: &str, query: Option<&str>) -> Result<KernelActionResult, AcpError> {
        let directory = self.locate(sessionId).map(|(directory, _)| directory);
        let directory = directory.ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
        let listed = self.listSessions(AcpListSessionsRequest { directory, limit: Some(historyScan) }).await?;
        let wanted = query.unwrap_or_default().trim().to_lowercase();
        let rows = listed.sessions.into_iter().filter(|item| item.sessionId != sessionId && item.title.to_lowercase().contains(&wanted));
        Ok(KernelActionResult::items(
            rows.take(historyShown)
                .map(|item| {
                    let mut row = KernelItem::new(if item.title.is_empty() { "没有标题的对话" } else { &item.title });
                    row.at = parseTimestampValue(&json!(item.updatedAt));
                    if item.running || item.background {
                        row.badge = Some("进行中".to_owned());
                        row.tone = Some(KernelTone::Active);
                    }
                    row.open = Some(item.sessionId.clone());
                    row.id = Some(item.sessionId);
                    row
                })
                .collect(),
        ))
    }

    async fn dshAgentMessages(&self, sessionId: &str, id: &str) -> Result<KernelActionResult, AcpError> {
        let known = self.sessions.lock().get(sessionId).is_some_and(|state| {
            state.tasks.iter().any(|task| task.kind == AcpTaskKind::Agent && task.id == id)
        });
        if !known {
            return Err(AcpError::bad("KERNEL_ACTION_INVALID", "没有找到这个子代理"));
        }
        let messages = dshLog::replay(id).await.map(|history| history.messages).unwrap_or_default();
        Ok(KernelActionResult { messages: Some(messages), ..Default::default() })
    }

    /// 还在跑的子代理，以及本次打开后的后台任务；新的在前，在跑的在最前。
    fn dshJobs(&self, sessionId: &str) -> Vec<KernelItem> {
        let mut tasks = self.sessions.lock().get(sessionId).map(|state| state.tasks.clone()).unwrap_or_default();
        tasks.retain(|task| task.kind == AcpTaskKind::Job || task.status.open());
        tasks.reverse();
        tasks.sort_by_key(|task| !task.status.open());
        tasks
            .into_iter()
            .map(|task| {
                let agent = task.kind == AcpTaskKind::Agent;
                let fallback = if agent { "子代理" } else { "后台任务" };
                let mut row = KernelItem::new(if task.title.is_empty() { fallback } else { &task.title });
                let (badge, tone) = match task.status {
                    AcpTaskStatus::Running | AcpTaskStatus::Waiting => (fallback, Some(KernelTone::Active)),
                    AcpTaskStatus::Completed => ("已完成", None),
                    AcpTaskStatus::Failed => ("失败", Some(KernelTone::Danger)),
                    AcpTaskStatus::Stopped => ("已停止", None),
                };
                row.badge = Some(badge.to_owned());
                row.tone = tone;
                row.detail = task.activity.or(task.result).map(|text| headline(&text));
                row.at = task.endedAt.or(task.startedAt);
                if !agent {
                    row.buttons.push(KernelButton::new("查看输出", KernelAction::JobOutput { id: task.id.clone() }));
                }
                if task.status.open() {
                    row.buttons.push(KernelButton::new("停止", KernelAction::StopJob { id: task.id.clone() }).dangerous());
                }
                row.id = Some(task.id);
                row
            })
            .collect()
    }

    /// 从已经结束的一轮分出新会话；不指定时取最近一轮。
    pub(super) async fn forkDsh(self: &Arc<Self>, sessionId: &str, at: Option<u64>) -> Result<AcpSessionDetail, AcpError> {
        let conn = self.ensureSessionReady(sessionId).await?;
        let (directory, origin, title, kept) = {
            let sessions = self.sessions.lock();
            let state = sessions.get(sessionId).ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
            (state.directory.clone(), state.scope, state.title.clone(), state.keptPreset())
        };
        // 从子会话分出来的是主人自己的会话，权限按主人记住的来，没记过就用默认的工作区可写。
        let (scope, preset) = if origin.step.is_some() {
            let remembered = Some(self.settings.lock().preset.clone()).filter(|preset| !preset.is_empty());
            (SessionScope { step: None, ..origin }, remembered.or_else(|| Some(workspacePreset.to_owned())))
        } else {
            (origin, kept)
        };
        let made = self.callDsh(&conn, sessionId, "fork", json!({ "at": at }), askTimeout).await;
        let made = made.map_err(|reason| AcpError::badGateway("ACP_FORK_FAILED", reason))?;
        let id = made["sessionId"].as_str().ok_or_else(|| AcpError::badGateway("ACP_BAD_RESPONSE", "dsh 没有返回新会话"))?;
        self.streams.setScope(id, scope);
        {
            let loadLock = self.sessionLoadLocks.get(id);
            let _loadGuard = loadLock.lock().await;
            // 读过不可信内容的标记要赶在载入之前：签发的工具包授权按它决定要不要主人确认。
            let mut state = SessionState::new(id.to_owned(), directory.clone(), scope);
            state.tainted = self.sessionTainted(sessionId);
            state.preset = preset;
            self.sessions.lock().entry(id.to_owned()).or_insert(state);
            self.loadSessionOnConn(&conn, id, &directory, scope, true, true).await?;
        }
        if !title.is_empty() {
            // 名字没改成不影响新会话。
            let _ = self.callDsh(&conn, id, "rename", json!({ "title": format!("{title}（分叉）") }), askTimeout).await;
        }
        if !scope.isScience() {
            self.unhideSession(id);
        }
        self.recordSessionDir(id, &directory);
        self.buildSessionDetail(id)
    }
}

/// 主人的一次发言。
pub(super) fn ownerMessage(text: String) -> AcpMessage {
    AcpMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".to_owned(),
        text,
        parts: Vec::new(),
        attachments: Vec::new(),
        createdAt: nowMs(),
    }
}

fn turnRow((at, turn): (usize, &Value)) -> Option<KernelItem> {
    let end = turn["at"].as_u64()?.to_string();
    let asked = turn["text"].as_str().map(|text| headline(&plainTitle(text))).filter(|text| !text.is_empty());
    let mut row = KernelItem::new(asked.unwrap_or_else(|| "附件".to_owned()));
    row.detail = Some(format!("第 {} 轮", at + 1));
    row.at = turn["time"].as_u64();
    row.buttons = vec![KernelButton::new("从这里分出新对话", KernelAction::Branch { at: end.clone() })];
    row.id = Some(end);
    Some(row)
}

/// 计划模式的开关由插件执行，不走 ACP 的配置项。
pub(super) fn planChoice(configId: &str, value: &str) -> Option<bool> {
    (configId == planOptionId).then_some(value == "plan")
}
