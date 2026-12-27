//! 会话互通（harnessSessionToolkitDesign §4、§5）：Harness 会话互相读取、发消息、等待和停止。
//! 工具的授权与说明在 `kernelToolkit/sessions.rs`，这里负责执行、授权卡、排队投递，以及页面接口
//! `/api/harness/sessions/*`（仅本机桌面窗口）。

mod book;
mod peers;
mod post;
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
pub(super) use peers::kernelKey;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const maxBodyBytes: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Links,
    Resume,
    Stop,
    Revoke,
    Deliver,
    Cancel,
}

/// `/letters/<编号>/<操作>`。
fn letterPath(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix("/api/harness/sessions/letters/")?.split_once('/')
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let rest = path.strip_prefix("/api/harness/sessions/")?;
        Some(match (method.as_str(), rest) {
            ("GET", "links") => Self::Links,
            ("POST", "resume") => Self::Resume,
            ("POST", "stop") => Self::Stop,
            ("POST", "revoke") => Self::Revoke,
            ("POST", _) => match letterPath(path)?.1 {
                "deliver" => Self::Deliver,
                "cancel" => Self::Cancel,
                _ => return None,
            },
            _ => return None,
        })
    }
}

/// 会话来往的状态。首次用到时创建，停服时停下没做完的投递与提醒。
pub(super) struct Exchange {
    book: Book,
    closed: CancellationToken,
}

impl Exchange {
    fn open(control: &Control) -> Self {
        let (host, kernels) = (Arc::downgrade(&control.desktopHost), control.kernels.clone());
        let announce = move |keys: Vec<String>, letter: Option<&Letter>| {
            if let Some(Ok(Some(hub))) = host.upgrade().map(|host| host.harnessHubForGate()) {
                let letter = letter.map(|letter| {
                    let mut row = json!(letter);
                    row["returns"] = json!(letter.returns());
                    row
                });
                hub.announceSessions(keys, letter);
            }
        };
        let path = control.data.join("harness").join("sessionLinks.json");
        Self {
            book: Book::open(path, announce, move |key| peers::lasting(&kernels, key)),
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

/// 主人停止了会话：之后不再被回复和提醒叫醒。
pub(super) fn ownerStopped(control: &Control, key: &str) {
    if let Some(links) = control.sessionLinks.get() {
        links.book.ownerStopped(key);
    }
}

/// 会话已移除：允许过的失效，没送达的撤回。
pub(super) fn forget(control: &Control, key: &str) {
    control.sessions().book.forget(key);
}

pub(super) fn shutdown(control: &Control) {
    if let Some(links) = control.sessionLinks.get() {
        links.closed.cancel();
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
    let book = &control.sessions().book;
    let letterId = || letterPath(parts.uri.path().trim_end_matches('/')).map(|(id, _)| id).unwrap_or_default();
    let missed = || -> Fail { TurnError::new(StatusCode::CONFLICT, "这条消息已经送达或撤回").into() };
    match op {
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
    }
    ok()
}

/// 与一个会话有关的来往。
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
    Ok(Out::Data(json!({ "key": key, "limit": book::maxRounds, "letters": letters, "peers": rows })))
}
