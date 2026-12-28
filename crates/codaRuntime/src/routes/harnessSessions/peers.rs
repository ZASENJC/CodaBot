//! 会话的两种来源（harnessSessionToolkitDesign §3）：本机内核与远端终端，对外是同一组操作。
//! 差别取自内核自己的能力声明，这里不按内核名判断。
use super::{
    book::{Book, Letter, Peer, Reply},
    rounds::{self, Round},
};
use crate::{
    kernelTurn::Events,
    routes::{Control, harnessAcp::{self, Kernels}, harnessRelay, harnessRemote::ensureOpen, settings::harnessArchive},
};
use coda_harness::remote::{
    RemoteError, RemoteHub,
    agentApi::{SendAction, SendGrant, WaitFor, WaitReason, WaitRequest, waitMaxMs},
    api::{Adapter, AgentState, ControlView, TerminalStatus, TerminalView},
    convApi::{CcSession, ConvPage},
};
use coda_local_kernel::{
    AccessLevel,
    acp::{
        AcpError, AcpVendorId, KernelHub,
        api::{AcpConfigChoice, AcpConfigOption, AcpListSessionsRequest, AcpPromptRequest, AcpSessionDetail},
    },
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const kernelPrefix: &str = "acp:";
const vendors: [AcpVendorId; 4] = [AcpVendorId::Codex, AcpVendorId::Dsh, AcpVendorId::Agy, AcpVendorId::Claude];

fn localVendor(key: &str) -> Option<AcpVendorId> {
    vendors.into_iter().find(|vendor| vendor.asStr() == key)
}
/// 每个工程、每个内核最多列出多少个会话。
const listLimit: usize = 60;
/// 没有收到结束的消息时，隔这么久核对一次还在不在跑。
const checkPoll: Duration = Duration::from_secs(30);
/// 等会话空闲时多久看一次。
const idlePoll: Duration = Duration::from_secs(2);
/// 终端收下消息后，回答最晚多久出现在会话记录里。
const replyGrace: Duration = Duration::from_secs(20);
const replyPoll: Duration = Duration::from_secs(1);
/// 一直空闲着的终端，等空闲不会超过这么久。
const stillIdle: Duration = Duration::from_secs(2);
/// 读远端记录时一页的条数，一次最多往前翻几页。
const pageEntries: usize = 400;
const pagesMax: usize = 8;
/// 远端报来的模型编号最长多少字。
const modelChars: usize = 40;

const working: &str = "正在忙";
pub(super) const leftover: &str = "还有后台任务在跑";
const drafted: &str = "的输入框里有还没发出的内容";
const reclaimed: &str = "主人收回了终端";
pub(super) const missing: &str = "找不到这个会话";
pub(super) const closedTerminal: &str = "对方的终端已经结束，请主人先在左栏续接这个会话";

pub(super) enum Station {
    Kernel { hub: KernelHub, vendor: AcpVendorId, id: String },
    /// `terminal` 为空时终端已经结束，只能读。
    Terminal { hub: Arc<RemoteHub>, session: Box<CcSession>, terminal: Option<Box<TerminalView>> },
}

fn engaged(state: AgentState) -> bool {
    !matches!(state, AgentState::Idle | AgentState::Ended)
}

/// 核对过、可以来往的会话。
pub(super) struct Found {
    pub peer: Peer,
    pub station: Station,
    /// 工作流用它当步骤时，接管远端终端的名义。
    pub run: Option<String>,
}

/// 消息没送成。
pub(super) enum Undelivered {
    /// 对方现在不方便，过会儿再试。原因接在「对方」或「会话」后面读。
    Later(&'static str),
    /// 要主人点过才能送。
    Owner(String),
    Failed(String),
}

/// 会话列表里的一行。
pub(super) struct Line {
    pub found: Found,
    /// 最近活动时间（Unix 毫秒）。
    pub updated: i64,
}

pub(super) fn kernelHub(control: &Control, vendor: AcpVendorId) -> &KernelHub {
    control.kernels.hub(vendor, &control.data, control.model.as_ref(), &control.toolkits)
}

/// 会话键里的内核名 → 显示名。
pub(super) fn kernelName(kernel: &str) -> &'static str {
    match localVendor(kernel) {
        Some(vendor) => vendor.displayName(),
        None => Adapter::ClaudeCode.label(),
    }
}

/// 主人在 Harness 里打开的工程：（目录，名称）。
pub(super) fn projects(control: &Control) -> Vec<(String, String)> {
    let list = harnessRelay::projects(control).unwrap_or_default().into_iter();
    list.filter_map(|item| {
        let directory = item["directory"].as_str()?.to_owned();
        let name = item["name"].as_str().filter(|name| !name.trim().is_empty()).map(str::to_owned);
        let folder = || Path::new(&directory).file_name().map(|name| name.to_string_lossy().into_owned());
        let name = name.or_else(folder).unwrap_or_else(|| directory.clone());
        Some((directory, name))
    })
    .collect()
}

pub(super) fn sameDir(a: &str, b: &str) -> bool {
    Path::new(a) == Path::new(b)
}

/// 打开过但还没说过话的会话是预建的草稿，左栏也不列。
fn draft(detail: &AcpSessionDetail) -> bool {
    detail.messages.is_empty() && !detail.running && !detail.background
}

/// 本机内核会话的编号，与桌面左栏、归档表一致。
pub(in crate::routes) fn kernelKey(vendor: AcpVendorId, id: &str) -> String {
    format!("{kernelPrefix}{}:{id}", vendor.asStr())
}

fn kernelPeer(vendor: AcpVendorId, id: &str, title: &str, (directory, project): (&str, &str)) -> Peer {
    Peer {
        key: kernelKey(vendor, id),
        kernel: vendor.asStr().to_owned(),
        title: title.to_owned(),
        directory: directory.to_owned(),
        project: project.to_owned(),
        host: None,
        alias: None,
    }
}

/// 远端会话。认不出 CLI 的终端不算。
async fn terminal(hub: &Arc<RemoteHub>, session: CcSession, (directory, project): (&str, &str)) -> Option<Found> {
    let key = harnessRelay::tuiKey(&session)?;
    // 与终端标签上的默认名称一致；主人说的标题用 `query` 照样找得到。
    let id: String = session.terminalId.as_ref().unwrap_or(&session.sessionId).chars().take(4).collect();
    let alias = format!("{} {id}", session.adapter.label());
    let peer = Peer {
        kernel: key.split(':').nth(1)?.to_owned(),
        key,
        title: if session.title.trim().is_empty() { alias.clone() } else { session.title.clone() },
        directory: directory.to_owned(),
        project: project.to_owned(),
        host: Some(hub.hostAlias(&session.hostId).await),
        alias: Some(alias),
    };
    // 终端里已经换成别的 CLI 或别的会话时，按没有终端处理：消息、停止都不能打进那个程序。
    let view = hub.ccTerminal(&session);
    let station = Station::Terminal { hub: hub.clone(), session: Box::new(session), terminal: view.map(Box::new) };
    Some(Found { peer, station, run: None })
}

/// 一个工程里能来往的会话，最近活动的在前。
pub(super) async fn list(control: &Control, directory: &str, project: &str) -> Vec<Line> {
    let table = harnessArchive::read(control).unwrap_or_default();
    let hidden = harnessArchive::listed(&table, directory);
    let mut lines = Vec::new();
    for vendor in vendors {
        if vendor == AcpVendorId::Claude && harnessAcp::requireReviewed(control, directory).is_err() {
            continue;
        }
        let hub = kernelHub(control, vendor);
        if !hub.status(false).await.available {
            continue;
        }
        let request = AcpListSessionsRequest { directory: directory.to_owned(), limit: Some(listLimit) };
        let Ok(list) = hub.listSessions(request).await else {
            continue;
        };
        for item in list.sessions {
            let peer = kernelPeer(vendor, &item.sessionId, &item.title, (directory, project));
            if hidden.contains(&peer.key) || hub.relayView(&item.sessionId).is_ok_and(|(detail, _)| draft(&detail)) {
                continue;
            }
            let station = Station::Kernel { hub: hub.clone(), vendor, id: item.sessionId };
            let updated = chrono::DateTime::parse_from_rfc3339(&item.updatedAt).map_or(0, |at| at.timestamp_millis());
            lines.push(Line { found: Found { peer, station, run: None }, updated });
        }
    }
    let remote = control.harnessHub();
    for session in remote.ccSessions().map(|list| list.sessions).unwrap_or_default() {
        if !session.project.as_deref().is_some_and(|home| sameDir(home, directory)) {
            continue;
        }
        let (updated, silent) = (session.updatedAt as i64, session.hasHistory == Some(false));
        let Some(found) = terminal(&remote, session, (directory, project)).await else {
            continue;
        };
        let closed = matches!(found.station, Station::Terminal { terminal: None, .. });
        if !hidden.contains(&found.peer.key) && !(closed && silent) {
            lines.push(Line { found, updated });
        }
    }
    lines.sort_by_key(|line| std::cmp::Reverse(line.updated));
    lines
}

/// 发起调用的会话，按它的组合授权找。
pub(super) fn caller(control: &Control, owner: &str) -> Result<Found, String> {
    for vendor in vendors {
        let Some((hub, id)) = control.kernels.known(vendor).and_then(|hub| Some((hub, hub.sessionByGrant(owner)?))) else {
            continue;
        };
        let (detail, _) = hub.relayView(&id).map_err(|error| error.message)?;
        let (_, project) = projects(control)
            .into_iter()
            .find(|(directory, _)| sameDir(directory, &detail.directory))
            .ok_or("这个会话所在的工程没有在 Harness 里打开")?;
        let peer = kernelPeer(vendor, &id, &detail.title, (&detail.directory, &project));
        return Ok(Found { peer, station: Station::Kernel { hub: hub.clone(), vendor, id }, run: None });
    }
    Err("找不到发起调用的会话，请重新打开这个会话再试".to_owned())
}

/// 模型说的内核：编号或显示名都认。
pub(super) fn vendorNamed(name: &str) -> Option<AcpVendorId> {
    let name = name.trim();
    vendors.into_iter().find(|vendor| [vendor.asStr(), vendor.displayName()].iter().any(|known| known.eq_ignore_ascii_case(name)))
}

/// 按编号找会话。只认主人已打开的工程里、没有归档的会话；`hint` 是最可能的工程目录，先从那里找。
pub(super) async fn find(control: &Control, key: &str, hint: &str) -> Result<Found, String> {
    let gone = || missing.to_owned();
    let mut projects = projects(control);
    projects.sort_by_key(|(directory, _)| !sameDir(directory, hint));
    let home = |directory: &str| projects.iter().find(|(known, _)| sameDir(known, directory));
    let found = match key.strip_prefix(kernelPrefix).and_then(|rest| rest.split_once(':')) {
        Some((vendor, id)) => {
            let vendor = localVendor(vendor).ok_or_else(gone)?;
            let hub = kernelHub(control, vendor);
            let peer = match hub.locate(id) {
                Some((_, scope)) if scope.isScience() => return Err(gone()),
                Some((directory, _)) => {
                    let (directory, project) = home(&directory).ok_or_else(gone)?;
                    let title = hub.relayView(id).map(|(detail, _)| detail.title).unwrap_or_default();
                    Some(kernelPeer(vendor, id, &title, (directory, project)))
                }
                // 工作流的子会话不在列表里，工程由调用方给出。
                None if hub.isStep(id) => home(hint).map(|(directory, project)| kernelPeer(vendor, id, "", (directory, project))),
                None => unopened(control, hub, vendor, id, &projects).await,
            };
            let station = Station::Kernel { hub: hub.clone(), vendor, id: id.to_owned() };
            Found { peer: peer.ok_or_else(gone)?, station, run: None }
        }
        None => {
            let remote = control.harnessHub();
            let mut sessions = remote.ccSessions().map_err(|error| error.message)?.sessions.into_iter();
            let session = sessions.find(|session| harnessRelay::tuiKey(session).as_deref() == Some(key)).ok_or_else(gone)?;
            let (directory, project) = session.project.as_deref().and_then(home).ok_or_else(gone)?;
            terminal(&remote, session, (directory, project)).await.ok_or_else(gone)?
        }
    };
    if found.peer.kernel == "claude" && harnessAcp::requireReviewed(control, &found.peer.directory).is_err() {
        return Err("工程有未审阅的远端改动".to_owned());
    }
    let table = harnessArchive::read(control).unwrap_or_default();
    if harnessArchive::listed(&table, &found.peer.directory).iter().any(|item| item == key) {
        return Err("这个会话已归档，请主人先恢复".to_owned());
    }
    Ok(found)
}

/// 工作流刚开好的子会话，和主会话在同一个工程。
pub(super) fn child(hub: &KernelHub, vendor: AcpVendorId, id: &str, title: &str, main: &Peer) -> Found {
    let peer = kernelPeer(vendor, id, title, (&main.directory, &main.project));
    Found { peer, station: Station::Kernel { hub: hub.clone(), vendor, id: id.to_owned() }, run: None }
}

/// 没有打开的会话不知道在哪个工程，逐个工程找。
async fn unopened(control: &Control, hub: &KernelHub, vendor: AcpVendorId, id: &str, projects: &[(String, String)]) -> Option<Peer> {
    for (directory, project) in projects {
        if vendor == AcpVendorId::Claude && harnessAcp::requireReviewed(control, directory).is_err() {
            continue;
        }
        let request = AcpListSessionsRequest { directory: directory.clone(), limit: None };
        let Ok(list) = hub.listSessions(request).await else {
            continue;
        };
        if let Some(item) = list.sessions.into_iter().find(|item| item.sessionId == id) {
            return Some(kernelPeer(vendor, id, &item.title, (directory, project)));
        }
    }
    None
}

/// 会话键里的本机内核与编号；远端终端的为空。
fn kernelId(key: &str) -> Option<(AcpVendorId, &str)> {
    let (vendor, id) = key.strip_prefix(kernelPrefix)?.split_once(':')?;
    Some((localVendor(vendor)?, id))
}

/// 应用重启后这个会话换成哪个键，不变时为空。
pub(super) fn lasting(kernels: &Kernels, key: &str) -> Option<String> {
    let (vendor, id) = kernelId(key)?;
    kernels.known(vendor)?.lastingId(id).map(|id| kernelKey(vendor, &id))
}

/// 来往列表里对方现在的标题（看不到时为空），以及是不是正在跑。只看现有状态，不打开会话、不启动内核。
pub(super) async fn glance(control: &Control, key: &str) -> (Option<String>, bool) {
    if let Some((vendor, id)) = kernelId(key) {
        return control.kernels.known(vendor).map(|hub| (hub.title(id), hub.activity(id).0)).unwrap_or_default();
    }
    let sessions = control.harnessHubForGate().and_then(|remote| Some((remote.ccSessions().ok()?.sessions, remote)));
    let Some((sessions, remote)) = sessions else {
        return Default::default();
    };
    let Some(session) = sessions.into_iter().find(|session| harnessRelay::tuiKey(session).as_deref() == Some(key)) else {
        return Default::default();
    };
    let running = match &session.terminalId {
        Some(id) => remote.listTerminals().await.terminals.iter().any(|term| &term.terminalId == id && term.agent.inTurn()),
        None => false,
    };
    (Some(session.title), running)
}

/// 模型的来源，和模型菜单的叫法一致；内核自己登录的账号写「自带」。
pub(super) fn sourceOf(vendor: AcpVendorId, choice: &AcpConfigChoice) -> Option<String> {
    let source = choice.source()?;
    Some(if source == vendor.displayName() { format!("{source} 自带") } else { source })
}

/// 按来源分开的显示名，同一个来源里重名的只留一个。
pub(super) fn bySource<'a>(
    vendor: AcpVendorId,
    choices: impl IntoIterator<Item = &'a AcpConfigChoice>,
) -> Vec<(Option<String>, Vec<&'a str>)> {
    let mut groups: Vec<(Option<String>, Vec<&str>)> = Vec::new();
    for choice in choices {
        let source = sourceOf(vendor, choice);
        let at = groups.iter().position(|(known, _)| *known == source).unwrap_or_else(|| {
            groups.push((source, Vec::new()));
            groups.len() - 1
        });
        let names = &mut groups[at].1;
        if !names.contains(&choice.name.as_str()) {
            names.push(&choice.name);
        }
    }
    groups
}

/// 一个会话现在用的模型。远端的只知道名字。
pub(super) struct Model {
    pub name: String,
    pub source: Option<String>,
    pub id: Option<String>,
}

/// 选中的模型。内核还没定下模型时，选中的是空的。
pub(super) fn modelOf(vendor: AcpVendorId, options: &[AcpConfigOption]) -> Option<Model> {
    let option = options.iter().find(|option| option.isModel() && !option.currentValue.is_empty())?;
    let source = option.current().and_then(|choice| sourceOf(vendor, choice));
    Some(Model { name: option.currentName(), source, id: Some(option.currentValue.clone()) })
}

/// 本机装了哪些内核；`lines` 是已知的会话，从打开着的会话里看有哪些模型。
pub(super) async fn kernels(control: &Control, lines: &[Line]) -> Vec<Value> {
    let mut list = Vec::new();
    for vendor in vendors {
        let hub = kernelHub(control, vendor);
        let mut choices: Vec<AcpConfigChoice> = Vec::new();
        for line in lines {
            if let Station::Kernel { hub, vendor: known, id } = &line.found.station
                && *known == vendor
                && let Ok((detail, _)) = hub.relayView(id)
            {
                let option = detail.configOptions.into_iter().find(AcpConfigOption::isModel);
                choices.extend(option.map(|option| option.options).unwrap_or_default());
            }
        }
        let models = bySource(vendor, &choices).into_iter().map(|(source, names)| match source {
            Some(source) => json!({ "source": source, "names": names }),
            None => json!({ "names": names }),
        });
        list.push(json!({
            "kernel": vendor.asStr(),
            "name": vendor.displayName(),
            "available": hub.status(false).await.available,
            "startsAlone": hub.features().sessions.autoStart,
            "readOnlySteps": hub.features().sessions.readOnly,
            "models": models.collect::<Vec<_>>(),
        }));
    }
    list
}

/// 远端 CLI 的权限模式对应哪一档；认不出时为空。
fn terminalLevel(mode: &str) -> Option<AccessLevel> {
    match mode {
        "bypassPermissions" | "danger-full-access" => Some(AccessLevel::Full),
        "auto" | "acceptEdits" | "workspace-write" => Some(AccessLevel::Auto),
        "default" | "plan" | "dontAsk" | "read-only" => Some(AccessLevel::Ask),
        _ => None,
    }
}

impl Found {
    /// 本机内核的会话先打开，之后才读得到记录和权限。
    pub async fn open(&self) -> Result<(), String> {
        match &self.station {
            Station::Kernel { hub, id, .. } => match ensureOpen(hub, &self.peer.directory, id).await {
                Ok(true) => Ok(()),
                Ok(false) => Err("这个会话不在它原来的工程里了".to_owned()),
                Err(fail) => Err(fail.error.message),
            },
            Station::Terminal { .. } => Ok(()),
        }
    }

    /// 眼下看得到的权限档位；没打开、认不出时为空。
    pub fn levelNow(&self) -> Option<AccessLevel> {
        match &self.station {
            Station::Kernel { hub, id, .. } => hub.accessLevel(id),
            Station::Terminal { hub, terminal, .. } => terminalLevel(hub.permissionMode(&terminal.as_ref()?.terminalId)?),
        }
    }

    /// 同上；远端屏幕上看不出来时再查会话记录。
    pub async fn level(&self) -> Option<AccessLevel> {
        let now = self.levelNow();
        let Station::Terminal { hub, terminal: Some(terminal), .. } = &self.station else {
            return now;
        };
        if now.is_some() {
            return now;
        }
        let page = hub.conversationPage(&terminal.terminalId, None, None).await.ok()?;
        terminalLevel(page.meta.permissionMode.as_deref()?)
    }

    /// 收到消息不用主人点就能开始一轮。
    pub fn autoStart(&self) -> bool {
        match &self.station {
            Station::Kernel { hub, .. } => hub.features().sessions.autoStart,
            Station::Terminal { session, .. } => session.adapter.autoStart(),
        }
    }

    /// 能让某一轮按更低的档位执行。
    pub fn lowers(&self) -> bool {
        match &self.station {
            Station::Kernel { hub, .. } => hub.features().sessions.lower,
            Station::Terminal { .. } => false,
        }
    }

    pub fn remote(&self) -> bool {
        matches!(self.station, Station::Terminal { .. })
    }

    /// 远端的终端已经结束，只能读。
    pub fn closed(&self) -> bool {
        matches!(self.station, Station::Terminal { terminal: None, .. })
    }

    /// 内容来自远端，或会话读过不可信内容。
    pub fn tainted(&self) -> bool {
        match &self.station {
            Station::Kernel { hub, id, .. } => hub.sessionTainted(id),
            Station::Terminal { .. } => true,
        }
    }

    pub fn taint(&self) {
        if let Station::Kernel { hub, id, .. } = &self.station {
            hub.taintSession(id);
        }
    }

    /// 有一轮正在跑、在等主人回答，或还有后台活动。远端看不准时按还在跑算。
    pub fn active(&self) -> bool {
        match &self.station {
            Station::Kernel { hub, id, .. } => hub.activity(id) != (false, false),
            Station::Terminal { terminal, .. } => terminal.as_ref().is_some_and(|terminal| engaged(terminal.agent.state)),
        }
    }

    /// 本机会话正在跑的是哪一轮；没有在跑时为空。
    pub fn turn(&self) -> Option<i64> {
        match &self.station {
            Station::Kernel { hub, id, .. } => hub.turnStarted(id),
            Station::Terminal { .. } => None,
        }
    }

    /// 等到它空闲。终端结束、会话移除也算等到。
    pub async fn settled(self) {
        loop {
            let active = match &self.station {
                Station::Kernel { .. } => self.active(),
                Station::Terminal { hub, terminal, .. } => match terminal {
                    Some(terminal) => hub
                        .terminalSummary(&terminal.terminalId)
                        .await
                        .is_ok_and(|now| now.status != TerminalStatus::Ended && engaged(now.agent.state)),
                    None => false,
                },
            };
            if !active {
                return;
            }
            tokio::time::sleep(idlePoll).await;
        }
    }

    /// 会话的状态，给模型看。
    pub fn state(&self) -> &'static str {
        match &self.station {
            Station::Kernel { hub, id, .. } => {
                let asking = |detail: AcpSessionDetail| !(detail.pendingPermissions.is_empty() && detail.pendingElicitations.is_empty());
                if hub.relayView(id).is_ok_and(|(detail, _)| asking(detail)) {
                    return "waitingForOwner";
                }
                match hub.activity(id) {
                    (true, _) => "running",
                    (_, true) => "background",
                    _ => "idle",
                }
            }
            Station::Terminal { terminal, .. } => match terminal.as_ref().map(|terminal| terminal.agent.state) {
                None | Some(AgentState::Ended) => "closed",
                Some(AgentState::Starting) => "starting",
                Some(AgentState::Working) => "running",
                Some(AgentState::AwaitingHuman) => "waitingForOwner",
                Some(AgentState::Idle) => "idle",
                Some(AgentState::Unknown) => "unknown",
            },
        }
    }

    pub fn model(&self) -> Option<Model> {
        match &self.station {
            Station::Kernel { hub, vendor, id } => modelOf(*vendor, &hub.relayView(id).ok()?.0.configOptions),
            // 来自远端的记录文件，只收像模型编号的，免得夹带指令。
            Station::Terminal { session, .. } => {
                let name = session.model.clone().filter(|model| {
                    model.len() <= modelChars && model.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c))
                })?;
                Some(Model { name, source: None, id: None })
            }
        }
    }

    /// 工作流代开的子会话。
    pub fn step(&self) -> bool {
        matches!(&self.station, Station::Kernel { hub, id, .. } if hub.isStep(id))
    }

    /// 在哪台机器的哪个目录里干活。
    pub fn place(&self) -> String {
        match &self.station {
            Station::Kernel { .. } => format!("local:{}", self.peer.directory),
            Station::Terminal { session, .. } => format!("{}:{}", session.hostId, session.cwd),
        }
    }

    /// 同一个内核的会话现在选的权限模式。
    pub fn mode(&self, vendor: AcpVendorId) -> Option<String> {
        let Station::Kernel { hub, vendor: own, id } = &self.station else {
            return None;
        };
        let (detail, _) = hub.relayView(id).ok().filter(|_| *own == vendor)?;
        detail.configOptions.into_iter().find(|option| option.id == "mode").map(|option| option.currentValue)
    }

    /// 对方正被手机控制，或它的工程、终端现在不能动（§5.3）。
    fn blocked(&self, control: &Control) -> Option<&'static str> {
        let phone = |resource: &str| control.harnessRelay.hasControl(resource).then_some("正由手机控制");
        match &self.station {
            Station::Kernel { vendor, id, .. } => phone(&harnessRelay::kernelKey(*vendor, id)).or_else(|| {
                let reviewed = harnessAcp::requireReviewed(control, &self.peer.directory).is_ok();
                (!reviewed).then_some("所在工程有还没审阅的远端改动")
            }),
            Station::Terminal { terminal, .. } => {
                let terminal = terminal.as_ref()?;
                // 自己接管着的不算；被别处接管时发送会报忙。
                let borrowed = self.run.is_none() && matches!(terminal.control, ControlView::Harness { .. });
                phone(&harnessRelay::terminalKey(&terminal.terminalId)).or(borrowed.then_some("的终端正由另一个会话接管"))
            }
        }
    }

    /// 现在不能送消息的原因，接在「对方」或「会话」后面读；可以送时为空。
    pub fn busy(&self, control: &Control) -> Option<&'static str> {
        self.blocked(control).or_else(|| match &self.station {
            Station::Kernel { hub, id, .. } => match hub.activity(id) {
                (true, _) => Some(working),
                (_, true) => Some(leftover),
                _ => None,
            },
            Station::Terminal { hub, terminal, .. } => match terminal.as_ref()?.agent.state {
                // 先只看屏幕：等接管了再发现有草稿，会每秒把主人的画面拉回底部一次。
                AgentState::Idle => hub.promptDrafted(&terminal.as_ref()?.terminalId).then_some(drafted),
                AgentState::Ended => None,
                AgentState::AwaitingHuman => Some("在等主人回答"),
                AgentState::Working => Some(working),
                AgentState::Starting | AgentState::Unknown => Some("的终端还没就绪"),
            },
        })
    }

    /// 远端终端刚收下 `from` 的消息、还没开始跑时停不下来，撤回也晚了。
    pub fn stoppable(&self, book: &Book, from: &str) -> Result<(), String> {
        if !self.active() && book.serving(from, &self.peer.key) {
            return Err("对方刚收下消息，还没开始处理，稍后再停".to_owned());
        }
        Ok(())
    }

    /// 停止对方正在跑的这一轮，返回有没有东西可停。
    pub async fn stop(&self) -> Result<bool, String> {
        if !self.active() {
            return Ok(false);
        }
        match &self.station {
            Station::Kernel { hub, id, .. } => hub.cancelSession(id).await.map_err(|error| error.message)?,
            Station::Terminal { hub, terminal, .. } => {
                let terminal = terminal.as_ref().ok_or(closedTerminal)?;
                // 停在对话框时，停下来等于替主人回绝。工作流停止时这一轮本来就不要了，别的会话来停则留给主人。
                if self.run.is_none() && terminal.agent.state == AgentState::AwaitingHuman {
                    return Err("对方的终端在等主人回答，要主人自己处理".to_owned());
                }
                let action = SendAction { key: Some("Escape".to_owned()), ..Default::default() };
                let (run, grant) = self.terms("sessionStop");
                let sent = hub.agentSend(&terminal.terminalId, run, vec![action], grant).await;
                sent.map_err(|error| error.message)?;
            }
        }
        Ok(true)
    }

    /// 以谁的名义往终端里发：工作流已经接管，其余每次临时借用。
    fn terms<'a>(&'a self, own: &'a str) -> (&'a str, SendGrant) {
        (self.run.as_deref().unwrap_or(own), SendGrant { borrowed: self.run.is_none(), dialogApproved: None })
    }

    /// 从 `before` 往前找符合条件的 `want` 轮，旧到新；第二项是继续往前找的位置，到头时为空。
    pub async fn rounds(
        &self,
        before: Option<u64>,
        want: usize,
        hit: &(dyn Fn(&Round) -> bool + Send + Sync),
    ) -> Result<(Vec<Round>, Option<u64>), String> {
        let (all, more) = match &self.station {
            Station::Kernel { hub, id, .. } => {
                self.open().await?;
                let (detail, _) = hub.relayView(id).map_err(|error| error.message)?;
                let mut all = rounds::ofKernel(&detail.messages);
                all.retain(|round| before.is_none_or(|before| round.at < before));
                (all, None)
            }
            Station::Terminal { .. } => self.turnPages(before, want, hit).await.map_err(|error| error.message)?,
        };
        let mut picked: Vec<Round> = all.iter().rev().filter(|round| hit(round)).take(want).cloned().collect();
        picked.reverse();
        // 找够了就从给出的最早一轮接着往前，没找够就跳过这次看过的。
        let last = if picked.len() == want { picked.first() } else { all.first() };
        let earlier = match (last, all.first()) {
            (Some(last), Some(first)) => (more.is_some() || last.at > first.at).then_some(last.at),
            _ => more,
        };
        Ok((picked, earlier))
    }

    /// 远端记录按页往前读。一轮可能跨页，读过的都留着一起解析。
    async fn turnPages(
        &self,
        before: Option<u64>,
        want: usize,
        hit: &(dyn Fn(&Round) -> bool + Send + Sync),
    ) -> Result<(Vec<Round>, Option<u64>), RemoteError> {
        let (mut entries, mut cursor) = (Vec::new(), before);
        for left in (0..pagesMax).rev() {
            let page = self.page(cursor).await?;
            cursor = page.hasMore.then_some(page.startOffset);
            entries.splice(0..0, page.entries);
            let all = rounds::ofTerminal(&entries);
            if left == 0 || cursor.is_none() || all.iter().filter(|round| hit(round)).count() >= want {
                return Ok((all, cursor));
            }
        }
        Ok((Vec::new(), cursor))
    }

    async fn page(&self, before: Option<u64>) -> Result<ConvPage, RemoteError> {
        let Station::Terminal { hub, session, terminal } = &self.station else {
            return Err(RemoteError::bad("不是终端会话"));
        };
        match terminal {
            Some(terminal) => hub.conversationPage(&terminal.terminalId, before, Some(pageEntries)).await,
            None => hub.ccConversationPage(&session.sessionId, before, Some(pageEntries)).await,
        }
    }

    /// 送出一条消息并等这一轮结束。调用方已核对过 [`Self::busy`]。
    /// 第二项是降权的凭据：引出的活动都停下后由调用方恢复。
    pub async fn deliver(&self, book: &Book, letter: &Letter, text: String) -> (Result<Reply, Undelivered>, Option<Uuid>) {
        match &self.station {
            Station::Kernel { hub, id, .. } => {
                let hold = match self.lower(hub, id, letter).await {
                    Ok(hold) => hold,
                    Err(failure) => return (Err(failure), None),
                };
                if hold.is_some() {
                    book.setHeld(&self.peer.key, Some(letter.body.level));
                }
                if letter.body.tainted {
                    hub.taintSession(id);
                }
                (toKernel(hub, id, letter.mark(), text).await, hold)
            }
            Station::Terminal { hub, session, terminal } => {
                let Some(terminal) = terminal else {
                    return (Err(Undelivered::Failed(closedTerminal.to_owned())), None);
                };
                // 不能降权：主人点头之后它又调高了权限，就重新问。
                let theirs = self.level().await.unwrap_or(AccessLevel::Full);
                if theirs > letter.body.level.max(letter.body.cleared) && !letter.body.delivered {
                    return (Err(Undelivered::Owner("对方的权限比发起方高，要你确认才投递".to_owned())), None);
                }
                (toTerminal(hub, &terminal.terminalId, session.adapter, letter.mark(), self.terms(&letter.id), text).await, None)
            }
        }
    }

    /// 这一轮不能高于发起方：更高时先降下来（§5.2）。
    async fn lower(&self, hub: &KernelHub, id: &str, letter: &Letter) -> Result<Option<Uuid>, Undelivered> {
        // 认不出的按最高算。
        let theirs = hub.accessLevel(id).unwrap_or(AccessLevel::Full);
        if theirs <= letter.body.level {
            return Ok(None);
        }
        let cleared = letter.flow.is_some() && theirs <= letter.body.cleared;
        match hub.holdAt(id, letter.body.level).await {
            Ok(hold) => Ok(Some(hold)),
            Err(error) if error.code == Some("ACP_TURN_RUNNING") => Err(Undelivered::Later(working)),
            // 主人看着消息点了投递，或在工作流里同意过，就按对方现在的权限执行。
            Err(_) if letter.body.delivered || cleared => Ok(None),
            Err(error) => {
                tracing::info!(code = error.code, "收件会话没能临时降权，改由主人确认");
                Err(Undelivered::Owner("对方的权限比发起方高，要你确认才投递".to_owned()))
            }
        }
    }

    /// 插进对方正在跑的这一轮。不另开一轮就没法临时降权，所以对方不能比发起方高。
    /// 对方不支持、现在不能动、正锁着权限处理别的消息、每条都要主人点，或已经停下时为空，由调用方改为排队。
    pub async fn interject(&self, control: &Control, letter: &Letter, text: String) -> Option<Run> {
        let Station::Kernel { hub, id, .. } = &self.station else {
            return None;
        };
        // 正在处理远端来信时不能插：那一轮的回答会发到远端。
        let able = self.autoStart() && hub.features().steering && hub.activity(id).0 && !hub.held(id);
        let level = self.levelNow().is_some_and(|level| level <= letter.body.level);
        if !able || !level || self.blocked(control).is_some() {
            return None;
        }
        if letter.body.tainted {
            hub.taintSession(id);
        }
        Run::start(hub, id, letter.mark(), AcpPromptRequest { text, ..Default::default() }).await.ok()
    }
}

/// 本机会话里由一条消息引起的一轮。
pub(super) struct Run {
    hub: KernelHub,
    id: String,
    /// 消息开头写的编号，据此在会话记录里找到这一轮。
    mark: String,
    events: Events,
}

impl Run {
    async fn start(hub: &KernelHub, id: &str, mark: &str, request: AcpPromptRequest) -> Result<Self, AcpError> {
        // 发送前就订阅，免得漏掉很快结束的回合。
        let events = Events::open(hub, id);
        hub.promptSession(id, request).await?;
        Ok(Self { hub: hub.clone(), id: id.to_owned(), mark: format!("#{mark}"), events })
    }

    /// 等这一轮结束，取它的结论。授权卡和提问卡由 Harness 页面上的主人回答，这里只等结果。
    pub async fn conclude(mut self) -> Reply {
        // 收到结束消息时记录里还没有下一轮，途中补充的话都算这一轮的。没收到时主人可能已经又问了别的，只取到下一次提问。
        let (stopped, whole, tokens) = loop {
            match tokio::time::timeout(checkPoll, self.events.finished()).await {
                Ok(Some(end)) => break (end.cancelled, true, end.usage.map_or(0, |usage| usage.totalTokens)),
                // 事件流断开，或会话已经移除：不会再收到结束的消息。
                _ if !self.hub.activity(&self.id).0 => break (false, false, 0),
                Ok(None) => self.events = Events::open(&self.hub, &self.id),
                Err(_) => {}
            }
        };
        let Ok((detail, _)) = self.hub.relayView(&self.id) else {
            return Reply::failed("对方会话已经移除".to_owned());
        };
        let round = rounds::ofRun(&detail.messages, &self.mark, whole);
        let mut reply = Reply { tokens, ..round.reply(stopped, self.hub.sessionTainted(&self.id)) };
        if !stopped {
            reply.error = self.hub.turnError(&self.id);
        }
        reply
    }
}

async fn toKernel(hub: &KernelHub, id: &str, mark: &str, text: String) -> Result<Reply, Undelivered> {
    // 只开新回合：主人刚好先发了一条时放回队列，不并进主人的回合。
    let request = AcpPromptRequest { text, exclusive: true, ..Default::default() };
    match Run::start(hub, id, mark, request).await {
        Ok(run) => Ok(run.conclude().await),
        Err(error) if error.code == Some("ACP_TURN_RUNNING") => Err(Undelivered::Later(working)),
        Err(error) => Err(Undelivered::Failed(error.message)),
    }
}

async fn toTerminal(
    hub: &Arc<RemoteHub>,
    terminalId: &str,
    adapter: Adapter,
    mark: &str,
    (run, grant): (&str, SendGrant),
    text: String,
) -> Result<Reply, Undelivered> {
    let action = SendAction { message: Some(text), ..Default::default() };
    let sent = hub.agentSend(terminalId, run, vec![action], grant).await.map_err(|error| match error.code {
        Some("AGENT_BUSY" | "CONTROL_BUSY" | "DIALOG_CHANGED") => Undelivered::Later(working),
        Some("PROMPT_NOT_EMPTY") => Undelivered::Later(drafted),
        Some("CONTROL_REQUIRED") => Undelivered::Failed(reclaimed.to_owned()),
        _ => Undelivered::Failed(error.message),
    })?;
    if sent.reclaimed && sent.applied == 0 {
        return Err(Undelivered::Failed(reclaimed.to_owned()));
    }
    let mut idleSince: Option<Instant> = None;
    // 终端没有明确的结束信号：空闲下来，且会话记录里已经有这条消息的回答，才算做完。
    loop {
        let asked = Instant::now();
        let request = WaitRequest { waitFor: WaitFor::Idle, matchPattern: None, timeoutMs: Some(waitMaxMs) };
        let waited = hub.agentWait(terminalId, run, request).await.map_err(|error| Undelivered::Failed(error.message))?;
        match waited.reason {
            WaitReason::Matched => {}
            WaitReason::Timeout => continue,
            WaitReason::ControlReclaimed => return Err(Undelivered::Failed(reclaimed.to_owned())),
            WaitReason::Ended => return Err(Undelivered::Failed("对方的终端结束了，没有拿到回答".to_owned())),
        }
        // 等了一阵才空闲：刚做完，从现在起算。
        if asked.elapsed() >= stillIdle {
            idleSince = None;
        }
        let late = idleSince.get_or_insert_with(Instant::now).elapsed() >= replyGrace;
        let page = match sent.transcriptOffset {
            Some(offset) => hub.conversationAfter(terminalId, offset, Some(pageEntries)).await.ok(),
            None => None,
        };
        let answer = page.map(|page| rounds::answerAfter(&page.entries, &format!("#{mark}")));
        match answer {
            Some(round) if late || round.interrupted || !round.answer.trim().is_empty() => {
                let stopped = round.interrupted;
                return Ok(round.reply(stopped, true));
            }
            None if late => {
                return Err(Undelivered::Failed(format!("{} 收下了消息，但读不到它的会话记录", adapter.label())));
            }
            _ => tokio::time::sleep(replyPoll).await,
        }
    }
}
