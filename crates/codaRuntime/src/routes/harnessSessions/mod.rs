//! 会话互通与工作流（harnessSessionToolkitDesign §4～§6）：Harness 会话互相读取、发消息、等待和停止，
//! 以及由主会话安排、代开的子会话去做的多步工作。
//! 工具的授权与说明在 `kernelToolkit/sessions.rs`，这里负责执行、授权卡、排队投递，以及页面接口
//! `/api/harness/sessions/*`（仅本机桌面窗口）。

mod book;
mod drive;
mod flows;
mod peers;
mod plan;
mod post;
pub(super) mod project;
mod rounds;
mod tools;

use super::{
    Caller, Control, ControlRoutes, Fail, Out, guard,
    harnessAcp::jsonBody,
    queryMap,
    settings::harnessArchive::validKey,
};
use crate::{kernelToolkit::sessions::SessionCaller, turn::TurnError};
use axum::{
    body::Body,
    http::{Method, StatusCode, request::Parts},
};
use book::{Book, Letter, Status};
use flows::{Flow, Flows};
pub(super) use peers::kernelKey;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const maxBodyBytes: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Project,
    Links,
    Resume,
    Stop,
    Revoke,
    Deliver,
    Cancel,
    FlowPause,
    FlowResume,
    FlowStop,
}

/// `/letters/<编号>/<操作>` 与 `/flows/<编号>/<操作>`。
fn itemPath<'a>(path: &'a str, kind: &str) -> Option<(&'a str, &'a str)> {
    path.strip_prefix("/api/harness/sessions/")?.strip_prefix(kind)?.strip_prefix('/')?.split_once('/')
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let rest = path.strip_prefix("/api/harness/sessions/")?;
        Some(match (method.as_str(), rest) {
            ("POST", "project") => Self::Project,
            ("GET", "links") => Self::Links,
            ("POST", "resume") => Self::Resume,
            ("POST", "stop") => Self::Stop,
            ("POST", "revoke") => Self::Revoke,
            ("POST", _) => match (itemPath(path, "letters"), itemPath(path, "flows")) {
                (Some((_, "deliver")), _) => Self::Deliver,
                (Some((_, "cancel")), _) => Self::Cancel,
                (_, Some((_, "pause"))) => Self::FlowPause,
                (_, Some((_, "resume"))) => Self::FlowResume,
                (_, Some((_, "stop"))) => Self::FlowStop,
                _ => return None,
            },
            _ => return None,
        })
    }
}

/// 会话来往与工作流的状态。首次用到时创建，停服时停下没做完的投递与提醒。
pub(super) struct Exchange {
    book: Book,
    flows: Flows,
    closed: CancellationToken,
}

impl Exchange {
    fn open(control: &Control) -> Self {
        let host = Arc::downgrade(&control.desktopHost);
        let announce = Arc::new(move |keys: Vec<String>, letter: Option<Value>, flow: Option<Value>| {
            if let Some(Ok(Some(hub))) = host.upgrade().map(|host| host.harnessHubForGate()) {
                hub.announceSessions(keys, letter, flow);
            }
        });
        let lasting = || {
            let kernels = control.kernels.clone();
            move |key: &str| peers::lasting(&kernels, key)
        };
        let (files, aboutFlow) = (control.data.join("harness"), announce.clone());
        let aboutLetter = move |keys: Vec<String>, letter: Option<&Letter>| {
            let letter = letter.map(|letter| {
                let mut row = json!(letter);
                row["returns"] = json!(letter.returns());
                row
            });
            announce(keys, letter, None);
        };
        Self {
            book: Book::open(files.join("sessionLinks.json"), aboutLetter, lasting()),
            flows: Flows::open(files.join("workflows.json"), move |keys, flow| aboutFlow(keys, None, flow.map(Flow::view)), lasting()),
            closed: CancellationToken::new(),
        }
    }
}

impl Control {
    fn sessions(&self) -> &Exchange {
        self.sessionLinks.get_or_init(|| Exchange::open(self))
    }
}

/// 主人在本机会话里说话了：连续自动来往重新数。
pub(super) fn ownerSpoke(control: &Control, key: &str) {
    if let Some(links) = control.sessionLinks.get() {
        links.book.ownerSpoke(key);
    }
}

/// 主人停止了会话：之后不再被回复和提醒叫醒，它主持的工作流也停下来。
pub(super) fn ownerStopped(control: &Arc<Control>, key: &str) {
    if let Some(links) = control.sessionLinks.get() {
        links.book.ownerStopped(key);
        if let Some(flow) = links.flows.led(key) {
            drive::mainStopped(control, &flow.id);
        }
    }
}

/// 会话已移除：允许过的失效，没送达的撤回，它主持的工作流结束。
pub(super) fn forget(control: &Arc<Control>, key: &str) {
    let links = control.sessions();
    links.book.forget(key);
    if let Some(flow) = links.flows.led(key) {
        drive::stop(control, &flow.id, Some("主会话已移除"));
    }
}

pub(super) fn shutdown(control: &Control) {
    if let Some(links) = control.sessionLinks.get() {
        links.closed.cancel();
        links.flows.keep();
    }
}

impl ControlRoutes {
    /// 执行会话工具包的一个工具，丢弃返回的 future 即放弃。
    pub(super) async fn runSessionTool(&self, caller: SessionCaller, name: &str, input: Map<String, Value>) -> Result<Value, String> {
        tools::run(self.control(), caller, name, input).await
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyRequest {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeerRequest {
    key: String,
    peer: String,
}

fn checked(key: String) -> Result<String, Fail> {
    if validKey(&key) { Ok(key) } else { Err(TurnError::bad("会话编号无效").into()) }
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

pub(super) async fn handle(op: Op, control: &Arc<Control>, caller: &Caller, parts: &Parts, body: Body) -> Result<Out, Fail> {
    guard::strictLocal(caller)?;
    if op == Op::Project {
        if caller.agentOperation {
            return Err(TurnError::forbidden("仅本机桌面主人可以更换项目位置").into());
        }
        super::harnessKernels::requireHarness(control).map_err(super::harnessAcp::acpFail)?;
        let edit = jsonBody(parts, body, 1024 * 1024).await?;
        return project::edit(control, caller, edit).await;
    }
    let book = &control.sessions().book;
    let itemId = |kind: &str| itemPath(parts.uri.path().trim_end_matches('/'), kind).map(|(id, _)| id).unwrap_or_default();
    let (letterId, flowId) = (|| itemId("letters"), || itemId("flows"));
    let missed = || -> Fail { TurnError::new(StatusCode::CONFLICT, "这条消息已经送达或撤回").into() };
    let moved = |done: bool| -> Result<(), Fail> {
        if done { Ok(()) } else { Err(TurnError::new(StatusCode::CONFLICT, "工作流的状态已经变了").into()) }
    };
    match op {
        Op::Project => unreachable!(),
        Op::Links => {
            let key = queryMap(parts).get("key").and_then(Value::as_str).unwrap_or_default().to_owned();
            return links(control, checked(key)?).await;
        }
        Op::Resume => {
            let KeyRequest { key } = jsonBody(parts, body, maxBodyBytes).await?;
            for target in book.resume(&checked(key)?) {
                post::dispatch(control, &target);
            }
        }
        Op::Stop => {
            let PeerRequest { key, peer } = jsonBody(parts, body, maxBodyBytes).await?;
            let (key, peer) = (checked(key)?, checked(peer)?);
            let found = peers::find(control, &peer, "").await.map_err(|error| TurnError::bad(&error))?;
            found.stoppable(book, &key).map_err(|error| TurnError::new(StatusCode::CONFLICT, &error))?;
            book.withdraw(&key, &peer);
            book.ownerStopped(&peer);
            found.stop().await.map_err(|error| TurnError::bad(&error))?;
        }
        Op::Revoke => {
            let PeerRequest { key, peer } = jsonBody(parts, body, maxBodyBytes).await?;
            book.revoke(&checked(key)?, &checked(peer)?);
        }
        Op::Deliver => {
            let target = book.deliver(letterId()).ok_or_else(missed)?;
            post::dispatch(control, &target);
        }
        Op::Cancel => {
            if !book.cancel(letterId()) {
                return Err(missed());
            }
        }
        Op::FlowPause => moved(drive::pause(control, flowId(), "你暂停了"))?,
        Op::FlowResume => moved(drive::resume(control, flowId()))?,
        Op::FlowStop => moved(drive::stop(control, flowId(), None))?,
    }
    ok()
}

/// 工作流现在的样子：会话改过名的显示新标题，还没开始的写明在等什么。
async fn flowView(control: &Control, mut flow: Flow) -> Value {
    for peer in flow.steps.iter_mut().map(|step| &mut step.peer).chain([&mut flow.main]) {
        if let (Some(title), _) = peers::glance(control, &peer.key).await
            && !title.is_empty()
        {
            peer.title = title;
        }
    }
    let mut view = flow.view();
    let (flows, book) = (&control.sessions().flows, &control.sessions().book);
    let working = book.working();
    for (row, step) in view["steps"].as_array_mut().into_iter().flatten().zip(&flow.steps) {
        let letter = step.letter.as_ref().and_then(|id| book.get(id)).filter(|letter| letter.status.pending());
        let reason = match letter {
            Some(letter) => {
                row["status"] = json!("queued");
                letter.reason
            }
            None => flows.waits(&flow, step, &working).map(str::to_owned),
        };
        reason.into_iter().for_each(|reason| row["reason"] = json!(reason));
    }
    view
}

/// 与一个会话有关的来往和工作流。
async fn links(control: &Arc<Control>, key: String) -> Result<Out, Fail> {
    let found = control.sessions().book.links(&key);
    let mut known = found.peers;
    for other in found.others {
        if let Ok(found) = peers::find(control, &other, "").await {
            known.push((found.peer, true));
        }
    }
    let mut letters = found.letters;
    let mut rows = Vec::with_capacity(known.len());
    for (mut peer, allowed) in known {
        let (title, running) = peers::glance(control, &peer.key).await;
        // 来往之后改过名的，显示现在的标题。
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            let sides = letters.iter_mut().flat_map(|letter| letter.from.iter_mut().chain([&mut letter.to]));
            sides.filter(|side| side.key == peer.key).for_each(|side| side.title.clone_from(&title));
            peer.title = title;
        }
        rows.push(json!({ "peer": peer, "allowed": allowed, "running": running }));
    }
    let letters = letters.iter().map(|letter| {
        let mut row = json!(letter);
        // 投不投由主人决定，不能只看开头一段。
        if letter.status == Status::NeedsOwner {
            row["text"] = json!(letter.body.text);
        }
        row
    });
    let letters: Vec<Value> = letters.collect();
    let mut out = json!({ "key": key, "limit": book::maxRounds, "letters": letters, "peers": rows });
    if let Some(flow) = control.sessions().flows.shown(&key) {
        out["flow"] = flowView(control, flow).await;
    }
    Ok(Out::Data(out))
}
