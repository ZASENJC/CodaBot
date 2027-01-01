//! 工作台历史 HTTP 管理面。目录、配对设备映射和活动历史由唯一的回合宿主授权。
#![allow(non_snake_case)]

mod callbacks;
mod input;
pub mod single;
use crate::interactions::{Interactions, PageChannel, PageKind};
use crate::{
    request::RequestContext,
    history::{
        DeleteTarget, HistoryDirectory, Selection, WorkHistory,
    },
    turnError::TurnError,
};
use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use coda_kernel::KernelError;
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkAction {
    List,
    Get,
    GoalGet,
    GoalWrite,
    Create,
    Rename,
    Archive,
    Message,
    Answer,
    CanvasResult,
    WorkbenchResult,
    WorkbenchClaim,
}
impl WorkAction {
    pub(crate) fn lookup(method: &Method, path: &str) -> Option<Self> {
        #[cfg(feature = "bot")]
        if *method == Method::POST && path.eq_ignore_ascii_case("/api/bot/workbenchClaim") {
            return Some(Self::WorkbenchClaim);
        }
        #[cfg(feature = "bot")]
        if *method == Method::POST && path.eq_ignore_ascii_case("/api/bot/workbenchResult") {
            return Some(Self::WorkbenchResult);
        }
        let (parent, action) = path.rsplit_once('/')?;
        if !parent.eq_ignore_ascii_case("/api/agent") {
            return None;
        }
        [
            (Method::POST, "answer", Self::Answer),
            (Method::POST, "canvasResult", Self::CanvasResult),
            (Method::GET, "list", Self::List),
            (Method::GET, "get", Self::Get),
            (Method::GET, "goal", Self::GoalGet),
            (Method::POST, "goal", Self::GoalWrite),
            (Method::POST, "create", Self::Create),
            (Method::PATCH, "rename", Self::Rename),
            (Method::PATCH, "archive", Self::Archive),
            (Method::DELETE, "message", Self::Message),
        ]
        .into_iter()
        .find(|(m, p, _)| m == method && p.eq_ignore_ascii_case(action))
        .map(|(_, _, a)| a)
    }
}

pub struct HistoryTarget {
    #[cfg(feature = "harness")]
    pub(crate) originals: HashSet<String>,
    #[cfg(feature = "harness")]
    pub(crate) projectCopies: Vec<HistoryDirectory>,
    /// 原处的会话还在用（Work 工程）：同名时以原处的为准，否则以搬家时的副本为准。
    #[cfg(feature = "harness")]
    pub(crate) inUse: bool,
    pub(crate) botHome:bool,
    pub workspace: PathBuf,
    pub directory: HistoryDirectory,
    pub file: Option<String>,
}
pub struct ActiveHistory {
    pub work: WorkHistory,
    pub leaf: Option<String>,
    pub messages: Vec<Value>,
    /// 活动执行器是会话目标续跑循环；普通回合运行时目标不投影为运行中。
    pub goalRunning: bool,
}
#[async_trait]
pub trait ManagementHost: Send + Sync + 'static {
    fn interactions(&self) -> &Arc<Interactions>;
    fn pageChannels(
        &self,
        context: &RequestContext,
        kind: PageKind,
    ) -> Vec<(PathBuf, Arc<PageChannel>)>;
    /// 核对 workspace lease、共享根及 bot 登记，将已授权设备线程映射到独立的会话目录。
    async fn resolveHistory(
        &self,
        context: &RequestContext,
        directory: &str,
        action: WorkAction,
        file: Option<&str>,
    ) -> Result<HistoryTarget, TurnError>;
    /// 同一规范目录及物理会话，不能只按 basename 查询全局活动状态。
    fn activeHistory(
        &self,
        target: &HistoryTarget,
        file: &str,
    ) -> Result<Option<ActiveHistory>, TurnError>;
    fn renameActive(
        &self,
        target: &HistoryTarget,
        file: &str,
        name: &str,
    ) -> Result<Option<String>, TurnError>;
    fn activeChildren(&self, target: &HistoryTarget) -> HashSet<String>;
    /// 改写群聊会话文件前（改名、删消息、归档）的检查与写锁释放；群聊正在回复时返回 409。
    fn beforeMutateGroupFile(&self, _target: &HistoryTarget, _file: &str) -> Result<(), TurnError> {
        Ok(())
    }
    fn onSessionRenamed(&self, _target: &HistoryTarget, _file: &str) {}
    fn onMessagesDeleted(&self, _target: &HistoryTarget, _file: &str, _deletedIds: &[String]) {}
}

pub use crate::turnError::historyError;

pub(crate) async fn handle(
    host: Arc<dyn ManagementHost>,
    action: WorkAction,
    context: &RequestContext,
    body: Value,
) -> Result<Value, TurnError> {
    if matches!(
        action,
        WorkAction::Answer | WorkAction::CanvasResult | WorkAction::WorkbenchResult | WorkAction::WorkbenchClaim
    ) {
        return callbacks::handle(host.as_ref(), action, context, &body).await;
    }
    let request = input::Input::parse(action, &body)?;
    let target = host
        .resolveHistory(context, &request.directory, action, request.file.as_deref())
        .await?;
    let cards=target.botHome.then(||host.interactions().clone());
    let mut response = tokio::task::spawn_blocking(move || execute(host.as_ref(), action, &target, request))
        .await
        .map_err(|_| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "服务暂时不可用，请稍后再试",
            )
        })??;
    if let Some(cards)=cards
        && let Some(messages)=response.get_mut("messages").and_then(Value::as_array_mut){
        for message in messages{
            for part in message.get_mut("parts").and_then(Value::as_array_mut).into_iter().flatten(){
                if let Some(card)=part.pointer_mut("/tool/question"){
                    cards.projectBotCard(context,card);
                }
            }
        }
    }
    Ok(response)
}

fn execute(
    host: &dyn ManagementHost,
    action: WorkAction,
    target: &HistoryTarget,
    request: input::Input,
) -> Result<Value, TurnError> {
    let dir = &target.directory;
    if action == WorkAction::List {
        let mut failure = None;
        let items = dir.list(|file| match host.activeHistory(target, file) {
            Ok(active) => active.map(|v| v.work),
            Err(error) => {
                failure = Some(error);
                None
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        let items = match items {
            Ok(items) => items,
            Err(KernelError("ENOENT")) => vec![],
            Err(e) => return Err(historyError(e)),
        };
        #[cfg(feature = "harness")]
        let items = {
            let mut items = items;
            items.retain(|row| row["file"].as_str().is_none_or(|name| !target.originals.contains(name)));
            if !target.projectCopies.is_empty() {
                let mut copies = Vec::new();
                for copy in &target.projectCopies {
                    copies.extend(copy.list(|_| None).map_err(historyError)?);
                }
                let mut seen = HashSet::new();
                if !target.inUse { std::mem::swap(&mut items, &mut copies); }
                items.append(&mut copies);
                items.retain(|row| row["file"].as_str().is_some_and(|name| seen.insert(name.to_owned())));
                items.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
            }
            items
        };
        return Ok(Value::Array(items));
    }
    let children = host.activeChildren(target);
    if action == WorkAction::Create {
        let history = dir.createWork(None, None, None).map_err(historyError)?;
        let file = history
            .file()
            .ok_or_else(|| historyError(KernelError("EIO")))?;
        return detail(
            &history.work().map_err(historyError)?,
            file,
            history.leaf(),
            false,
            false,
            &children,
        );
    }
    let file = target
        .file
        .as_deref()
        .ok_or_else(|| TurnError::bad("会话文件无效"))?;
    match action {
        WorkAction::Get => {
            if let Some(active) = host.activeHistory(target, file)? {
                let leaf = request.leaf.as_deref().or(active.leaf.as_deref());
                let running = leaf == active.leaf.as_deref();
                let mut value = detail(
                    &active.work,
                    file,
                    leaf,
                    running,
                    active.goalRunning,
                    &children,
                )?;
                if running && let Some(messages) = value["messages"].as_array_mut() {
                    messages.extend(active.messages);
                }
                return Ok(value);
            }
            let stored = dir.read(file).map_err(historyError)?;
            detail(
                &stored.work,
                file,
                request.leaf.as_deref().or_else(|| stored.work.lastLeaf()),
                false,
                false,
                &children,
            )
        }
        WorkAction::GoalGet => {
            if let Some(active) = host.activeHistory(target, file)? {
                let leaf = request.leaf.as_deref().or(active.leaf.as_deref());
                let running = active.goalRunning && leaf == active.leaf.as_deref();
                return goalView(&active.work, leaf, Some(running));
            }
            let stored = dir.read(file).map_err(historyError)?;
            let leaf = request.leaf.as_deref().or_else(|| stored.work.lastLeaf());
            goalView(&stored.work, leaf, children.contains(file).then_some(false))
        }
        WorkAction::GoalWrite => {
            let goalRunning = || crate::goal::goalRunningError("对话正在进行中，请先停止当前回复");
            if children.contains(file) || host.activeHistory(target, file)?.is_some() {
                return Err(goalRunning());
            }
            let mut history = dir.take(file, Selection::Last).map_err(|err| match err.0 {
                "EBUSY" | "SESSION_BUSY" => goalRunning(),
                _ => historyError(err),
            })?;
            let work = history.work().map_err(historyError)?;
            if work.parentSession().is_some() {
                return Err(TurnError::forbidden("子会话不支持会话目标"));
            }
            match request.goalWrite.ok_or_else(|| TurnError::bad("参数错误"))? {
                input::GoalWrite::Resolve(decision) => {
                    history.resolveTool(&decision).map_err(historyError)?;
                }
                input::GoalWrite::Cancel { goalId, revision } => {
                    let Some(record) = work.sessionGoal(history.leaf()).map_err(historyError)? else {
                        return Err(crate::goal::goalConflictError("目标状态已变更，请刷新后重试"));
                    };
                    let next = record
                        .cancel(&goalId, revision, crate::goal::nowIso())
                        .map_err(crate::goal::goalErrorToTurn)?;
                    history
                        .appendHost(crate::goal::encodeGoalRow(
                            crate::goal::GoalEventKind::Cancelled,
                            crate::goal::GoalActor::Owner,
                            &next,
                        ))
                        .map_err(historyError)?;
                }
            }
            goalView(&history.work().map_err(historyError)?, history.leaf(), None)
        }
        WorkAction::Rename => {
            let name = request
                .name
                .as_deref()
                .ok_or_else(|| TurnError::bad("会话名称无效"))?;
            if let Some(name) = host.renameActive(target, file, name)? {
                host.onSessionRenamed(target, file);
                return Ok(json!({"name":name}));
            }
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            history.rename(name).map_err(historyError)?;
            host.onSessionRenamed(target, file);
            Ok(json!({"name":history.work().map_err(historyError)?.summary(file)["name"]}))
        }
        WorkAction::Archive => {
            let archived = request
                .archived
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            if host.activeHistory(target, file)?.is_some() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "对话正在进行中，请等待结束后再归档",
                ));
            }
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            history.setArchived(archived).map_err(historyError)?;
            Ok(json!({
                "file": file,
                "archived": history.work().map_err(historyError)?.archived(),
            }))
        }
        WorkAction::Message => {
            let delete = match (&request.ids, &request.reply) {
                (Some(ids), None) => DeleteTarget::EntryIds(ids),
                (None, Some(reply)) => DeleteTarget::ReplyTo(reply),
                _ => return Err(TurnError::bad("请选择要删除的消息")),
            };
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            let beforeIds: std::collections::HashSet<String> = history
                .work()
                .map_err(historyError)?
                .rows()
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            history.deleteMessages(delete).map_err(historyError)?;
            let workAfter = history.work().map_err(historyError)?;
            let afterIds: std::collections::HashSet<String> = workAfter
                .rows()
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            let actualDeletedIds: Vec<String> = beforeIds.difference(&afterIds).cloned().collect();
            host.onMessagesDeleted(target, file, &actualDeletedIds);
            detail(
                &workAfter,
                file,
                history.leaf(),
                false,
                false,
                &children,
            )
        }
        _ => unreachable!(),
    }
}

/// Some(false) 表示普通回合仍在执行，进行中的调用不能作为中断项交给主人。
fn goalView(
    work: &WorkHistory,
    leaf: Option<&str>,
    activeGoal: Option<bool>,
) -> Result<Value, TurnError> {
    if work.parentSession().is_some() {
        return Err(TurnError::forbidden("子会话不支持会话目标"));
    }
    let recovery = if activeGoal.is_none() && leaf == work.lastLeaf() {
        work.recovery(leaf).map_err(historyError)?
    } else {
        Vec::new()
    };
    let goal = work.sessionGoal(leaf).map_err(historyError)?.map(|record| {
        crate::goal::projectGoalWithRecovery(&record, activeGoal == Some(true), !recovery.is_empty())
    });
    Ok(json!({ "goal": goal, "recovery": recovery, "running": activeGoal.is_some() }))
}

fn detail(
    work: &WorkHistory,
    file: &str,
    leaf: Option<&str>,
    running: bool,
    goalRunning: bool,
    children: &HashSet<String>,
) -> Result<Value, TurnError> {
    let mut value = work
        .detailWithActivity(file, leaf, running, goalRunning, children)
        .map_err(historyError)?;
    let branch = work
        .branch(leaf)
        .map_err(historyError)?
        .into_iter()
        .cloned()
        .collect();
    let tokens = crate::context::contextTokens(crate::driver::snapshot(branch).view());
    let window = 262144;
    value["contextUsage"] = json!({"tokens":tokens,"contextWindow":window,"percent":tokens as f64*100.0/f64::from(window)});
    Ok(value)
}
