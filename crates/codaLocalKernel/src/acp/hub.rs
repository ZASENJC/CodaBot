//! 应用级 `AcpHub`：每个供应商（`AcpVendor`）一个中枢，按工程目录隔离托管该供应商的 ACP 连接（官方 `agy acp`、`dsh acp`、`grok agent stdio`，
//! 子进程 `cwd` 绑定为各自工程目录），管理会话状态、历史回放、权限/提问挂起回执与单条多路复用事件流。

mod carry;
mod dshActions;
mod dshSession;
mod session;
use dshSession::ElicitReply;
use session::{DshState, EarlySessionUpdates, ModelAlias, SessionState, TurnEnd, turnEvent};
use super::AcpError;
use super::inject::{InjectOptions, LetterGuard, McpInjector};
use super::stream::{AcpEventStream, EventStreams};
use super::vendor::{AcpVendor, AcpVendorId, LaunchSpec, VendorFeatures, VendorProbe, clientName};
use crate::action::{KernelAction, KernelActionResult};
use crate::quota::AccountQuota;
use crate::scope::{AccessLevel, AskHold, Confirm, KernelSurface, SessionScope, StepAccess, elsewhere};
use crate::steps::StepSessions;
use super::api::{
    AcpAgentCapabilities, AcpAuthMethod, AcpAuthRequest, AcpAuthResponse, AcpAuthState,
    AcpCloseSessionRequest, AcpConfigOption, AcpCreateSessionRequest,
    AcpElicitReplyRequest, AcpElicitRequest, AcpListSessionsRequest, AcpListSessionsResponse,
    AcpMessage, AcpOpenSessionRequest,
    AcpPermissionReplyRequest, AcpPermissionRequest, AcpPromptCapabilities, AcpPromptRequest, AcpPromptResponse, AcpSessionDetail,
    AcpSetConfigRequest, AcpSetConfigResponse, AcpSettings, AcpSettingsUpdateRequest,
    AcpSessionSummary, AcpStatusResponse, AcpStreamEvent, AcpTierInfo,
    AcpRouterState, AcpRouterStatus, AcpVersionCheck,
};
use super::api::AcpLiveKind;
use super::dsh::mcpReplyWithin;
use super::dshHost::{DshConfirm, DshLiveEvent, DshLiveKind, DshPluginEvent};
use super::{agyLog, dshLog, grok};
use super::timestamp::nowMs;
use super::dshRouter::{Change, RouterEntry, RouterView, readOnlyPreset};
use super::mapper::{
    isAuthRequiredError, isModeOption, isModelOption, isReadableHistoryUpdate, parseConfigOptions, parseElicitRequest,
    parseInitializeResult, parsePermissionRequest, parseSessionList, parseSessionOptions, parseTierInfo,
    parseUsage, usableModel,
};
use super::prompt::buildPromptBlocks;
use super::protocol::{AcpConnection, InboundMessage, JsonRpcError};
use crate::validateCodingDirectory;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc, watch};
use uuid::Uuid;

const initTimeout: Duration = Duration::from_secs(20);
const rpcTimeout: Duration = Duration::from_secs(30);
const authTimeout: Duration = Duration::from_secs(300);
// ACT: 较早的 agy（1.5.14 及以前）在后台命令还在跑时就结束回合，命令跑完后自己醒来接着输出，这段输出没有开始与结束信号，
// 安静这么久才算它说完。上限：中途停顿超过这个时长时后台运行态会先收起、再有输出时重新亮起；ACP 有了空闲信号后改用信号。
const autonomousQuiet: Duration = Duration::from_secs(15);

struct PendingPermission {
    request: AcpPermissionRequest,
    rpcId: Value,
    conn: Arc<AcpConnection>,
    /// 已经告诉页面；`dsh` 的卡片要先等一下它的理由。
    shown: bool,
}

struct PendingElicit {
    request: AcpElicitRequest,
    reply: ElicitReply,
    conn: Arc<AcpConnection>,
}

#[derive(Clone, Debug)]
pub struct AcpPulseRunningSession {
    pub surface: KernelSurface,
    pub sessionId: String,
    pub directory: String,
    pub title: String,
    pub startedAtMs: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct AcpPulsePendingItem {
    pub surface: KernelSurface,
    pub kind: &'static str,
    pub requestId: String,
    pub sessionId: String,
    pub directory: String,
    pub title: String,
    pub toolName: String,
}

#[derive(Clone, Debug, Default)]
pub struct AcpPulseSnapshot {
    /// 快照所属的供应商（`agy` / `dsh`），脉搏条跳转时据此选中枢。
    pub vendor: &'static str,
    pub running: Vec<AcpPulseRunningSession>,
    pub pending: Vec<AcpPulsePendingItem>,
}

struct RuntimeMeta {
    evidence: crate::compatibility::Evidence,
    probe: Option<VendorProbe>,
    agentName: Option<String>,
    agentVersion: Option<String>,
    authState: AcpAuthState,
    authMethods: Vec<AcpAuthMethod>,
    tier: Option<AcpTierInfo>,
    promptCapabilities: AcpPromptCapabilities,
    capabilities: AcpAgentCapabilities,
    supportsResume: bool,
    supportsLoad: bool,
    supportsList: bool,
    supportsSystemPromptAppend: bool,
    launchArgs: Vec<String>,
    lastError: Option<(Option<String>, String)>,
}

impl Default for RuntimeMeta {
    fn default() -> Self {
        Self {
            evidence: Default::default(),
            probe: None,
            agentName: None,
            agentVersion: None,
            authState: AcpAuthState::Unknown,
            authMethods: Vec::new(),
            tier: None,
            promptCapabilities: AcpPromptCapabilities::default(),
            capabilities: AcpAgentCapabilities::default(),
            supportsResume: false,
            supportsLoad: false,
            supportsList: false,
            supportsSystemPromptAppend: false,
            launchArgs: Vec::new(),
            lastError: None,
        }
    }
}

enum ConnSlot {
    Connecting(watch::Receiver<bool>),
    Ready(Arc<AcpConnection>),
}

impl ConnSlot {
    fn aliveConn(&self) -> Option<&Arc<AcpConnection>> {
        match self {
            Self::Ready(conn) if !conn.isClosed() => Some(conn),
            _ => None,
        }
    }

    fn isSameConnecting(&self, rx: &watch::Receiver<bool>) -> bool {
        matches!(self, Self::Connecting(cur) if cur.same_channel(rx))
    }
}

/// 按规范化工程目录隔离的 `agy acp` 连接池（仅由短同步锁保护，不在持锁期间执行 I/O 或 RPC）：
/// - `workspaces`：每个工程目录对应独立 `agy acp` 子进程（启动 `cwd` 即该工程目录），
///   避免 `agy` 在单进程内跨工程累积 Active Workspaces 或将宿主启动目录混入工作区与规则；`agy` 的完全访问是启动参数，
///   开与不开的会话各用一个进程；
/// - `control`：仅在尚无活跃工程连接时承接无目录管理请求（`status` / `authenticate` / `listSessions`），
///   绝不承载具体工程的 `session/new` 或 `session/load`。
#[derive(Default)]
struct ConnPool {
    workspaces: HashMap<String, ConnSlot>,
    control: Option<ConnSlot>,
    controlUsers: usize,
}

impl ConnPool {
    fn hasAlive(&self) -> bool {
        self.workspaces.values().any(|s| s.aliveConn().is_some())
            || self.control.as_ref().is_some_and(|s| s.aliveConn().is_some())
    }

    fn anyAliveWorkspace(&self) -> Option<Arc<AcpConnection>> {
        // 列原生历史与浏览器登录都不能借用 Coda 模型进程。
        self.workspaces.values().filter_map(ConnSlot::aliveConn)
            .find(|conn| conn.grokCatalog.get().is_none()).cloned()
    }

    fn hasAliveWorkspace(&self) -> bool {
        self.anyAliveWorkspace().is_some()
    }

    fn takeReadyControl(&mut self) -> Option<Arc<AcpConnection>> {
        match self.control {
            Some(ConnSlot::Ready(_)) => match self.control.take() {
                Some(ConnSlot::Ready(conn)) => Some(conn),
                _ => None,
            },
            _ => None,
        }
    }

    fn removeConn(&mut self, target: &Arc<AcpConnection>) -> bool {
        let mut removed = false;
        if matches!(&self.control, Some(ConnSlot::Ready(c)) if Arc::ptr_eq(c, target)) {
            self.control = None;
            removed = true;
        }
        let before = self.workspaces.len();
        self.workspaces
            .retain(|_, slot| !matches!(slot, ConnSlot::Ready(c) if Arc::ptr_eq(c, target)));
        if self.workspaces.len() != before {
            removed = true;
        }
        removed
    }

    fn takeAll(&mut self) -> Vec<Arc<AcpConnection>> {
        let mut list = Vec::with_capacity(self.workspaces.len() + 1);
        if let Some(ConnSlot::Ready(ctrl)) = self.control.take() {
            list.push(ctrl);
        }
        for (_, slot) in self.workspaces.drain() {
            if let ConnSlot::Ready(conn) = slot {
                list.push(conn);
            }
        }
        list
    }
}

/// 异步在阻塞池关闭单条连接，避免在持锁或 Tokio worker 线程上阻塞等待进程退出与线程 join。
fn spawnShutdown(conn: Arc<AcpConnection>) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || conn.shutdown());
    } else {
        conn.shutdown();
    }
}

/// 借用 `control` 连接期间的在途守卫：既阻止在途认证/探测时被顺手回收，
/// 又在最后一位借用者释放且已有活跃工程连接时立即退休闲置的 `control` 进程。
struct ControlGuard {
    hub: Arc<AcpHub>,
}

impl ControlGuard {
    fn new(hub: Arc<AcpHub>) -> Self {
        Self { hub }
    }
}

impl Drop for ControlGuard {
    fn drop(&mut self) {
        let retired = {
            let mut pool = self.hub.conns.lock();
            pool.controlUsers = pool.controlUsers.saturating_sub(1);
            if pool.controlUsers == 0 && pool.hasAliveWorkspace() {
                pool.takeReadyControl()
            } else {
                None
            }
        };
        if let Some(ctrl) = retired {
            spawnShutdown(ctrl);
        }
    }
}

/// 连接占位守卫：确保 `spawnConnected` 失败或所在 Future 被取消时，及时撤回 `Connecting` 槽位并唤醒等待方。
struct ConnectingGuard {
    hub: Arc<AcpHub>,
    workspaceKey: Option<String>,
    tx: watch::Sender<bool>,
    rx: watch::Receiver<bool>,
    committed: bool,
}

impl ConnectingGuard {
    fn new(
        hub: Arc<AcpHub>,
        workspaceKey: Option<String>,
        tx: watch::Sender<bool>,
        rx: watch::Receiver<bool>,
    ) -> Self {
        Self {
            hub,
            workspaceKey,
            tx,
            rx,
            committed: false,
        }
    }

    fn finish(mut self) {
        self.committed = true;
        let _ = self.tx.send(true);
    }
}

impl Drop for ConnectingGuard {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        {
            let mut pool = self.hub.conns.lock();
            match &self.workspaceKey {
                Some(key) => {
                    if pool.workspaces.get(key).is_some_and(|s| s.isSameConnecting(&self.rx)) {
                        pool.workspaces.remove(key);
                    }
                }
                None => {
                    if pool.control.as_ref().is_some_and(|s| s.isSameConnecting(&self.rx)) {
                        pool.control = None;
                    }
                }
            }
        }
        let _ = self.tx.send(true);
    }
}

/// 启动守卫：确保 `spawnConnected` 在 `initialize` 握手完成前失败或所属 Future 被取消时，
/// 同步清理覆盖层与模型桥登记，并经阻塞池异步关闭可能已启动的子进程。
struct SpawnGuard {
    hub: Arc<AcpHub>,
    spec: Option<LaunchSpec>,
    conn: Option<Arc<AcpConnection>>,
}

impl SpawnGuard {
    fn new(hub: Arc<AcpHub>, spec: LaunchSpec) -> Self {
        Self {
            hub,
            spec: Some(spec),
            conn: None,
        }
    }

    fn setConn(&mut self, conn: Arc<AcpConnection>) {
        self.conn = Some(conn);
    }

    fn disarm(&mut self) -> Option<LaunchSpec> {
        self.conn = None;
        self.spec.take()
    }
}

impl Drop for SpawnGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if self.hub.bot && self.hub.injector.lock().is_none()
                && let Ok(runtime) = tokio::runtime::Handle::try_current()
            {
                // 菜单取消时尚在握手的进程还没有入池，随本次查询一起等待退出。
                *self.hub.previewExit.lock() = Some(runtime.spawn_blocking(move || conn.shutdown()));
            } else {
                spawnShutdown(conn);
            }
        }
        if let Some(spec) = self.spec.take() {
            self.hub.releaseSpec(&spec);
        }
    }
}

const maxHistoryProbes: usize = 512;
const maxSessionLoadLocks: usize = 256;
const maxEarlyUpdates: usize = 64;
const earlyUpdateTtl: Duration = Duration::from_secs(60);
/// `dsh` 的 `session/list` 每页约 100 条，列会话最多翻这么多页。
const maxListPages: usize = 20;
const maxHiddenSessions: usize = 512;
/// `agy` 开启 `--process-per-session` 时每个会话占一个进程，每个工程最多留这么多个空闲会话。
const maxWarmSessionsPerWorkspace: usize = 4;
/// `dsh` 与 Codex 的每个会话各带几个工具包进程，全部工程加起来最多留这么多个空闲会话。
pub(crate) const maxWarmSessions: usize = 6;
const probeLoadTimeout: Duration = Duration::from_secs(10);
const probeCloseTimeout: Duration = Duration::from_secs(5);
const usageCacheTtlMs: i64 = 30_000;
/// 新建 / 续接 `dsh` 会话后最多等多久，让模型路由插件连上并报出权限预设（超时就照常返回，预设随事件补上）。
const routerWait: Duration = Duration::from_secs(3);

struct ProbeEntry {
    sawHistory: bool,
    rx: watch::Receiver<bool>,
}

/// 探测守卫：确保只读历史探测结束、取消或失败时及时移出 `probingSessions` 并唤醒等待的 `openSession`。
struct ProbeGuard {
    hub: Arc<AcpHub>,
    sessionId: String,
    tx: watch::Sender<bool>,
}

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        self.hub.probingSessions.lock().remove(&self.sessionId);
        let _ = self.tx.send(true);
    }
}

/// 在途新建/分叉会话守卫：标记该连接正在等待 `session/new` 或 `session/fork` 返回，
/// 允许 `handleSessionUpdate` 暂存先于结果帧到达的初始化与配置通知；全部在途创建结束后清理该连接残留暂存。
struct PendingCreationGuard {
    hub: Arc<AcpHub>,
    connPtr: usize,
}

impl PendingCreationGuard {
    fn new(hub: Arc<AcpHub>, conn: &Arc<AcpConnection>) -> Self {
        let connPtr = Arc::as_ptr(conn) as usize;
        {
            let mut creating = hub.creatingConns.lock();
            *creating.entry(connPtr).or_insert(0) += 1;
        }
        Self { hub, connPtr }
    }
}

impl Drop for PendingCreationGuard {
    fn drop(&mut self) {
        let mut early = self.hub.earlyUpdates.lock();
        let mut creating = self.hub.creatingConns.lock();
        let empty = match creating.get_mut(&self.connPtr) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            Some(_) => {
                creating.remove(&self.connPtr);
                true
            }
            None => true,
        };
        if empty {
            early.retain(|_, item| item.connPtr != self.connPtr);
        }
    }
}

/// 同一会话的加载和关闭串行，不同会话互不等待。各内核独立持有锁表。
#[derive(Default)]
pub(crate) struct SessionLoadLocks {
    locks: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
}

impl SessionLoadLocks {
    pub(crate) fn get(&self, sessionId: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock();
        if let Some(existing) = locks.get(sessionId).and_then(std::sync::Weak::upgrade) {
            return existing;
        }
        if locks.len() >= maxSessionLoadLocks {
            locks.retain(|_, weak| weak.strong_count() > 0);
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(sessionId.to_owned(), Arc::downgrade(&lock));
        lock
    }
}

pub struct AcpHub {
    projectHistory: std::sync::OnceLock<Arc<crate::history::ProjectHistory>>,
    vendor: Arc<dyn AcpVendor>,
    bot: bool,
    previewExit: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// 供应商能力声明（构造时取一次，之后不变）。
    features: VendorFeatures,
    harnessDir: PathBuf,
    clientVersion: String,
    settings: Mutex<AcpSettings>,
    meta: Mutex<RuntimeMeta>,
    conns: Mutex<ConnPool>,
    sessions: Mutex<HashMap<String, SessionState>>,
    /// 回合开始、断连收尾、ACP 通知与实时分片共用一把排序锁，状态变更和广播保持同序。
    /// 总在会话锁之前获取，释放会话锁后再广播，磁盘与进程操作留在排序锁外。
    liveOrder: Mutex<()>,
    /// 记录经 Coda Harness 创建/打开的会话归属目录（仅非机密索引）。
    sessionDirs: Mutex<HashMap<String, String>>,
    /// 用户主动从左栏移除的 ACP 会话 ID（仅非机密索引，防止外部会话在下次刷新时重新出现）。
    hiddenSessions: Mutex<HashSet<String>>,
    /// 工作流代开的子会话。
    steps: StepSessions,
    /// 只读历史可读性探测缓存：`sessionId -> (updatedAt, hasReadableHistory)`。
    historyProbes: Mutex<HashMap<String, (String, bool)>>,
    /// 当前正在执行只读历史探测的会话；期间其 `session/update` 通知不写入 `sessions`、不向外广播。
    probingSessions: Mutex<HashMap<String, ProbeEntry>>,
    pendingPermissions: Mutex<HashMap<String, PendingPermission>>,
    pendingElicitations: Mutex<HashMap<String, PendingElicit>>,
    streams: EventStreams,
    /// 各会话最近一轮的失败原因，新回合开始时清除。失败只经事件流通知，后来才读取会话的一端从这里补看。
    turnErrors: Mutex<HashMap<String, String>>,
    /// 远程工具包注入实现（由宿主装配；未装配时照常传空 `mcpServers`）。
    injector: Mutex<Option<Arc<dyn McpInjector>>>,
    /// 官方 `agy usage --json` 内存额度缓存（仅驻留内存，不落盘；只有提供额度的供应商用）。
    usageCache: Mutex<Option<AccountQuota>>,
    /// 串行化额度刷新请求，避免连点同时拉起多个 `agy usage` 子进程。
    usageLock: tokio::sync::Mutex<()>,
    /// 按 `sessionId` 串行化打开、就绪检查与关闭操作，防止并发重复回放、授权覆盖与 `dsh` 误关在途会话。
    sessionLoadLocks: SessionLoadLocks,
    /// `session/new` / `session/fork` 在途创建计数（`connPtr -> count`）；锁序为 `liveOrder -> sessions -> earlyUpdates -> creatingConns`。
    creatingConns: Mutex<HashMap<usize, usize>>,
    /// `session/new` / `session/fork` 返回前到达的未知会话初始化/配置类通知暂存（上限 `maxEarlyUpdates`、TTL `earlyUpdateTtl`）。
    earlyUpdates: Mutex<HashMap<String, EarlySessionUpdates>>,
    /// `dsh` 模型路由插件的进程级状态：模型桥登记号 -> 该进程（工程目录连接）。只在锁内读写、不跨锁持有，
    /// 且持有它时不再去拿 `sessions`（先拷出快照再动会话表）。
    routers: Mutex<HashMap<String, RouterEntry>>,
    /// 登记表有变化时唤醒等待插件就绪的新建 / 续接流程。
    routerWake: Notify,
}

impl AcpHub {
    pub fn botInputCapabilities(&self) -> AcpPromptCapabilities {
        self.meta.lock().promptCapabilities.clone()
    }

    /// 单聊独占的进程由 agy 决定默认权限。
    pub fn forBot(root: PathBuf, version: &str) -> Arc<Self> {
        Self::build(root, version.into(), Arc::new(super::agy::AgyVendor), true)
    }

    /// 创建指定供应商的中枢；持久化文件按供应商分开（`agy` 沿用 `acp*.json`，`dsh` 用 `dsh*.json`）。
    pub fn new(
        harnessDir: PathBuf,
        clientVersion: impl Into<String>,
        vendor: Arc<dyn AcpVendor>,
    ) -> Arc<Self> {
        Self::build(harnessDir, clientVersion.into(), vendor, false)
    }

    fn build(
        harnessDir: PathBuf,
        clientVersion: String,
        vendor: Arc<dyn AcpVendor>,
        bot: bool,
    ) -> Arc<Self> {
        let prefix = vendor.id().filePrefix();
        let settings = match vendor.id() {
            _ if bot => AcpSettings { browserToolkit: false, ..Default::default() },
            AcpVendorId::Generic => AcpSettings {
                remoteToolkit: false,
                workspaceToolkit: false,
                browserToolkit: false,
                memoryToolkit: false,
                sessionToolkit: false,
                ..Default::default()
            },
            AcpVendorId::Claude => AcpSettings {
                fullAccess: false,
                ..loadSettings(&harnessDir, prefix)
            },
            AcpVendorId::Grok => AcpSettings {
                sessionToolkit: false,
                fullAccess: false,
                ..loadSettings(&harnessDir, prefix)
            },
            _ => loadSettings(&harnessDir, prefix),
        };
        let sessionDirs = loadSessionDirs(&harnessDir, prefix);
        let hiddenSessions = loadHiddenSessions(&harnessDir, prefix);
        let steps = StepSessions::load(&harnessDir, prefix);
        let launchArgs = vendor.previewArgs(&settings);
        let meta = RuntimeMeta {
            launchArgs,
            ..Default::default()
        };
        let hub = Arc::new(Self {
            projectHistory: Default::default(),
            features: vendor.features(),
            vendor,
            bot,
            previewExit: Mutex::new(None),
            harnessDir,
            clientVersion,
            settings: Mutex::new(settings),
            meta: Mutex::new(meta),
            conns: Mutex::new(ConnPool::default()),
            sessions: Mutex::new(HashMap::new()),
            liveOrder: Mutex::new(()),
            sessionDirs: Mutex::new(sessionDirs),
            hiddenSessions: Mutex::new(hiddenSessions),
            steps,
            historyProbes: Mutex::new(HashMap::new()),
            probingSessions: Mutex::new(HashMap::new()),
            pendingPermissions: Mutex::new(HashMap::new()),
            pendingElicitations: Mutex::new(HashMap::new()),
            turnErrors: Mutex::new(HashMap::new()),
            streams: EventStreams::default(),
            injector: Mutex::new(None),
            usageCache: Mutex::new(None),
            usageLock: tokio::sync::Mutex::new(()),
            sessionLoadLocks: SessionLoadLocks::default(),
            creatingConns: Mutex::new(HashMap::new()),
            earlyUpdates: Mutex::new(HashMap::new()),
            routers: Mutex::new(HashMap::new()),
            routerWake: Notify::new(),
        });
        // 上次运行遗留的覆盖层（含一次性引导令牌）先清掉，再把插件事件的接收器交给供应商。
        hub.vendor.sweepStale();
        let weak = Arc::downgrade(&hub);
        hub.vendor.setPluginSink(Arc::new(move |ticket, event| {
            if let Some(hub) = weak.upgrade() {
                hub.onPluginEvent(ticket, event);
            }
        }));
        hub
    }

    /// 装配远程/协作空间/浏览器工具包注入（宿主在创建中枢后调用一次），并订阅受控浏览器活动以联动父会话画面。
    pub fn setMcpInjector(self: &Arc<Self>, injector: Arc<dyn McpInjector>) {
        let weak = Arc::downgrade(self);
        injector.setBrowserSink(Arc::new(move |grantId, browserSessionId| {
            if let Some(hub) = weak.upgrade() {
                hub.onBrowserActivity(grantId, browserSessionId);
            }
        }));
        *self.injector.lock() = Some(injector);
    }

    pub fn grantToolsFull(&self, grant: &str) -> bool {
        self.sessionByGrant(grant).is_some_and(|id| self.toolsFull(&id))
    }

    pub fn toolsFull(&self, sessionId: &str) -> bool {
        self.sessions.lock().get(sessionId).is_some_and(|state| state.toolsFull && state.held.is_none())
    }

    pub(crate) fn setToolAccess(&self, sessionId: &str, full: bool) -> Result<(), AcpError> {
        let mut sessions = self.sessions.lock();
        let state = sessions.get_mut(sessionId)
            .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
        if state.scope != SessionScope::default() || state.working() || state.held.is_some() || state.toolkitGrant.is_none() {
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请在空闲的主会话中调整 Coda 工具授权"));
        }
        state.toolsFull = full;
        drop(sessions);
        self.broadcast(AcpStreamEvent::ToolAccess { sessionId: sessionId.to_owned(), full });
        Ok(())
    }

    /// 只采纳模型桥确认的路由，原生内核的模型名不能用来选择 Coda 供应商。
    pub fn browserModel(&self, grantId: &str) -> Option<(String, Option<String>)> {
        let sessions = self.sessions.lock();
        let session = sessions.values().find(|s| s.toolkitGrant.as_deref() == Some(grantId))?;
        let value = session.turnModel()?;
        let id = crate::codex::mapper::registeredCodaModelId(value, &self.routerOf(session)?)?;
        match self.vendor.id() {
            AcpVendorId::Grok | AcpVendorId::Claude => {
                let ticket = session.conn.as_ref()?.modelTicket.clone()?;
                Some((id, Some(ticket)))
            }
            AcpVendorId::Dsh => {
                let (route, _) = crate::codex::mapper::decodeModelValue(value)?;
                let current = session.modelAlias.as_ref()?(&route, &id)?;
                (current == id).then_some((id, None))
            }
            _ => None,
        }
    }

    /// 受控浏览器工具包上报该授权关联的浏览器会话变化（含子代理调用 `coda-browser`）。
    fn onBrowserActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let updated = {
            let mut guard = self.sessions.lock();
            guard
                .values_mut()
                .find(|s| s.toolkitGrant.as_deref() == Some(grantId))
                .and_then(|state| {
                    if state.browserSessionId == browserSessionId {
                        return None;
                    }
                    state.browserSessionId = browserSessionId.clone();
                    state.lastTouched = Instant::now();
                    Some(state.sessionId.clone())
                })
        };
        if let Some(sessionId) = updated {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                title: None,
                configOptions: None,
                commands: None,
                running: None,
                usage: None,
                contextUsage: None,
                plan: None,
                focus: None,
                background: None,
                router: None,
                browserSessionId: Some(browserSessionId.unwrap_or_default()),
            });
        }
    }

    fn supportsProcessPerSession(&self) -> bool {
        self.vendor.id() == AcpVendorId::Agy
            && self
                .meta
                .lock()
                .probe
                .as_ref()
                .is_some_and(|p| p.supportsProcessPerSession)
    }

    fn attachSessionMeta(&self, params: &mut Value, mcpServers: &[Value], conn: &AcpConnection) {
        if conn.grokCatalog.get().is_some() && let Some(servers) = params["mcpServers"].as_array_mut() {
            // stdio 子进程默认继承环境。工具包只使用各自的授权。
            for server in servers.iter_mut().filter(|server| server["command"].is_string()) {
                let token = if self.vendor.id() == AcpVendorId::Claude { "ANTHROPIC_AUTH_TOKEN" } else { "CODA_GROK_BRIDGE_TOKEN" };
                let clear = json!({ "name": token, "value": "" });
                if let Some(env) = server["env"].as_array_mut() {
                    env.push(clear);
                } else {
                    server["env"] = Value::Array(vec![clear]);
                }
            }
        }
        if (self.vendor.id() == AcpVendorId::Grok || self.meta.lock().supportsSystemPromptAppend)
            && let Some(meta) = self.vendor.sessionMeta(mcpServers)
        {
            params["_meta"] = meta;
        }
    }

    /// 载入的会话太多时，在内核里关掉最久没用的空闲会话，结束它的进程。消息历史留在内存供秒切回看，再用时自动重新载入。
    fn evictIdleSessions(&self, directory: &str, keepSessionId: &str) {
        let agy = self.vendor.id() == AcpVendorId::Agy;
        let limit = match self.vendor.id() {
            AcpVendorId::Agy if self.supportsProcessPerSession() => maxWarmSessionsPerWorkspace,
            AcpVendorId::Dsh | AcpVendorId::Grok if !self.bot => maxWarmSessions,
            _ => return,
        };
        let key = workspaceKey(directory);
        let evicted: Vec<_> = {
            let mut guard = self.sessions.lock();
            let loaded = || guard.values().filter(|s| s.loaded && (!agy || workspaceKey(&s.directory) == key));
            let excess = loaded().count().saturating_sub(limit);
            let mut idle: Vec<_> = loaded()
                .filter(|s| excess > 0 && s.sessionId != keepSessionId && s.settled())
                .map(|s| (s.lastTouched, s.sessionId.clone()))
                .collect();
            idle.sort();
            idle.into_iter()
                .take(excess)
                .filter_map(|(_, id)| {
                    // 正在载入或切换设置的先不动。锁拿到内核关完为止，马上再用时会等它。
                    let lock = self.sessionLoadLocks.get(&id).try_lock_owned().ok()?;
                    let state = guard.get_mut(&id)?;
                    state.loaded = false;
                    Some((lock, state.conn.take(), self.takeGrant(state), id))
                })
                .collect()
        };
        for (lock, conn, grant, id) in evicted {
            self.revokeGrant(grant);
            if let Some(conn) = conn.filter(|conn| !conn.isClosed()) {
                tokio::spawn(async move {
                    let _ = conn.request("session/close", json!({ "sessionId": id }), Some(probeCloseTimeout)).await;
                    drop(lock);
                });
            }
        }
    }

    /// 为即将建立或载入的会话签发注入条目；设置关闭或宿主不可用时为空。
    fn injectFor(&self, cwd: &str, scope: SessionScope, tainted: bool) -> (Vec<Value>, Option<String>) {
        let mut options = InjectOptions::new(&self.settings.lock(), self.features.sessions, scope, tainted);
        if self.vendor.id() == AcpVendorId::Agy {
            options.browserDelegation = Some(super::agy::agyBrowserDelegationAppend);
        }
        if options.isEmpty() {
            return (Vec::new(), None);
        }
        let injector = self.injector.lock().clone();
        match injector.and_then(|i| i.issue(cwd, options)) {
            Some(mut server) => {
                if self.vendor.id() == AcpVendorId::Dsh {
                    for args in server.entries.iter_mut().filter_map(|entry| entry["args"].as_array_mut()) {
                        args.extend([json!("--reply-within"), json!(mcpReplyWithin.to_string())]);
                    }
                }
                (server.entries, Some(server.grantId))
            }
            None => (Vec::new(), None),
        }
    }

    fn revokeGrant(&self, grantId: Option<String>) {
        let Some(grantId) = grantId else { return };
        if let Some(injector) = self.injector.lock().clone() {
            injector.revoke(&grantId);
        }
    }

    /// 取下准备吊销的授权。读过不可信内容的标记留在会话上，换了授权继续有效。
    fn takeGrant(&self, state: &mut SessionState) -> Option<String> {
        let grant = state.toolkitGrant.take()?;
        if !state.tainted {
            state.tainted = self.injector.lock().as_ref().is_some_and(|i| i.tainted(&grant));
        }
        Some(grant)
    }

    /// 本会话是否读过不可信内容：收到过联调来信，收下过这类会话的消息，或注入的工具包读过。
    pub(super) fn sessionTainted(&self, sessionId: &str) -> bool {
        let Some((tainted, grant)) = self
            .sessions
            .lock()
            .get(sessionId)
            .map(|s| (s.tainted, s.toolkitGrant.clone()))
        else {
            return false;
        };
        let injector = self.injector.lock().clone();
        tainted || matches!((grant, injector), (Some(grant), Some(injector)) if injector.tainted(&grant))
    }

    pub(super) fn taintSession(&self, sessionId: &str) {
        let grant = self.sessions.lock().get_mut(sessionId).and_then(|state| {
            state.tainted = true;
            state.toolkitGrant.clone()
        });
        self.taintGrant(grant.as_deref());
    }

    fn taintGrant(&self, grantId: Option<&str>) {
        if let (Some(grantId), Some(injector)) = (grantId, self.injector.lock().clone()) {
            injector.taint(grantId);
        }
    }

    pub(super) fn sessionByGrant(&self, grantId: &str) -> Option<String> {
        let sessions = self.sessions.lock();
        sessions.values().find(|state| state.toolkitGrant.as_deref() == Some(grantId)).map(|state| state.sessionId.clone())
    }

    pub(super) fn guardLetter(&self, sessionId: &str, guard: Weak<dyn LetterGuard>) -> Option<String> {
        let grant = self.sessions.lock().get_mut(sessionId).and_then(|state| {
            state.tainted = true;
            state.toolkitGrant.clone()
        })?;
        if let Some(injector) = self.injector.lock().clone() {
            injector.guardLetter(&grant, guard);
        }
        Some(grant)
    }

    pub(super) fn activity(&self, sessionId: &str) -> (bool, bool) {
        let sessions = self.sessions.lock();
        sessions.get(sessionId).map(|s| (s.running(), s.background)).unwrap_or_default()
    }

    pub(super) fn turnStarted(&self, sessionId: &str) -> Option<i64> {
        self.sessions.lock().get(sessionId)?.startedAtMs()
    }

    pub(super) fn vendorId(&self) -> AcpVendorId {
        self.vendor.id()
    }

    pub(super) fn features(&self) -> VendorFeatures {
        let meta = self.meta.lock();
        let report = meta.evidence.report(self.vendor.id(), meta.probe.as_ref().map(|p| p.version.as_str()), true);
        crate::compatibility::restrict(self.features, &report)
    }

    fn missing(&self, conn: &Arc<AcpConnection>, feature: &'static str) {
        if !conn.support.missing(feature) { return; }
        let ids: Vec<_> = self.sessions.lock().iter()
            .filter(|(_, item)| item.conn.as_ref().is_some_and(|bound| Arc::ptr_eq(bound, conn)))
            .map(|(id, _)| id.clone()).collect();
        self.broadcast(AcpStreamEvent::Status { status: self.buildStatus(true) });
        for sessionId in ids {
            self.broadcast(AcpStreamEvent::Compatibility { sessionId, compatibility: conn.support.report() });
        }
    }

    pub(super) fn held(&self, sessionId: &str) -> bool {
        self.sessions.lock().get(sessionId).is_some_and(|state| state.held.is_some())
    }

    pub(super) fn accessLevel(&self, sessionId: &str) -> Option<AccessLevel> {
        let scope = self.sessions.lock().get(sessionId)?.scope;
        if self.launchFull(scope) {
            return Some(AccessLevel::Full);
        }
        let sessions = self.sessions.lock();
        self.vendor.modeLevel(sessions.get(sessionId)?.nextMode())
    }

    /// 子会话能做什么，不是子会话时为空。
    pub(super) fn stepAccess(&self, sessionId: &str) -> Option<StepAccess> {
        let open = self.sessions.lock().get(sessionId).and_then(|state| state.scope.step);
        open.or_else(|| self.steps.get(sessionId))
    }

    pub(super) fn locate(&self, sessionId: &str) -> Option<(String, SessionScope)> {
        self.sessions.lock().get(sessionId).map(|s| (s.directory.clone(), s.scope))
    }

    pub(super) fn title(&self, sessionId: &str) -> Option<String> {
        self.sessions.lock().get(sessionId).map(|s| s.title.clone())
    }

    pub(super) fn remoteLease(&self, sessionId: &str) -> Option<String> {
        let grant = self.sessions.lock().get(sessionId)?.toolkitGrant.clone()?;
        let injector = self.injector.lock().clone()?;
        injector.remoteLease(&grant)
    }

    pub fn openStream(&self) -> AcpEventStream {
        // 新建事件流订阅时同步推送当前已知状态（含 initialize 返回的 promptCapabilities / capabilities），
        // 避免页面在轻量探测 `status(false)` 之后、建连完成之前错失能力刷新。
        let connected = self.conns.lock().hasAlive();
        let known = connected || self.meta.lock().probe.is_some();
        self.streams.openPage(known.then(|| AcpStreamEvent::Status {
            status: self.buildStatus(connected),
        }))
    }

    pub fn openSessionStream(&self, sessionId: &str) -> AcpEventStream {
        self.streams.openSession(sessionId)
    }

    pub fn closeStream(&self, streamId: &str) {
        self.streams.close(streamId);
    }

    fn broadcast(&self, event: AcpStreamEvent) {
        match &event {
            AcpStreamEvent::TurnStart { sessionId, .. } => {
                self.turnErrors.lock().remove(sessionId);
            }
            AcpStreamEvent::TurnError { sessionId, message, .. } => {
                self.turnErrors.lock().insert(sessionId.clone(), message.clone());
            }
            _ => {}
        }
        self.streams.send(&event);
    }

    fn buildStatus(&self, connected: bool) -> AcpStatusResponse {
        let settings = self.settings.lock().clone();
        let meta = self.meta.lock();
        let (errorCode, error) = match &meta.lastError {
            Some((code, msg)) => (code.clone(), Some(msg.clone())),
            None => (None, None),
        };
        let vendorId = self.vendor.id();
        let binaryPath = meta
            .probe
            .as_ref()
            .map(|p| p.binary.to_string_lossy().into_owned());
        let binaryVersion = meta.probe.as_ref().map(|p| p.version.clone());
        let isAgy = vendorId == AcpVendorId::Agy;
        let compatibility = meta.evidence.report(vendorId, binaryVersion.as_deref(), connected);
        let mut features = crate::compatibility::restrict(self.features, &compatibility);
        features.replay |= meta.supportsLoad;
        AcpStatusResponse {
            vendor: self.vendor.key().to_owned(),
            vendorFeatures: features,
            available: meta.probe.is_some() && compatibility.level != "blocked",
            compatibility,
            agyPath: binaryPath.clone().filter(|_| isAgy),
            agyVersion: binaryVersion.clone().filter(|_| isAgy),
            binaryPath,
            binaryVersion,
            versionCheck: meta.probe.as_ref().filter(|_| vendorId == AcpVendorId::Dsh).map(|p| {
                let verified = crate::manifest::dshVersions();
                AcpVersionCheck { current: p.version.clone(), supported: verified.contains(&p.version), verified }
            }),
            agentName: meta.agentName.clone(),
            agentVersion: meta.agentVersion.clone(),
            launchArgs: meta.launchArgs.clone(),
            connected,
            // 没有认证流程的供应商（`dsh`）恒为已认证：轻量探测也不必等握手，前端据此决定是否读历史。
            authState: if self.features.auth {
                meta.authState
            } else {
                AcpAuthState::Authenticated
            },
            authMethods: meta.authMethods.clone(),
            tier: meta.tier.clone(),
            error,
            errorCode,
            sandbox: settings.sandbox,
            remoteToolkit: settings.remoteToolkit,
            workspaceToolkit: settings.workspaceToolkit,
            browserToolkit: settings.browserToolkit,
            memoryToolkit: settings.memoryToolkit,
            sessionToolkit: settings.sessionToolkit,
            fullAccess: settings.fullAccess,
            configuredPath: self.vendor.configuredPath(&settings).to_owned(),
            preset: (vendorId == AcpVendorId::Dsh && !settings.preset.is_empty())
                .then(|| settings.preset.clone()),
            promptCapabilities: if vendorId == AcpVendorId::Dsh {
                // 图片经插件发送，能不能看由当前模型决定，不按启动时的默认模型算。
                AcpPromptCapabilities { image: true, ..meta.promptCapabilities.clone() }
            } else {
                meta.promptCapabilities.clone()
            },
            capabilities: AcpAgentCapabilities {
                grokCodaModels: self.vendor.grokModels().is_some(),
                fork: features.fork && (vendorId == AcpVendorId::Dsh || meta.capabilities.fork || connected),
                ..meta.capabilities.clone()
            },
        }
    }

    /// 探测本机内核并按需建立 ACP 握手与认证态检查。
    /// `probeConnect = false` 仅做轻量二进制探测（不常驻子进程），供前端决定是否显示切换入口。
    pub async fn status(self: &Arc<Self>, probeConnect: bool) -> AcpStatusResponse {
        if probeConnect {
            // Grok 终端重新登录后，空闲工程和管理进程都要重新握手。只摘下本次取得的旧连接。
            if self.vendor.id() == AcpVendorId::Grok
                && self.meta.lock().authState == AcpAuthState::AuthRequired
                && self.requireIdle().is_ok()
            {
                let mut pool = self.conns.lock();
                if pool.controlUsers == 0 && !matches!(pool.control, Some(ConnSlot::Connecting(_)))
                    && pool.workspaces.values().all(|slot| matches!(slot, ConnSlot::Ready(_)))
                {
                    if let Some(conn) = pool.takeReadyControl() {
                        spawnShutdown(conn);
                    }
                    pool.workspaces.retain(|_, slot| {
                        if let ConnSlot::Ready(conn) = slot && conn.grokCatalog.get().is_none() {
                            spawnShutdown(conn.clone());
                            return false;
                        }
                        true
                    });
                }
            }
            match self.ensureAnyConnected(None).await {
                Ok((conn, _ctrlGuard)) => {
                    self.refreshAuthState(&conn).await;
                    let connected = !conn.isClosed() || self.conns.lock().hasAlive();
                    return self.buildStatus(connected);
                }
                Err(err) => {
                    self.meta.lock().lastError =
                        Some((err.code.map(str::to_owned), err.message));
                    return self.buildStatus(false);
                }
            }
        }
        let needProbe = self.vendor.id() != AcpVendorId::Dsh || self.meta.lock().probe.is_none();
        if needProbe {
            let settings = self.settings.lock().clone();
            let vendor = self.vendor.clone();
            let path = vendor.configuredPath(&settings).to_owned();
            let probed = tokio::task::spawn_blocking(move || vendor.probe(&settings)).await;
            // 配置已切换时丢弃旧路径的探测结果。
            let current = self.settings.lock();
            if self.vendor.configuredPath(&current) != path {
                drop(current);
                let connected = self.conns.lock().hasAlive();
                return self.buildStatus(connected);
            }
            match probed {
                Ok(Ok(info)) => {
                    let mut meta = self.meta.lock();
                    meta.probe = Some(info);
                    if meta
                        .lastError
                        .as_ref()
                        .and_then(|(code, _)| code.as_deref())
                        .is_some_and(isProbeFailureCode)
                    {
                        meta.lastError = None;
                    }
                }
                Ok(Err(err)) => {
                    let mut meta = self.meta.lock();
                    meta.probe = None;
                    meta.lastError = Some((err.code.map(str::to_owned), err.message));
                }
                Err(_) => {}
            }
        }
        let connected = self.conns.lock().hasAlive();
        self.buildStatus(connected)
    }

    /// 更新非机密配置：供应商认定需要重启的项（`agy` 为 `agyPath` / `sandbox` / `fullAccess`）变更时重启托管进程；
    /// 各工具包开关只影响之后新建或载入的会话（不断开内核进程）：
    /// 已载入的会话标记为待重新载入，下次打开时按新开关注入并吊销旧授权。`agyPath` / `sandbox` 只对 `agy` 生效，
    /// `path` / `preset` 只对 `dsh` 生效，另一供应商忽略。
    pub async fn updateSettings(
        self: &Arc<Self>,
        patch: AcpSettingsUpdateRequest,
    ) -> Result<AcpStatusResponse, AcpError> {
        if self.vendor.id() == AcpVendorId::Claude && [patch.fullAccess, patch.sandbox].contains(&Some(true)) {
            return Err(self.unsupported("更改执行权限"));
        }
        let (restart, toolkitChanged) = {
            let mut cur = self.settings.lock();
            let before = cur.clone();
            self.vendor.applyVendorSettings(&mut cur, &patch);
            if let Some(remoteToolkit) = patch.remoteToolkit {
                cur.remoteToolkit = remoteToolkit;
            }
            if let Some(workspaceToolkit) = patch.workspaceToolkit {
                cur.workspaceToolkit = workspaceToolkit;
            }
            if let Some(browserToolkit) = patch.browserToolkit {
                cur.browserToolkit = browserToolkit;
            }
            if let Some(memoryToolkit) = patch.memoryToolkit {
                cur.memoryToolkit = memoryToolkit;
            }
            if let Some(sessionToolkit) = patch.sessionToolkit && self.vendor.id() != AcpVendorId::Grok {
                cur.sessionToolkit = sessionToolkit;
            }
            if let Some(fullAccess) = patch.fullAccess && self.vendor.id() != AcpVendorId::Grok {
                cur.fullAccess = fullAccess;
            }
            if *cur != before {
                saveSettings(&self.harnessDir, self.vendor.id().filePrefix(), &cur)?;
                self.meta.lock().launchArgs = self.vendor.previewArgs(&cur);
            }
            let restart = self.vendor.restartsOn(&before, &cur);
            let toolkitChanged = cur.remoteToolkit != before.remoteToolkit
                || cur.workspaceToolkit != before.workspaceToolkit
                || cur.browserToolkit != before.browserToolkit
                || cur.memoryToolkit != before.memoryToolkit
                || cur.sessionToolkit != before.sessionToolkit;
            (restart, toolkitChanged)
        };

        // 工具包开关变了：已载入的会话下次打开时重新 `session/load`，按新开关注入并吊销旧授权，
        // 关掉的工具包在重开会话后即失效（openSession 对已载入会话直接复用内存态）。
        if toolkitChanged && !restart {
            for state in self.sessions.lock().values_mut() {
                state.loaded = false;
            }
        }

        if restart {
            self.disconnectAll().await;
            self.historyProbes.lock().clear();
            *self.usageCache.lock() = None;
            self.meta.lock().probe = None;
            self.meta.lock().lastError = None;
            self.meta.lock().authState = AcpAuthState::Unknown;
        }
        let status = self.status(true).await;
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    /// 登记项持有写租约时先查空闲，登记成功后再退出原进程。
    pub fn requireIdle(&self) -> Result<(), AcpError> {
        let busy = self.sessions.lock().values().any(|state| state.running() || state.background)
            || !self.pendingPermissions.lock().is_empty()
            || !self.pendingElicitations.lock().is_empty();
        if busy {
            return Err(AcpError::conflict("KERNEL_BUSY", "有对话正在运行，请等它结束或先停止"));
        }
        Ok(())
    }

    /// 原位替换前断开空闲连接。
    pub async fn releaseIdle(&self) -> Result<(), AcpError> {
        self.requireIdle()?;
        self.disconnectAll().await;
        Ok(())
    }

    /// 程序被安装、更新或切换后重新探测，并把新状态推给界面。
    pub async fn reprobe(self: &Arc<Self>) -> AcpStatusResponse {
        super::agy::forgetProbe();
        {
            let mut meta = self.meta.lock();
            meta.probe = None;
            meta.lastError = None;
        }
        let status = self.status(false).await;
        self.broadcast(AcpStreamEvent::Status { status: status.clone() });
        status
    }

    async fn disconnectAll(&self) {
        let old = self.conns.lock().takeAll();
        if !old.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for conn in old {
                    conn.shutdown();
                }
            })
            .await;
        }
        self.cancelAllPending();
        self.disconnectSessions(None, &format!("{} 连接已断开", self.vendor.id().processLabel()));
        self.earlyUpdates.lock().clear();
        self.creatingConns.lock().clear();
    }

    /// 只清理目标连接的会话。全量断开时传 None。回合结束必须在下一次开始前发布。
    fn disconnectSessions(&self, conn: Option<&Arc<AcpConnection>>, message: &str) -> bool {
        let order = self.liveOrder.lock();
        let mut events = Vec::new();
        let mut grants = Vec::new();
        let mut statusChanged = false;
        {
            let mut sessions = self.sessions.lock();
            for (id, state) in sessions.iter_mut() {
                if conn.is_some_and(|target| !state.boundTo(target)) {
                    continue;
                }
                if state.conn.is_some() || state.running() {
                    events.extend(state.live.finish(id));
                }
                state.conn = None;
                state.loaded = false;
                state.replaying = false;
                if conn.is_none() {
                    state.focus = None;
                }
                if let Some(grant) = self.takeGrant(state) {
                    grants.push(grant);
                }
                state.clearBackground();
                events.extend(state.dropTasks());
                if std::mem::take(&mut state.background) {
                    statusChanged = true;
                    events.push(backgroundEvent(id.clone(), false));
                }
                if state.running() {
                    statusChanged = true;
                    events.extend(state.closeTurn(exitedTurn(message)).events(id));
                }
            }
        }
        for event in events {
            self.broadcast(event);
        }
        drop(order);
        for grant in grants {
            self.revokeGrant(Some(grant));
        }
        statusChanged
    }

    fn cancelAllPending(&self) {
        let perms: Vec<_> = self
            .pendingPermissions
            .lock()
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in perms {
            self.broadcast(AcpStreamEvent::PermissionResolved {
                sessionId: p.request.sessionId,
                requestId: p.request.requestId,
                optionId: None,
                cancelled: true,
            });
        }
        let elicits: Vec<_> = self
            .pendingElicitations
            .lock()
            .drain()
            .map(|(_, e)| e)
            .collect();
        for e in elicits {
            self.broadcast(AcpStreamEvent::ElicitResolved {
                sessionId: e.request.sessionId,
                requestId: e.request.requestId,
                action: "cancel".to_owned(),
            });
        }
    }

    /// 只有用户在 Harness 亲自开启 agy 的进程级选项时传入。
    fn launchFull(&self, scope: SessionScope) -> bool {
        self.vendor.id() == AcpVendorId::Agy && !scope.isScience() && !self.bot && self.settings.lock().fullAccess
    }

    /// `agy` 的完全访问改不了单个回合：开着时不能处理来信。
    fn requireAsking(&self) -> Result<(), AcpError> {
        if !self.launchFull(SessionScope::default()) {
            return Ok(());
        }
        Err(AcpError::conflict(
            "ACP_FULL_ACCESS",
            format!("{} 开着完全访问，不能处理远端来信。请先在内核设置里关闭", self.vendor.id().displayName()),
        ))
    }

    /// 会话所用进程在连接池里的键：规范化工程目录，完全访问的 `agy` 进程另占一个。
    fn poolKey(&self, directory: &str, scope: SessionScope) -> String {
        let key = workspaceKey(directory);
        if self.launchFull(scope) {
            format!("{key}\0full")
        } else {
            key
        }
    }

    /// 启动一条新的受管 ACP 内核进程并完成 `initialize` 握手。
    /// 工程专属连接必须传入 `cwd = Some(工程目录)`，确保内核仅挂载该工程作为 Active Workspace。
    async fn spawnConnected(
        self: &Arc<Self>,
        cwd: Option<&str>,
        scope: SessionScope,
        grokCoda: bool,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let mut settings = self.settings.lock().clone();
        if self.vendor.id() == AcpVendorId::Agy {
            settings.fullAccess = self.launchFull(scope);
        }
        let probe = {
            let vendor = self.vendor.clone();
            let probeSettings = settings.clone();
            tokio::task::spawn_blocking(move || vendor.probe(&probeSettings))
                .await
                .map_err(|_| self.probeInterrupted())??
        };
        // 不在支持版本表内：不启动，状态里照常带版本校验结果。
        if !probe.supported {
            let message = format!(
                "本机 {} 版本 {} 不在 Coda 已验证的版本表内（已验证：{}），请安装已验证的版本",
                self.vendor.id().asStr(),
                probe.version,
                probe.verified.join("、"),
            );
            self.meta.lock().probe = Some(probe);
            return Err(AcpError::conflict("DSH_VERSION_UNSUPPORTED", message));
        }

        crate::manifest::require(self.vendor.id(), &probe.version)?;
        let label = self.vendor.id().processLabel();
        let mut spec = self.vendor.launch(&probe, &settings, cwd).await?;
        let catalog = if grokCoda {
            let models = self.vendor.grokModels().ok_or_else(|| self.unsupported("Coda 模型"))?;
            let dir = cwd.ok_or_else(|| self.connectionReset())?;
            Some(if self.vendor.id() == AcpVendorId::Claude {
                models.prepareClaude(dir, &mut spec).await?
            } else {
                models.prepare(dir, &mut spec).await?
            })
        } else {
            None
        };
        // 令牌只留给 spawn，不让清理守卫和入站循环长期持有。
        let env = std::mem::take(&mut spec.env);
        let mut guard = SpawnGuard::new(self.clone(), spec.clone());
        spec.env = env;
        // 带模型路由插件的进程先登记状态（插件事件可能在 `initialize` 前就到）；连接建好后补上。
        if !grokCoda && let Some(ticket) = &spec.ticket {
            self.routers.lock().insert(ticket.clone(), RouterEntry::new());
        }
        crate::manifest::require(self.vendor.id(), &probe.version)?;
        let (conn, inboundRx) = AcpConnection::spawn(&spec, cwd.map(Path::new), self.vendor.id(), &probe.version, self.vendor.grokModels()).map_err(|err| {
            AcpError::unavailable(
                "ACP_SPAWN_FAILED",
                format!("启动 {label} 进程失败：{err}"),
            )
        })?;
        guard.setConn(conn.clone());
        if let Some(catalog) = catalog {
            let _ = conn.grokCatalog.set(catalog);
            spec.env.clear();
        }

        if let Some(ticket) = &spec.ticket
            && let Some(entry) = self.routers.lock().get_mut(ticket)
        {
            entry.conn = Some(conn.clone());
        }
        self.spawnInboundLoop(conn.clone(), inboundRx, spec.clone());

        // 只声明表单提问（ACP v1 elicitation 的 form 模式）：`agy` 据此把 ask_question 发成
        // `elicitation/create` 表单，不声明时它把问题写成编号文本并结束回合；不支持提问的供应商不声明。
        // `dsh` 的提问由插件转来，也不声明。
        let clientCapabilities = if self.features.elicit && self.vendor.id() != AcpVendorId::Dsh {
            json!({ "elicitation": { "form": {} } })
        } else {
            json!({})
        };
        // `C-2`：如实申报产品身份，绝不伪装白名单 IDE。
        let initRes = conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientInfo": {
                        "name": clientName(),
                        "version": self.clientVersion,
                    },
                    "clientCapabilities": clientCapabilities,
                }),
                Some(initTimeout),
            )
            .await
            .map_err(|err| self.rpcError("ACP_INIT_FAILED", err))?;

        let grok = self.vendor.id() == AcpVendorId::Grok;
        let required = grok || matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude);
        if !super::protocol::acceptsInitialize(&initRes, required) {
            let mut meta = self.meta.lock();
            meta.evidence.rejected(&probe.version);
            meta.probe = Some(probe);
            return Err(AcpError::badGateway("ACP_INIT_FAILED", "该程序没有协商到 ACP v1"));
        }
        let mut parsed = parseInitializeResult(&initRes);
        let auth = if grok {
            Some(grok::initialize(&conn, &initRes, &mut parsed).await?)
        } else {
            None
        };
        if grok && grokCoda && auth != Some(AcpAuthState::Authenticated) {
            return Err(AcpError::unavailable("GROK_MODELS_UNAVAILABLE", "Grok Build 未接受 Coda 模型配置，请检查 CLI 版本和模型策略"));
        }
        if cwd.is_some() && auth == Some(AcpAuthState::AuthRequired) {
            let mut meta = self.meta.lock();
            meta.authMethods = parsed.authMethods;
            meta.authState = AcpAuthState::AuthRequired;
            return Err(AcpError::authRequired("请先登录 Grok Build"));
        }
        // 进程已就绪，解除守卫并删除临时文件（覆盖层等）。
        if let Some(doneSpec) = guard.disarm() {
            removeCleanupFiles(&doneSpec);
        }

        {
            let mut meta = self.meta.lock();
            if self.vendor.id() == AcpVendorId::Agy && self.features.fork && !parsed.capabilities.fork {
                conn.support.missing("fork");
            }
            meta.evidence.connected(&conn);
            meta.probe = Some(probe);
            meta.agentName = parsed.agentName;
            meta.agentVersion = parsed.agentVersion;
            if !grokCoda {
                if let Some(state) = auth {
                    meta.authState = state;
                }
                meta.authMethods = parsed.authMethods;
            }
            meta.promptCapabilities = parsed.promptCapabilities;
            meta.capabilities = parsed.capabilities;
            meta.supportsResume = parsed.supportsResume;
            if grok || matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude) {
                meta.supportsLoad = parsed.supportsLoad;
                meta.supportsList = parsed.supportsList;
            }
            meta.supportsSystemPromptAppend = parsed.supportsSystemPromptAppend;
            // 状态里展示的是 Harness 的启动参数，Science 单独开的进程不改它。
            if !scope.isScience() {
                meta.launchArgs = spec.displayArgs;
            }
            meta.lastError = None;
        }

        Ok(conn)
    }

    /// 解析 `session/new`、`session/load`、`session/fork` 应答里的配置项；只有提供会话模式的供应商才合成旧版 `modes`。
    fn sessionOptions(&self, res: &Value) -> (Vec<AcpConfigOption>, bool) {
        if self.features.modes {
            parseSessionOptions(res)
        } else {
            (
                res.get("configOptions").map(parseConfigOptions).unwrap_or_default(),
                false,
            )
        }
    }

    /// 当前供应商不支持的操作。
    fn unsupported(&self, what: &str) -> AcpError {
        AcpError::unsupported(format!("{} 不支持{what}", self.vendor.id().displayName()))
    }

    /// 连接占位在启动过程中被重置（如设置变更触发整体重启）。
    fn connectionReset(&self) -> AcpError {
        AcpError::unavailable(
            "ACP_DISCONNECTED",
            format!("{} 连接在启动过程中被重置，请重试", self.vendor.id().processLabel()),
        )
    }

    /// 探测任务被中断（阻塞线程 panic 或被取消）。
    fn probeInterrupted(&self) -> AcpError {
        let (code, name) = match self.vendor.id() {
            AcpVendorId::Agy => ("AGY_PROBE_FAILED", "agy"),
            AcpVendorId::Dsh => ("DSH_PROBE_FAILED", "dsh"),
            AcpVendorId::Codex => ("CODEX_PROBE_FAILED", "codex"),
            AcpVendorId::Claude => ("CLAUDE_PROBE_FAILED", "claude"),
            AcpVendorId::Grok => ("GROK_PROBE_FAILED", "grok"),
            AcpVendorId::Generic => ("ACP_PROBE_FAILED", "ACP"),
        };
        AcpError::unavailable(code, format!("探测 {name} 任务被中断"))
    }

    /// 进程没能起来或已退出：删临时文件，并交还供应商（吊销登记号等）。
    fn releaseSpec(&self, spec: &LaunchSpec) {
        removeCleanupFiles(spec);
        self.vendor.released(spec);
        if let Some(ticket) = &spec.ticket {
            self.routers.lock().remove(ticket);
            self.routerWake.notify_waiters();
        }
    }

    /// 获取或启动指定工程目录的专属 `agy acp` 连接（启动 `cwd` 绑定为该工程目录）。
    /// 使用按工程键的 singleflight 占位，不在持锁期间执行慢速探测/启动/RPC，避免阻塞其他工程。
    async fn ensureWorkspaceConnected(
        self: &Arc<Self>,
        directory: &str,
        scope: SessionScope,
        grokCoda: bool,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let mut key = self.poolKey(directory, scope);
        if grokCoda {
            key.push_str("\0grokCoda");
        }
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                match pool.workspaces.get(&key) {
                    Some(ConnSlot::Ready(existing)) if !existing.isClosed() => {
                        return Ok(existing.clone());
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.workspaces
                            .insert(key.clone(), ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), Some(key.clone()), tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(Some(directory), scope, grokCoda).await?;

        let (committed, retiredCtrl) = {
            let mut pool = self.conns.lock();
            if !pool
                .workspaces
                .get(&key)
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                (false, None)
            } else {
                pool.workspaces
                    .insert(key.clone(), ConnSlot::Ready(conn.clone()));
                // 已有工程连接且无在途管理请求借用 `control` 时顺手退休它，避免多挂一个闲置进程。
                let retired = if !grokCoda && pool.controlUsers == 0 {
                    pool.takeReadyControl()
                } else {
                    None
                };
                (true, retired)
            }
        };
        guard.finish();

        if !committed {
            spawnShutdown(conn);
            return Err(self.connectionReset());
        }

        // 仅清理本工程下可能残留的失效会话标记与授权，绝不动其他工程的活跃会话。
        let staleGrants: Vec<String> = {
            let workspace = workspaceKey(directory);
            let mut sessions = self.sessions.lock();
            let mut grants = Vec::new();
            for state in sessions.values_mut() {
                if workspaceKey(&state.directory) == workspace
                    && state.conn.as_ref().is_none_or(|c| c.isClosed())
                {
                    state.loaded = false;
                    state.conn = None;
                    if let Some(g) = self.takeGrant(state) {
                        grants.push(g);
                    }
                }
            }
            grants
        };
        for grant in staleGrants {
            self.revokeGrant(Some(grant));
        }

        if let Some(ctrl) = retiredCtrl {
            spawnShutdown(ctrl);
        }

        // 广播建连与 initialize 握手后的最新能力（promptCapabilities / capabilities / connected），
        // 让前端 `+` 菜单与状态条实时显示完整能力。
        self.broadcast(AcpStreamEvent::Status {
            status: self.buildStatus(true),
        });

        Ok(conn)
    }

    /// 获取用于无会话全局操作（`status` / `authenticate` / `listSessions`）的连接：
    /// 优先复用对应工程或任意已有活跃工程连接，仅在没有任何活跃工程连接时使用 `control` 连接。
    async fn ensureAnyConnected(
        self: &Arc<Self>,
        preferredDir: Option<&str>,
    ) -> Result<(Arc<AcpConnection>, Option<ControlGuard>), AcpError> {
        let preferredKey = preferredDir.map(|dir| self.poolKey(dir, SessionScope::default()));
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                if let Some(existing) = preferredKey
                    .as_ref()
                    .and_then(|key| pool.workspaces.get(key))
                    .and_then(ConnSlot::aliveConn)
                {
                    return Ok((existing.clone(), None));
                }
                if let Some(existing) = pool.anyAliveWorkspace() {
                    return Ok((existing, None));
                }
                match &pool.control {
                    Some(ConnSlot::Ready(ctrl)) if !ctrl.isClosed() => {
                        let ctrl = ctrl.clone();
                        pool.controlUsers += 1;
                        return Ok((ctrl, Some(ControlGuard::new(self.clone()))));
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.control = Some(ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), None, tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(None, SessionScope::default(), false).await?;

        let result = {
            let mut pool = self.conns.lock();
            if !pool
                .control
                .as_ref()
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                None
            } else if let Some(existing) = pool.anyAliveWorkspace() {
                // 启动控制连接期间已有工程连接就绪：直接复用工程连接，避免多留闲置控制进程。
                pool.control = None;
                Some((existing, None, true))
            } else {
                pool.control = Some(ConnSlot::Ready(conn.clone()));
                pool.controlUsers += 1;
                Some((conn.clone(), Some(ControlGuard::new(self.clone())), false))
            }
        };
        guard.finish();

        match result {
            Some((chosen, ctrlGuard, dropSpawned)) => {
                if dropSpawned {
                    spawnShutdown(conn);
                }
                self.broadcast(AcpStreamEvent::Status {
                    status: self.buildStatus(true),
                });
                Ok((chosen, ctrlGuard))
            }
            None => {
                spawnShutdown(conn);
                Err(self.connectionReset())
            }
        }
    }

    /// 获取用于只读历史探测（`session/load` + `session/close`，`mcpServers: []`）的连接：
    /// 优先复用该工程自身已有的专属连接；否则使用独立 `control` 连接（并在探测结束时由 `ControlGuard` 自动退休），
    /// 绝不借用其他工程的专属连接，避免污染其他工程的 Active Workspaces。
    async fn ensureProbeConn(
        self: &Arc<Self>,
        directory: &str,
    ) -> Result<(Arc<AcpConnection>, Option<ControlGuard>), AcpError> {
        let key = self.poolKey(directory, SessionScope::default());
        let skipWorkspaceForProbe = self.supportsProcessPerSession();
        let guard = loop {
            let waiter = {
                let mut pool = self.conns.lock();
                if !skipWorkspaceForProbe
                    && let Some(existing) = pool.workspaces.get(&key).and_then(ConnSlot::aliveConn)
                {
                    return Ok((existing.clone(), None));
                }
                match &pool.control {
                    Some(ConnSlot::Ready(ctrl)) if !ctrl.isClosed() => {
                        let ctrl = ctrl.clone();
                        pool.controlUsers += 1;
                        return Ok((ctrl, Some(ControlGuard::new(self.clone()))));
                    }
                    Some(ConnSlot::Connecting(rx)) => Some(rx.clone()),
                    _ => {
                        let (tx, rx) = watch::channel(false);
                        pool.control = Some(ConnSlot::Connecting(rx.clone()));
                        break ConnectingGuard::new(self.clone(), None, tx, rx);
                    }
                }
            };
            if let Some(mut rx) = waiter {
                let _ = rx.wait_for(|done| *done).await;
            }
        };

        let conn = self.spawnConnected(None, SessionScope::default(), false).await?;

        let result = {
            let mut pool = self.conns.lock();
            if !pool
                .control
                .as_ref()
                .is_some_and(|slot| slot.isSameConnecting(&guard.rx))
            {
                None
            } else if !skipWorkspaceForProbe
                && let Some(existing) = pool
                    .workspaces
                    .get(&key)
                    .and_then(ConnSlot::aliveConn)
                    .cloned()
            {
                pool.control = None;
                Some((existing, None, true))
            } else {
                pool.control = Some(ConnSlot::Ready(conn.clone()));
                pool.controlUsers += 1;
                Some((conn.clone(), Some(ControlGuard::new(self.clone())), false))
            }
        };
        guard.finish();

        match result {
            Some((chosen, ctrlGuard, dropSpawned)) => {
                if dropSpawned {
                    spawnShutdown(conn);
                }
                self.broadcast(AcpStreamEvent::Status {
                    status: self.buildStatus(true),
                });
                Ok((chosen, ctrlGuard))
            }
            None => {
                spawnShutdown(conn);
                Err(self.connectionReset())
            }
        }
    }

    async fn waitProbeFinished(&self, sessionId: &str) {
        loop {
            let waiter = self
                .probingSessions
                .lock()
                .get(sessionId)
                .map(|entry| entry.rx.clone());
            let Some(mut rx) = waiter else {
                return;
            };
            let _ = rx.wait_for(|done| *done).await;
        }
    }

    fn cachedHistory(&self, sessionId: &str, updatedAt: &str) -> Option<bool> {
        self.historyProbes
            .lock()
            .get(sessionId)
            .filter(|(ts, _)| ts == updatedAt)
            .map(|(_, readable)| *readable)
    }

    fn recordHistoryProbe(&self, sessionId: &str, updatedAt: &str, readable: bool) {
        let mut cache = self.historyProbes.lock();
        if cache.len() >= maxHistoryProbes && !cache.contains_key(sessionId) {
            cache.clear();
        }
        cache.insert(sessionId.to_owned(), (updatedAt.to_owned(), readable));
    }

    /// 检查一个 ACP 会话是否能通过 `session/load` 读出实际历史消息；仅对不在内存且缓存未命中的会话做一次轻量只读探测。
    /// 调用方可在批量列表期间复用同一条 `probeConn` 槽位，避免在已有其他工程连接时为每条会话反复启停 `control` 进程。
    async fn probeSessionHistory(
        self: &Arc<Self>,
        dirStr: &str,
        sessionId: &str,
        updatedAt: &str,
        probeConn: &mut Option<(Arc<AcpConnection>, Option<ControlGuard>)>,
    ) -> bool {
        loop {
            if let Some(readable) = self.sessions.lock().get(sessionId)
                .and_then(SessionState::historyReadable)
            {
                return readable;
            }
            if let Some(readable) = self.cachedHistory(sessionId, updatedAt) {
                return readable;
            }
            // 快速本地判定（`agy` 非凭据公开 `transcript.jsonl`）：已有可读轮次时直接命中，
            // 避免左栏列会话时反复发 `session/load` + `session/close`（尤其在 `--process-per-session` 下避免起停 worker）。
            if self.vendor.id() == AcpVendorId::Agy
                && agyLog::hasReadableTranscript(sessionId).await
            {
                self.recordHistoryProbe(sessionId, updatedAt, true);
                return true;
            }
            let probeGuard = {
                let mut probing = self.probingSessions.lock();
                if let Some(existing) = probing.get(sessionId) {
                    Err(existing.rx.clone())
                } else {
                    let (tx, rx) = watch::channel(false);
                    probing.insert(
                        sessionId.to_owned(),
                        ProbeEntry {
                            sawHistory: false,
                            rx,
                        },
                    );
                    Ok(ProbeGuard {
                        hub: self.clone(),
                        sessionId: sessionId.to_owned(),
                        tx,
                    })
                }
            };
            let probeGuard = match probeGuard {
                Ok(guard) => guard,
                Err(mut rx) => {
                    let _ = rx.wait_for(|done| *done).await;
                    continue;
                }
            };
            // 取得探测资格后再次确认 openSession 是否已载入会话。
            if let Some(readable) = self.sessions.lock().get(sessionId)
                .and_then(SessionState::historyReadable)
            {
                drop(probeGuard);
                return readable;
            }
            let conn = match probeConn.as_ref().filter(|(c, _)| !c.isClosed()) {
                Some((existing, _)) => existing.clone(),
                None => {
                    let Ok(fresh) = self.ensureProbeConn(dirStr).await else {
                        drop(probeGuard);
                        return false;
                    };
                    let cloned = fresh.0.clone();
                    *probeConn = Some(fresh);
                    cloned
                }
            };
            let res = conn
                .request(
                    "session/load",
                    json!({
                        "sessionId": sessionId,
                        "cwd": dirStr,
                        "mcpServers": [],
                    }),
                    Some(probeLoadTimeout),
                )
                .await;
            let readable = match res {
                Ok(_) => {
                    let saw = self
                        .probingSessions
                        .lock()
                        .get(sessionId)
                        .is_some_and(|entry| entry.sawHistory);
                    let _ = conn
                        .request(
                            "session/close",
                            json!({ "sessionId": sessionId }),
                            Some(probeCloseTimeout),
                        )
                        .await;
                    self.recordHistoryProbe(sessionId, updatedAt, saw);
                    saw
                }
                // 回放超过时限（长会话、慢盘）：探测守卫还在，先关掉这次只读加载，迟到的回放通知仍只被探测吞掉，不会建出幽灵会话。
                // 读到过内容就记为可读；什么都没读到也先列出、不缓存，下次列表再探测（隐藏有历史的会话比多列一条空会话更糟）。
                Err(err) if err.code == -32098 && !conn.isClosed() => {
                    let saw = self
                        .probingSessions
                        .lock()
                        .get(sessionId)
                        .is_some_and(|entry| entry.sawHistory);
                    let _ = conn
                        .request(
                            "session/close",
                            json!({ "sessionId": sessionId }),
                            Some(probeCloseTimeout),
                        )
                        .await;
                    if saw {
                        self.recordHistoryProbe(sessionId, updatedAt, true);
                    }
                    true
                }
                Err(err) => {
                    if !conn.isClosed() && !self.authError(&err) {
                        self.recordHistoryProbe(sessionId, updatedAt, false);
                    }
                    false
                }
            };
            drop(probeGuard);
            return readable;
        }
    }

    /// 按会话查找其已绑定且仍存活的连接（不触发新建进程，用于 `cancel` / `close`）。
    fn findLiveSessionConn(
        &self,
        boundConn: Option<Arc<AcpConnection>>,
        directory: Option<&str>,
        scope: SessionScope,
    ) -> Option<Arc<AcpConnection>> {
        if let Some(conn) = boundConn
            && !conn.isClosed()
        {
            return Some(conn);
        }
        let key = self.poolKey(directory?, scope);
        let pool = self.conns.lock();
        pool.workspaces
            .get(&key)
            .and_then(ConnSlot::aliveConn)
            .cloned()
    }

    async fn refreshAuthState(&self, conn: &Arc<AcpConnection>) {
        if self.vendor.id() == AcpVendorId::Claude {
            if let Ok(status) = conn.request("claude/auth", json!({}), Some(rpcTimeout)).await {
                let mut meta = self.meta.lock();
                meta.tier = status["tier"].as_str().map(|name| super::api::AcpTierInfo { name: name.to_owned(), id: String::new() });
                meta.authState = match status["loggedIn"].as_bool() {
                    Some(true) => AcpAuthState::Authenticated,
                    Some(false) => AcpAuthState::AuthRequired,
                    None => AcpAuthState::Unknown,
                };
            }
            return;
        }
        if self.vendor.id() == AcpVendorId::Grok {
            // 握手时已完成当前进程的认证。
            return;
        }
        // 标准 ACP 允许省略 session/list。授权是否必要以 session/new 的应答为准。
        if self.vendor.id() == AcpVendorId::Generic {
            let mut meta = self.meta.lock();
            if meta.authState == AcpAuthState::Unknown {
                meta.authState = AcpAuthState::Authenticated;
            }
            return;
        }
        // 没有认证流程的供应商（`dsh`）直接视为已认证。
        if !self.features.auth {
            let mut meta = self.meta.lock();
            meta.authState = AcpAuthState::Authenticated;
            meta.lastError = None;
            return;
        }
        match conn
            .request("session/list", json!({}), Some(rpcTimeout))
            .await
        {
            Ok(_) => {
                let mut meta = self.meta.lock();
                meta.authState = AcpAuthState::Authenticated;
                meta.lastError = None;
            }
            Err(err) if self.authError(&err) => {
                let mut meta = self.meta.lock();
                meta.authState = AcpAuthState::AuthRequired;
                meta.lastError = Some((
                    Some("ACP_AUTH_REQUIRED".to_owned()),
                    "请先登录官方 Antigravity 账号".to_owned(),
                ));
            }
            Err(err) => {
                self.meta.lock().lastError = Some((Some("ACP_RPC_ERROR".to_owned()), err.message));
            }
        }
    }

    /// 触发官方 ACP `authenticate` 流程（凭据零接触，由 `agy` 本身完成浏览器或终端验证，`C-3`）。
    pub async fn authenticate(
        self: &Arc<Self>,
        request: AcpAuthRequest,
    ) -> Result<AcpAuthResponse, AcpError> {
        if !self.features.auth {
            return Err(self.unsupported("认证"));
        }
        let methodId = request.methodId.trim();
        if methodId.is_empty() || methodId.len() > 64 {
            return Err(AcpError::bad("ACP_AUTH_METHOD_INVALID", "无效的认证方式"));
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(None).await?;
        let allowedMethods = self.meta.lock().authMethods.clone();
        let grok = self.vendor.id() == AcpVendorId::Grok;
        if (grok || matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude) || !allowedMethods.is_empty())
            && !allowedMethods.iter().any(|m| m.id == methodId)
        {
            return Err(AcpError::bad(
                "ACP_AUTH_METHOD_UNSUPPORTED",
                format!("当前内核不支持认证方式：{methodId}"),
            ));
        }

        conn.request(
            "authenticate",
            if grok {
                json!({ "methodId": methodId, "_meta": { "headless": true, "use_oauth": true } })
            } else {
                json!({ "methodId": methodId })
            },
            Some(authTimeout),
        )
        .await
        .map_err(|err| self.rpcError("ACP_AUTH_FAILED", err))?;

        if grok || matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude) {
            self.meta.lock().authState = AcpAuthState::Authenticated;
        }
        self.refreshAuthState(&conn).await;
        *self.usageCache.lock() = None;
        let connected = !conn.isClosed() || self.conns.lock().hasAlive();
        let status = self.buildStatus(connected);
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(AcpAuthResponse {
            ok: status.authState == AcpAuthState::Authenticated,
            status,
            authUrl: None,
            userCode: None,
            verificationUrl: None,
        })
    }

    /// 触发官方 ACP `auth/logout` 流程（凭据零接触，由 `agy` 本身完成登出，`C-3`）。
    pub async fn logout(self: &Arc<Self>) -> Result<AcpStatusResponse, AcpError> {
        if !self.features.auth {
            return Err(self.unsupported("退出登录"));
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(None).await?;
        conn.request("auth/logout", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| self.rpcError("ACP_LOGOUT_FAILED", err))?;

        *self.usageCache.lock() = None;
        self.meta.lock().authState = AcpAuthState::AuthRequired;
        self.meta.lock().tier = None;
        let connected = !conn.isClosed() || self.conns.lock().hasAlive();
        let status = self.buildStatus(connected);
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    /// 读取本机官方 `agy` 账号的配额余量（调用公开 `agy usage --json`，不接触凭据；30 秒内默认复用内存缓存）。
    pub async fn usage(&self, force: bool) -> Result<AccountQuota, AcpError> {
        if !self.features().usage { return Err(self.unsupported("额度查询")); }
        if !self.features.usage {
            return Err(self.unsupported("账号额度"));
        }
        if !force
            && let Some(mut snap) = self.usageCache.lock().clone()
            && !snap.groups.is_empty()
            && crate::quota::nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }
        let _guard = self.usageLock.lock().await;
        if !force
            && let Some(mut snap) = self.usageCache.lock().clone()
            && !snap.groups.is_empty()
            && crate::quota::nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }
        let settings = self.settings.lock().clone();
        let knownBinary = self.meta.lock().probe.as_ref().map(|p| p.binary.clone());
        let tier = self.meta.lock().tier.as_ref().map(|t| t.name.clone());
        let vendor = self.vendor.clone();
        let result = tokio::task::spawn_blocking(move || vendor.fetchUsage(&settings, knownBinary, tier))
            .await
            .map_err(|_| AcpError::unavailable("ACP_USAGE_FAILED", "读取 Antigravity 额度任务被中断"))?;
        match result {
            Ok(quota) => {
                if !quota.groups.is_empty() {
                    *self.usageCache.lock() = Some(quota.clone());
                }
                Ok(quota)
            }
            Err(err) => {
                if err.code == Some("ACP_AUTH_REQUIRED") {
                    *self.usageCache.lock() = None;
                }
                Err(err)
            }
        }
    }

    fn requireGrokLogin(&self) -> Result<(), AcpError> {
        if self.meta.lock().authState == AcpAuthState::Authenticated {
            Ok(())
        } else {
            Err(AcpError::authRequired("请先登录 Grok Build"))
        }
    }

    pub fn setProjectHistory(&self, history: Arc<crate::history::ProjectHistory>) {
        if let Some(models) = self.vendor.grokModels() {
            let _ = models.projectHistory.set((self.vendor.key().to_owned(), history.clone()));
        }
        let _ = self.projectHistory.set(history);
    }

    pub(super) fn movedDirectory(&self, id: &str, directory: &str) -> Option<String> {
        self.projectHistory.get()?.moved(self.vendor.key(), id, directory)
    }

    fn historyLocations(&self, directory: &str) -> Vec<String> {
        self.projectHistory.get().map_or_else(|| vec![directory.to_owned()], |h| h.previous(directory))
    }

    pub fn projectBusy(&self, directory: &str) -> bool {
        self.sessions.lock().values().any(|s| s.directory == directory && !s.scope.isScience()
            && (s.running() || s.background || s.replaying))
    }

    pub async fn listSessions(
        self: &Arc<Self>,
        request: AcpListSessionsRequest,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        if self.vendor.id() == AcpVendorId::Claude {
            let (conn, _guard) = self.ensureAnyConnected(Some(&dirStr)).await?;
            return self.pagedHistory(&dirStr, request.limit, Some(&conn)).await;
        }
        if self.vendor.id() == AcpVendorId::Generic {
            let conn = self.findLiveSessionConn(None, Some(&dirStr), SessionScope::default());
            return self.pagedHistory(&dirStr, request.limit, conn.as_ref()).await;
        }
        if self.vendor.id() == AcpVendorId::Grok {
            let (conn, _ctrlGuard) = self.ensureAnyConnected(Some(&dirStr)).await?;
            // 未登录时仅列本机登记的 Coda 会话。
            if self.requireGrokLogin().is_err() {
                return self.pagedHistory(&dirStr, request.limit, None).await;
            }
            return self.pagedHistory(&dirStr, request.limit, Some(&conn)).await;
        }
        if self.features.historyLog {
            return self.listSessionsFromLog(request.limit, dirStr).await;
        }
        let (conn, _ctrlGuard) = self.ensureAnyConnected(Some(&dirStr)).await?;
        let res = conn
            .request("session/list", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录当前内核")
                } else {
                    self.rpcError("ACP_LIST_FAILED", err)
                }
            })?;

        self.meta.lock().authState = AcpAuthState::Authenticated;
        let mut candidates = self.historyCandidates(self.historyRows(&res, None).await, &dirStr);
        if self.vendor.id() == AcpVendorId::Agy {
            let hidden = self.unlisted();
            let seen: HashSet<_> = candidates.iter().map(|s| s.sessionId.clone()).collect();
            let extra: Vec<_> = self.sessionDirs.lock().iter()
                .filter(|(id, dir)| self.movedDirectory(id, dir).as_deref().unwrap_or(dir) == dirStr
                    && !hidden.contains(*id) && !seen.contains(*id))
                .map(|(id, _)| id.clone()).collect();
            for id in extra {
                if agyLog::hasReadableTranscript(&id).await {
                    self.recordHistoryProbe(&id, "", true);
                    candidates.push(AcpSessionSummary {
                        sessionId: id, cwd: dirStr.clone(), title: String::new(), updatedAt: String::new(),
                        running: false, background: false,
                    });
                }
            }
        }
        Ok(self.selectHistory(&dirStr, candidates, request.limit).await)
    }

    // 未登记的会话可能在迁移后才被 CLI 再次写入，优先取创建时间，不能单凭最近写入时间排除。
    async fn historyRows(&self, response: &Value, source: Option<&str>) -> Vec<AcpSessionSummary> {
        let mut sessions = parseSessionList(response);
        let Some(history) = self.projectHistory.get() else { return sessions };
        let vendor = self.vendor.key();
        let rows = response["sessions"].as_array().into_iter().flatten().filter(|row| row["sessionId"].is_string());
        for (item, row) in sessions.iter_mut().zip(rows) {
            let id = &item.sessionId;
            if item.cwd.is_empty() && self.features.historyLog { item.cwd = source.unwrap_or_default().to_owned(); }
            let dir = &item.cwd;
            if dir.is_empty() || !super::generic::validSessionId(id) || self.sessionDirs.lock().contains_key(id) { continue; }
            let updated = super::timestamp::parseTimestampValue(&row["updatedAt"]);
            let mut created = super::timestamp::parseTimestampValue(&row["createdAt"]);
            if created.is_none() && history.needsCreatedAt(vendor, id, dir, updated)
                && matches!(self.vendor.id(), AcpVendorId::Agy | AcpVendorId::Dsh)
            {
                let key = id.clone();
                let kind = self.vendor.id();
                created = tokio::task::spawn_blocking(move || match kind {
                    AcpVendorId::Agy => agyLog::firstMessageTime(&key),
                    AcpVendorId::Dsh => dshLog::firstEventTime(&key),
                    _ => None,
                }).await.ok().flatten();
            }
            let owner = history.native(vendor, id, dir, created.or(updated));
            history.observe(vendor, id, &owner);
        }
        sessions
    }

    async fn historyPage(
        &self,
        conn: &AcpConnection,
        directory: &str,
        cursor: &mut Option<String>,
    ) -> Result<Vec<AcpSessionSummary>, AcpError> {
        let mut params = json!({ "cwd": directory });
        if let Some(next) = cursor.take() {
            params["cursor"] = Value::String(next);
        }
        let response = conn.request("session/list", params, Some(rpcTimeout)).await
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                }
                self.rpcError("ACP_LIST_FAILED", err)
            })?;
        *cursor = response.get("nextCursor").and_then(Value::as_str)
            .filter(|next| !next.is_empty()).map(str::to_owned);
        Ok(self.historyRows(&response, Some(directory)).await)
    }

    async fn requireGrokSession(self: &Arc<Self>, directory: &str, id: &str) -> Result<(), AcpError> {
        let (conn, _borrow) = self.ensureAnyConnected(Some(directory)).await?;
        self.requireGrokLogin()?;
        let source = self.projectHistory.get().and_then(|h| h.sources(self.vendor.key(), directory).remove(id))
            .and_then(|dirs| dirs.into_iter().next());
        let directory = source.as_deref().unwrap_or(directory);
        let mut cursor = None;
        for _ in 0..maxListPages {
            let page = self.historyPage(&conn, directory, &mut cursor).await?;
            // 主人主动重开时，左栏的隐藏记录不影响归属。只认 CLI 返回的同一工程和会话。
            if page.iter().any(|row| row.sessionId == id && !row.cwd.is_empty() && pathsEqual(&row.cwd, directory))
                && self.steps.get(id).is_none()
            {
                return Ok(());
            }
            if cursor.is_none() {
                break;
            }
        }
        Err(AcpError::bad("ACP_SESSION_INVALID", "未在当前工程找到这个 Grok Build 会话"))
    }

    /// 分页取工程历史。通用程序只借已有的工程连接，Grok 也可借管理连接。
    async fn pagedHistory(
        self: &Arc<Self>,
        directory: &str,
        limit: Option<usize>,
        conn: Option<&Arc<AcpConnection>>,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let (list, load) = {
            let meta = self.meta.lock();
            (meta.supportsList, meta.supportsLoad)
        };
        let cap = limit.unwrap_or(100).clamp(1, 200);
        let hidden = self.unlisted();
        let mut sessions = match self.vendor.grokModels() {
            Some(models) => match models.list(directory) {
                Ok(rows) => rows,
                Err(_) if conn.is_some() => {
                    tracing::warn!("Grok Build 的 Coda 会话索引暂不可读，仅列原生会话");
                    Vec::new()
                }
                Err(err) => return Err(err),
            },
            None => Vec::new(),
        };
        sessions.retain(|item| !hidden.contains(&item.sessionId));
        let mut seen: HashSet<_> = sessions.iter().map(|item| item.sessionId.clone()).collect();
        let mut more = false;
        if list && load && let Some(conn) = conn {
            for source in self.historyLocations(directory) {
              let mut cursor = None;
              for _ in 0..maxListPages {
                let page = match self.historyPage(conn, &source, &mut cursor).await {
                    Ok(page) => page,
                    Err(_) if source != directory => break,
                    Err(error) => return Err(error),
                };
                for mut item in self.historyCandidates(page, directory) {
                    if !super::generic::validSessionId(&item.sessionId) || !seen.insert(item.sessionId.clone()) {
                        continue;
                    }
                    if self.listedHistory(&mut item, false) != Some(false) {
                        sessions.push(item);
                    }
                }
                if cursor.is_none() || sessions.len() >= cap {
                    break;
                }
              }
              more |= cursor.is_some();
            }
        }
        let mut dirs = self.sessionDirs.lock().clone();
        if let Some(history) = self.projectHistory.get() {
            for id in history.sources(self.vendor.key(), directory).into_keys() {
                dirs.entry(id).or_insert_with(|| directory.to_owned());
            }
        }
        let states = self.sessions.lock();
        for item in &mut sessions {
            if let Some(live) = states.get(&item.sessionId) && live.grokCatalog.is_some() {
                item.running = live.running();
                item.background = live.background;
                if !live.title.is_empty() { item.title.clone_from(&live.title); }
            }
        }
        for (id, dir) in dirs {
            let dir = self.movedDirectory(&id, &dir).unwrap_or(dir);
            if (self.vendor.id() == AcpVendorId::Grok && conn.is_none())
                || dir != directory || hidden.contains(&id) || !seen.insert(id.clone()) {
                continue;
            }
            if let Some(live) = states.get(&id) {
                if load || (live.loaded && live.conn.as_ref().is_some_and(|c| !c.isClosed())) {
                    sessions.push(AcpSessionSummary { cwd: dir, ..live.summary() });
                }
            } else if load {
                sessions.push(AcpSessionSummary {
                    sessionId: id, cwd: dir, title: String::new(), updatedAt: String::new(),
                    running: false, background: false,
                });
            }
        }
        drop(states);
        sessions.sort_by(|a, b| (b.running || b.background).cmp(&(a.running || a.background))
            .then_with(|| b.updatedAt.cmp(&a.updatedAt)));
        let hasMore = more || sessions.len() > cap;
        sessions.truncate(cap);
        Ok(AcpListSessionsResponse { sessions, hasMore })
    }

    fn historyCandidates(&self, mut candidates: Vec<AcpSessionSummary>, directory: &str) -> Vec<AcpSessionSummary> {
        let hidden = self.unlisted();
        candidates.retain(|item| !hidden.contains(&item.sessionId));
        let mut belongs = directoryMatcher(directory);
        candidates.retain_mut(|item| {
            // 已登记的工程优先于 CLI 上报的 cwd。文件系统查询放在锁外。
            let saved = self.sessionDirs.lock().get(&item.sessionId).cloned();
            let cwd = saved.as_deref().unwrap_or(&item.cwd);
            let moved = self.projectHistory.get().map(|history| history.native(
                self.vendor.key(), &item.sessionId, cwd, super::timestamp::parseRfc3339Ms(&item.updatedAt),
            ));
            let owner = moved.as_deref().unwrap_or(cwd);
            if owner.is_empty() || !belongs(owner) { return false; }
            if let Some(history) = self.projectHistory.get() {
                history.observe(self.vendor.key(), &item.sessionId, directory);
            }
            item.cwd = directory.to_owned();
            true
        });
        candidates.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
        candidates
    }

    async fn selectHistory(
        self: &Arc<Self>,
        directory: &str,
        candidates: Vec<AcpSessionSummary>,
        limit: Option<usize>,
    ) -> AcpListSessionsResponse {
        const maxExtraProbes: usize = 8;
        let cap = limit.map(|n| n.clamp(1, 200));
        let mut probeConn = None;
        let mut sessions = Vec::new();
        let mut hasMore = false;
        let mut extraProbes = 0;

        for mut item in candidates {
            let full = cap.is_some_and(|n| sessions.len() >= n);
            let known = self.listedHistory(&mut item, full);
            let readable = if let Some(known) = known {
                known
            } else {
                if full {
                    if extraProbes == maxExtraProbes {
                        // 更早的候选留到展开时再探测，不把尚未读取判作空对话。
                        hasMore = true;
                        break;
                    }
                    extraProbes += 1;
                }
                self.probeSessionHistory(directory, &item.sessionId, &item.updatedAt, &mut probeConn)
                    .await
            };
            if !readable {
                continue;
            }
            if full {
                hasMore = true;
                break;
            }
            sessions.push(item);
        }
        AcpListSessionsResponse { sessions, hasMore }
    }

    /// 先取实际运行态。页已满且没有内存条目时，命中的旧摘要不占额外探测名额。
    fn listedHistory(&self, item: &mut AcpSessionSummary, full: bool) -> Option<bool> {
        if let Some(state) = self.sessions.lock().get(&item.sessionId) {
            item.running = state.running();
            item.background = state.background;
            return state.historyReadable();
        }
        if full {
            return self.cachedHistory(&item.sessionId, &item.updatedAt);
        }
        None
    }

    /// 读日志的供应商（`dsh`）列会话：它没有 `session/load` 回放，也分不出空会话，列表信息全部读会话日志。
    /// 经管理连接 `session/list`（按目录过滤、翻页）取候选，再按日志挑出有对话内容的；`dsh` 的 `session/list`
    /// 不含进程里的活动会话，这里把本中枢会话表里该目录的活动会话合并进来。
    async fn listSessionsFromLog(
        self: &Arc<Self>,
        limit: Option<usize>,
        dirStr: String,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let (conn, ctrlGuard) = self.ensureAnyConnected(Some(&dirStr)).await?;
        let mut listed: Vec<String> = Vec::new();
        let mut morePages = false;
        for source in self.historyLocations(&dirStr) {
            let mut cursor = None;
            for _ in 0..maxListPages {
                let page = match self.historyPage(&conn, &source, &mut cursor).await {
                    Ok(page) => page,
                    Err(_) if source != dirStr => break,
                    Err(error) => return Err(error),
                };
                for item in page {
                    let id = item.sessionId;
                    let saved = self.sessionDirs.lock().get(&id).cloned();
                    let dir = saved.as_deref().unwrap_or(if item.cwd.is_empty() { &source } else { &item.cwd });
                    if self.movedDirectory(&id, dir).as_deref().unwrap_or(dir) == dirStr { listed.push(id); }
                }
                if cursor.is_none() { break; }
            }
            morePages |= cursor.is_some();
        }
        drop(ctrlGuard);

        let hidden = self.unlisted();
        // dsh 的原生列表按创建时的 cwd 过滤。只补本机登记过的会话，日志仍由 dshLog 按 ID 只读定位。
        for (id, dir) in self.sessionDirs.lock().iter() {
            if self.movedDirectory(id, dir).as_deref().unwrap_or(dir) == dirStr {
                listed.push(id.clone());
            }
        }
        listed.retain(|id| !hidden.contains(id));
        if let Some(history) = self.projectHistory.get() {
            listed.extend(history.sources(self.vendor.key(), &dirStr).into_keys().filter(|id| !hidden.contains(id)));
            for id in &listed { history.observe(self.vendor.key(), id, &dirStr); }
        }
        // 仅锁内快照会话摘要，不复制消息，不在持锁时读取日志或规范化路径。
        let mut active: Vec<_> = self
            .sessions
            .lock()
            .values()
            .filter(|s| !hidden.contains(&s.sessionId) && s.historyReadable() == Some(true))
            .map(SessionState::summary)
            .collect();
        {
            let mut belongs = directoryMatcher(&dirStr);
            active.retain_mut(|item| {
                if let Some(dir) = self.movedDirectory(&item.sessionId, &item.cwd) { item.cwd = dir; }
                if !belongs(&item.cwd) {
                    return false;
                }
                if item.cwd != dirStr {
                    item.cwd.clone_from(&dirStr);
                }
                true
            });
        }
        dshLog::listSessions(dirStr, listed, active, limit, morePages).await
    }

    pub async fn createSession(
        self: &Arc<Self>,
        request: AcpCreateSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        self.createOnLane(request, false).await
    }

    pub async fn createOnLane(
        self: &Arc<Self>,
        request: AcpCreateSessionRequest,
        grokCoda: bool,
    ) -> Result<AcpSessionDetail, AcpError> {
        if grokCoda && (self.vendor.grokModels().is_none() || request.scope != SessionScope::default() || self.bot) {
            return Err(self.unsupported("使用 Coda 模型通道"));
        }
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        let scope = request.scope;
        let conn = self.ensureWorkspaceConnected(&dirStr, scope, grokCoda).await?;
        let createGuard = PendingCreationGuard::new(self.clone(), &conn);

        let (mcpServers, grant) = self.injectFor(&dirStr, scope, false);
        let mut createParams = json!({
            "cwd": dirStr,
            "mcpServers": mcpServers,
        });
        if self.vendor.id() == AcpVendorId::Claude && let Some(catalog) = conn.grokCatalog.get() {
            createParams["modelKeys"] = json!(catalog.keys());
        }
        self.attachSessionMeta(&mut createParams, &mcpServers, &conn);
        let res = conn
            .request("session/new", createParams, Some(rpcTimeout))
            .await
            .inspect_err(|_| self.revokeGrant(grant.clone()))
            .map_err(|err| {
                if !grokCoda && self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录当前内核")
                } else {
                    self.rpcError("ACP_CREATE_FAILED", err)
                }
            })?;

        let metaChanged = if self.vendor.id() == AcpVendorId::Claude || conn.grokCatalog.get().is_some() {
            false
        } else {
            let mut meta = self.meta.lock();
            let changed = meta.authState != AcpAuthState::Authenticated;
            meta.authState = AcpAuthState::Authenticated;
            changed
        };
        let Some(sessionId) = res.get("sessionId").and_then(Value::as_str).map(str::to_owned) else {
            self.revokeGrant(grant);
            return Err(AcpError::badGateway(
                "ACP_BAD_RESPONSE",
                format!("{} 未返回 sessionId", self.vendor.id().asStr()),
            ));
        };
        if matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude | AcpVendorId::Grok) && !super::generic::validSessionId(&sessionId) {
            self.revokeGrant(grant);
            return Err(AcpError::badGateway("ACP_BAD_RESPONSE", "内核返回的会话编号不受支持"));
        }
        if let Some(access) = scope.step
            && let Err(error) = self.steps.add(&sessionId, access)
        {
            self.revokeGrant(grant);
            let _ = conn
                .request("session/close", json!({ "sessionId": sessionId }), Some(Duration::from_secs(10)))
                .await;
            return Err(error);
        }
        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        let tierChanged = if tier.is_some() {
            let mut meta = self.meta.lock();
            let changed = meta.tier.as_ref().map(|t| (&t.id, &t.name))
                != tier.as_ref().map(|t| (&t.id, &t.name));
            meta.tier = tier.clone();
            changed
        } else {
            false
        };
        if metaChanged || tierChanged {
            self.broadcast(AcpStreamEvent::Status {
                status: self.buildStatus(true),
            });
        }

        self.streams.setScope(&sessionId, scope);
        if scope.isScience() {
            // Harness 与 Science 共用内核自己的历史，Science 的会话不出现在 Harness 左栏。
            self.hideSession(&sessionId);
        }
        let mut state = SessionState::new(sessionId.clone(), dirStr.clone(), scope);
        state.loaded = true;
        state.conn = Some(conn.clone());
        state.configOptions = configOptions;
        state.legacyModes = legacyModes;
        if self.vendor.grokModels().is_some() {
            state.grokCatalog = conn.grokCatalog.get().cloned();
            if let Some(catalog) = &state.grokCatalog {
                catalog.project(&mut state.configOptions);
                state.grokModel = state.configOptions.iter().find(|o| o.isModel())
                    .and_then(|o| o.current()).map(|choice| choice.value.clone());
                if state.grokModel.is_none() {
                    self.revokeGrant(grant);
                    return Err(AcpError::unavailable("GROK_MODELS_UNAVAILABLE", "内核未返回可用的 Coda 模型"));
                }
            }
            if self.vendor.id() == AcpVendorId::Grok {
                state.configOptions.push(grok::planOption());
                state.legacyModes = true;
            }
        }
        if self.vendor.id() == AcpVendorId::Dsh {
            state.modelPending = true;
            state.dsh = Some(DshState::default());
            state.modelAlias = self.modelAlias(&conn);
            state.alignModelValue();
        }
        state.tier = tier;
        state.toolkitGrant = grant;
        let replaced = {
            let mut guard = self.sessions.lock();
            if let Some(early) = self.earlyUpdates.lock().remove(&sessionId) {
                early.apply(&mut state);
            }
            if matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude | AcpVendorId::Grok) && guard.get(&sessionId).is_some_and(|old| {
                old.loaded || old.running() || old.background || !old.messages.is_empty() || old.directory != dirStr
            }) {
                drop(guard);
                self.revokeGrant(state.toolkitGrant);
                return Err(AcpError::conflict("ACP_SESSION_INVALID", "内核返回了重复的会话编号"));
            }
            let replaced = guard
                .get_mut(&sessionId)
                .and_then(|existing| existing.toolkitGrant.take());
            guard.insert(sessionId.clone(), state);
            replaced
        };
        drop(createGuard);
        self.revokeGrant(replaced);

        self.tryAlign(&conn, &sessionId).await;
        self.alignModel(&conn, &sessionId).await;
        self.syncDsh(&conn, &sessionId).await;
        self.evictIdleSessions(&dirStr, &sessionId);
        self.buildSessionDetail(&sessionId)
    }

    pub async fn openSession(
        self: &Arc<Self>,
        request: AcpOpenSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let dir = validateCodingDirectory(&request.directory).map_err(mapDirError)?;
        let dirStr = dir.to_string_lossy().into_owned();
        let sessionId = request.sessionId.trim().to_owned();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "sessionId 不能为空"));
        }

        let loadGuard = self.sessionLoadLocks.get(&sessionId).lock_owned().await;
        // 工程换过文件夹、会话已在新目录派生过的，直接打开新编号。
        if !request.scope.isScience() && let Some(next) = self.carriedTo(&sessionId) {
            return Box::pin(self.openSession(AcpOpenSessionRequest { sessionId: next, ..request })).await;
        }
        // 在启动工程进程之前核对已知归属，目录规范化不占用会话锁。
        // 索引不通时，未知 ID 仍须通过原生 session/list 归属校验。
        let saved = self.vendor.grokModels().and_then(|models| models.session(&sessionId).ok().flatten());
        let live = self.sessions.lock().get(&sessionId).map(|s| (s.directory.clone(), s.grokCatalog.is_some()));
        let grokCoda = live.as_ref().map_or(saved.is_some(), |(_, coda)| *coda);
        let knownDir = live.map(|(dir, _)| dir).or_else(|| saved.map(|item| item.summary.cwd))
            .or_else(|| self.sessionDirs.lock().get(&sessionId).cloned());
        let moved = knownDir.as_deref().filter(|_| !request.scope.isScience())
            .and_then(|dir| self.movedDirectory(&sessionId, dir));
        let sameDirectory = knownDir.as_ref().is_some_and(|dir| pathsEqual(dir, &dirStr));
        if moved.as_ref().is_some_and(|dir| dir != &dirStr)
            || (self.vendor.id() != AcpVendorId::Dsh && knownDir.is_some() && !sameDirectory && moved.is_none()) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "该会话不属于当前工程"));
        }
        if self.vendor.id() == AcpVendorId::Grok && !super::generic::validSessionId(&sessionId) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "Grok Build 会话编号无效"));
        }
        if !request.scope.isScience() && let Some(home) = self.strandedIn(&sessionId, &dirStr) {
            // 页面中途放弃请求也要做完：派生出来却没记下编号，下次会再派生一份。
            let (hub, directory) = (self.clone(), dirStr.clone());
            let task = tokio::spawn(async move {
                let _held = loadGuard;
                hub.carrySession(&sessionId, &home, &directory, grokCoda).await
            });
            let next = task.await.map_err(|_| self.connectionReset())??;
            return Box::pin(self.openSession(AcpOpenSessionRequest { sessionId: next, ..request })).await;
        }
        // 注入本工程授权前，外部历史先用 Grok 的目录列表核实归属。
        if self.vendor.id() == AcpVendorId::Grok && knownDir.is_none() {
            self.requireGrokSession(&dirStr, &sessionId).await?;
        }
        let scope = request.scope.restored(self.stepAccess(&sessionId))?;
        // Science 会话换了权限：先记下，进程内能切换的内核在下面对齐预设，`agy` 则换到另一个进程重新载入。
        let rescoped = {
            let mut sessions = self.sessions.lock();
            match sessions.get_mut(&sessionId) {
                Some(entry) if !entry.scope.sameSession(scope) => return Err(elsewhere()),
                Some(entry) if entry.scope != scope && !entry.running() => {
                    entry.scope = scope;
                    true
                }
                _ => false,
            }
        };
        let conn = self.ensureWorkspaceConnected(&dirStr, scope, grokCoda).await?;

        // 复用已载入的会话，不重复注入工具包。只取补时间所需的状态，不预先克隆整段历史。
        let cached = {
            let mut sessions = self.sessions.lock();
            sessions.get_mut(&sessionId).and_then(|entry| {
                entry.lastTouched = Instant::now();
                let ready = entry.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                    && (entry.running() || (entry.loaded && !entry.replaying && sameDirectory));
                ready.then(|| {
                    self.vendor.id() == AcpVendorId::Agy
                        && !entry.running()
                        && entry.messages.iter().any(|m| m.createdAt == 0)
                })
            })
        };
        if let Some(needTimes) = cached {
            if needTimes {
                self.fillReplayTimes(&sessionId, None).await;
            }
            if rescoped {
                self.tryAlign(&conn, &sessionId).await;
            }
        } else {
            let useResume = request.mode.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("resume"));
            self.streams.setScope(&sessionId, scope);
            if scope.isScience() {
                self.hideSession(&sessionId);
            }
            self.loadSessionOnConn(&conn, &sessionId, &dirStr, scope, useResume, true).await?;
        }
        let detail = self.buildSessionDetail(&sessionId)?;
        if !scope.isScience() {
            self.unhideSession(&sessionId);
        }
        Ok(detail)
    }

    // 只在读取日志之后短暂锁定会话。优先用转录时间，再用重放前的内存快照补缺。
    async fn fillReplayTimes(&self, sessionId: &str, fallback: Option<agyLog::TurnTimes>) {
        let times = agyLog::TurnTimes::load(sessionId).await;
        if let Some(entry) = self.sessions.lock().get_mut(sessionId) {
            times.fill(&mut entry.messages);
            if let Some(previous) = fallback
                && entry.messages.iter().any(|m| m.createdAt == 0)
            {
                previous.fill(&mut entry.messages);
            }
        }
    }

    /// 载入或续接会话。读日志的供应商（`dsh`）没有回放：一律 `session/resume`，历史消息读日志投影得到
    /// （`refreshHistory` 为真时无条件重新投影，否则只在内存里还没有消息时投影）。
    async fn loadSessionOnConn(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        dirStr: &str,
        scope: SessionScope,
        useResume: bool,
        refreshHistory: bool,
    ) -> Result<(), AcpError> {
        if self.vendor.id() == AcpVendorId::Grok {
            let meta = self.meta.lock();
            if (useResume && !meta.supportsResume) || (!useResume && !meta.supportsLoad) {
                return Err(self.unsupported("恢复历史会话，请新建对话"));
            }
        }
        if self.vendor.id() == AcpVendorId::Generic && (useResume || !self.meta.lock().supportsLoad) {
            return Err(self.unsupported("恢复历史会话，请新建对话"));
        }
        // 若后台列表正好在探测同一会话，先等其 `session/close` 收尾，避免通知路由交错。
        self.waitProbeFinished(sessionId).await;
        // 新进程先就绪、旧进程 Closed 还没到时，先让旧回合结算一次。调用方持有此会话加载锁。
        let (alreadyBound, stale, oldGrant, oldConn): (_, Vec<AcpStreamEvent>, _, _) = {
            let _order = self.liveOrder.lock();
            let mut sessions = self.sessions.lock();
            match sessions.get_mut(sessionId) {
                Some(state) if state.boundTo(conn) => (true, Vec::new(), None, None),
                Some(state) => {
                    // 先摘掉旧连接，防止读取日志期间仍有它排队的通知写回。
                    let oldConn = state.conn.take().filter(|old| state.loaded && !old.isClosed());
                    state.loaded = false;
                    let mut stale = state.dropTasks();
                    if state.running() {
                        let message = format!("{} 连接已断开", self.vendor.id().processLabel());
                        stale.extend(state.closeTurn(exitedTurn(&message)).events(sessionId));
                    }
                    (false, stale, self.takeGrant(state), oldConn)
                }
                None => (false, Vec::new(), None, None),
            }
        };
        self.revokeGrant(oldGrant);
        // 回合外也可能有待答卡片，换绑前撤回，不能等旧进程退出。
        if !stale.is_empty() || (!alreadyBound && matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude | AcpVendorId::Grok)) {
            self.cancelPendingForSession(sessionId);
        }
        // 换了权限的 `agy` 会话改到另一个进程：旧进程还活着，先让它放下这个会话，避免两边同时持有。
        if let Some(oldConn) = oldConn {
            let _ = oldConn
                .request(
                    "session/close",
                    json!({ "sessionId": sessionId }),
                    Some(Duration::from_secs(10)),
                )
                .await;
        }
        if !stale.is_empty() {
            self.finishLive(&[sessionId.to_owned()]);
            for event in stale {
                self.broadcast(event);
            }
        }
        let fromLog = self.features.historyLog;
        // 单聊只使用宿主历史。旧版 ACP 未通告 resume 时仍按 load 续接。
        let useResume = useResume || (self.bot && self.meta.lock().supportsResume);
        let method = if useResume || fromLog {
            "session/resume"
        } else {
            "session/load"
        };

        // `dsh` 对进程里已经活动的会话再 `session/resume` 会报 `session is already active`：本中枢认为它还绑在
        // 这条存活连接上（工具包开关变化后需要换注入的情形），先关掉再续接。
        if (fromLog || self.vendor.id() == AcpVendorId::Grok) && alreadyBound && !conn.isClosed() {
            let _ = conn
                .request(
                    "session/close",
                    json!({ "sessionId": sessionId }),
                    Some(Duration::from_secs(10)),
                )
                .await;
        }

        // 读日志投影历史（先于续接：此时日志已落盘，续接又会往里追加）。
        let projected = if fromLog {
            let wanted = refreshHistory
                || self
                    .sessions
                    .lock()
                    .get(sessionId)
                    .is_none_or(|s| s.messages.is_empty());
            if wanted {
                dshLog::replay(sessionId).await
            } else {
                None
            }
        } else {
            None
        };

        let modelAlias = self.modelAlias(conn);
        let mut restoreModel = None;
        if let Some(catalog) = conn.grokCatalog.get() {
            let live = self.sessions.lock().get(sessionId).and_then(|s| s.grokModel.clone());
            let selected = match live {
                Some(value) => Some(value),
                None => self.vendor.grokModels().ok_or_else(|| self.connectionReset())?
                    .session(sessionId)?.map(|row| row.model),
            };
            restoreModel = selected.as_deref().and_then(|value| catalog.resolve(value));
        }
        // 准备接收 `session/load` 回放的历史通知（回放期间不向外广播增量）。
        // 重放前先记下内存里已有的非零消息时间，供 transcript 缺失或无法定位时回退补齐。
        let previousTurns = {
            let _order = self.liveOrder.lock();
            let mut guard = self.sessions.lock();
            if conn.isClosed() {
                return Err(self.connectionReset());
            }
            let entry = guard
                .entry(sessionId.to_owned())
                .or_insert_with(|| SessionState::new(sessionId.to_owned(), dirStr.to_owned(), scope));
            entry.scope = scope;
            let preserved = (self.vendor.id() == AcpVendorId::Agy)
                .then(|| agyLog::TurnTimes::fromMessages(&entry.messages));
            // 回放通知会先于载入回执到达，接收连接必须和回放状态一起设置。
            entry.conn = Some(conn.clone());
            self.broadcast(AcpStreamEvent::Compatibility {
                sessionId: entry.sessionId.clone(), compatibility: conn.support.report(),
            });
            entry.directory = dirStr.to_owned();
            entry.loaded = false;
            // 走到这里说明会话不在当前 agy 进程里，之前的后台命令随旧进程结束了。
            entry.clearBackground();
            entry.background = false;
            entry.live.reset();
            entry.dsh = (self.vendor.id() == AcpVendorId::Dsh).then(DshState::default);
            entry.modelAlias = modelAlias;
            entry.preset = entry.keptPreset();
            entry.replaying = !useResume && !fromLog;
            if self.vendor.id() == AcpVendorId::Claude {
                entry.grokCatalog = conn.grokCatalog.get().cloned();
                entry.grokModel.clone_from(&restoreModel);
            }
            if self.vendor.id() == AcpVendorId::Grok {
                // current_mode_update 可能先于载入应答，先给它一个可写的模式项。
                entry.grokCatalog = conn.grokCatalog.get().cloned();
                entry.grokModel.clone_from(&restoreModel);
                entry.configOptions = vec![grok::planOption()];
                entry.legacyModes = true;
            }
            if entry.replaying {
                entry.messages.clear();
                entry.plan.clear();
                entry.focus = None;
                entry.contextUsage = None;
                entry.stopReason = None;
            }
            preserved
        };

        let tainted = self.sessionTainted(sessionId);
        let (mcpServers, grant) = self.injectFor(dirStr, scope, tainted);
        let mut loadParams = json!({
            "sessionId": sessionId,
            "cwd": dirStr,
            "mcpServers": mcpServers,
        });
        if self.vendor.id() == AcpVendorId::Claude && let Some(catalog) = conn.grokCatalog.get() {
            loadParams["modelKeys"] = json!(catalog.keys());
        }
        if self.vendor.id() == AcpVendorId::Claude && let Some(state) = self.sessions.lock().get(sessionId) {
            for option in &state.configOptions {
                if matches!(option.id.as_str(), "claudeChrome" | crate::parts::planOptionId | "reasoning_effort" | "model") {
                    loadParams["previous"][&option.id] = json!(option.currentValue);
                }
            }
        }
        if self.vendor.id() == AcpVendorId::Claude && !scope.isScience()
            && let Some(history) = self.projectHistory.get()
            && let Some(origins) = history.sources(self.vendor.key(), dirStr).remove(sessionId)
        {
            loadParams["historyDirectories"] = json!(origins);
        }
        self.attachSessionMeta(&mut loadParams, &mcpServers, conn);
        let res = conn
            .request(method, loadParams, Some(rpcTimeout))
            .await;

        let res = match res {
            Ok(v) => v,
            Err(err) => {
                {
                    let _order = self.liveOrder.lock();
                    let mut sessions = self.sessions.lock();
                    if let Some(entry) = sessions.get_mut(sessionId).filter(|entry| entry.boundTo(conn)) {
                        entry.replaying = false;
                        entry.loaded = false;
                        if !alreadyBound {
                            entry.conn = None;
                            drop(sessions);
                            self.cancelPendingForSession(sessionId);
                        }
                    }
                }
                self.revokeGrant(grant);
                if conn.grokCatalog.get().is_none() && self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    return Err(AcpError::authRequired("请先登录当前内核"));
                }
                return Err(self.rpcError("ACP_OPEN_FAILED", err));
            }
        };

        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        let (replaced, marked, needAgyTimes) = {
            let mut guard = self.sessions.lock();
            // 载入期间若已断连，迟到的成功回执也不能把会话重新标记为已就绪。
            let Some(entry) = guard.get_mut(sessionId).filter(|entry| entry.boundTo(conn)) else {
                drop(guard);
                self.revokeGrant(grant);
                return Err(self.connectionReset());
            };
            entry.replaying = false;
            entry.loaded = true;
            entry.lastTouched = Instant::now();
            entry.browserSessionId = None;
            if let Some(history) = projected {
                entry.messages = history.messages;
                entry.tasks = history.tasks;
                entry.usage = history.usage;
                entry.stopReason = history.stopReason;
                if !history.title.is_empty() {
                    entry.title = history.title;
                }
            }
            let needAgyTimes = !self.bot && self.vendor.id() == AcpVendorId::Agy
                && entry.messages.iter().any(|m| m.createdAt == 0);
            // 重新载入后 agy 改用新注入的条目，旧授权吊销。载入期间才被标记的，新授权也要补上。
            let marked = grant.clone().filter(|_| entry.tainted && !tainted);
            entry.tainted |= tainted;
            let replaced = std::mem::replace(&mut entry.toolkitGrant, grant);
            if self.vendor.grokModels().is_some() {
                entry.replaceConfigOptions(configOptions);
            } else if !configOptions.is_empty() {
                entry.configOptions = configOptions;
                entry.legacyModes = legacyModes;
                // 换了进程，旧进程合成的权限项作废，下面按新进程的上报重新合成。
                entry.presetMode = false;
                entry.alignModelValue();
            }
            entry.confirm = DshConfirm::Off;
            if tier.is_some() {
                entry.tier = tier.clone();
            }
            (replaced, marked, needAgyTimes)
        };
        self.taintGrant(marked.as_deref());
        let metaChanged = if self.vendor.id() == AcpVendorId::Claude || conn.grokCatalog.get().is_some() {
            false
        } else {
            let mut meta = self.meta.lock();
            let changed = meta.authState != AcpAuthState::Authenticated;
            meta.authState = AcpAuthState::Authenticated;
            changed
        };
        let tierChanged = if tier.is_some() {
            let mut meta = self.meta.lock();
            let changed = meta.tier.as_ref().map(|t| (&t.id, &t.name))
                != tier.as_ref().map(|t| (&t.id, &t.name));
            meta.tier = tier;
            changed
        } else {
            false
        };
        if metaChanged || tierChanged {
            self.broadcast(AcpStreamEvent::Status {
                status: self.buildStatus(true),
            });
        }

        if needAgyTimes {
            self.fillReplayTimes(sessionId, previousTurns).await;
        }
        self.revokeGrant(replaced);
        // 历史里的旧分组编号可对回当前主条目。无法对回时保持未选中，等待用户确认。
        if let Some(value) = restoreModel && self.sessions.lock().get(sessionId).is_some_and(|state| {
            state.confirmedGrokModel().is_none() && state.configOptions.iter().any(|o|
                o.isModel() && o.options.iter().any(|choice| choice.value == value))
        }) {
            self.applyConfig(conn, sessionId, "model", &value).await?;
        }
        self.tryAlign(conn, sessionId).await;
        self.syncDsh(conn, sessionId).await;
        self.evictIdleSessions(dirStr, sessionId);
        Ok(())
    }

    /// 确保目标会话已在所属工程的活跃 `agy acp` 进程中就绪：
    /// 若该工程进程曾重启或工具包开关变化导致 `loaded == false`，先自动补做 `session/load` 与工具包注入，
    /// 避免向未载入该会话的新进程直发 `session/prompt` 或 `session/set_config_option`。
    async fn ensureSessionReady(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        self.sessionConnection(sessionId).await
    }

    /// 调用方已持有该会话的加载锁。
    async fn sessionConnection(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let (directory, scope, boundConn, ready, grokCoda) = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            };
            let alive = state.conn.as_ref().is_some_and(|c| !c.isClosed());
            let ready = alive && (state.running() || (state.loaded && !state.replaying));
            (state.directory.clone(), state.scope, state.conn.clone(), ready, state.grokCatalog.is_some())
        };
        if ready
            && let Some(conn) = boundConn
            && !conn.isClosed()
        {
            return Ok(conn);
        }

        let conn = self.ensureWorkspaceConnected(&directory, scope, grokCoda).await?;
        let alreadyLoaded = self.sessions.lock().get(sessionId).is_some_and(|s| {
            s.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                && (s.running() || (s.loaded && !s.replaying))
        });
        if !alreadyLoaded {
            self.loadSessionOnConn(&conn, sessionId, &directory, scope, false, false)
                .await?;
        }
        Ok(conn)
    }

    pub async fn closeSession(
        self: &Arc<Self>,
        request: AcpCloseSessionRequest,
    ) -> Result<(), AcpError> {
        let sessionId = request.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "sessionId 不能为空"));
        }
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        // 摘掉以后内核再报回合结束就认不出了，先替它报一次：等结束的一方（联调来信、手机接力）才知道已经停了。
        self.conclude(sessionId, |state| state.running().then(|| state.closeTurn(TurnEnd::Stopped("cancelled".to_owned()))));
        let removed = {
            let _order = self.liveOrder.lock();
            let removed = self.sessions.lock().remove(sessionId);
            self.cancelPendingForSession(sessionId);
            removed
        };
        self.earlyUpdates.lock().remove(sessionId);
        let grant = removed.as_ref().and_then(|s| s.toolkitGrant.clone());
        let boundConn = removed.as_ref().and_then(|s| s.conn.clone());
        let scope = removed.as_ref().map(|s| s.scope).unwrap_or_default();
        let sessionDir = removed
            .map(|s| s.directory)
            .or_else(|| self.sessionDirs.lock().get(sessionId).cloned());
        self.revokeGrant(grant);
        self.removeSessionDir(sessionId);
        self.hideSession(sessionId);
        self.historyProbes.lock().remove(sessionId);
        if let Some(conn) = self.findLiveSessionConn(boundConn, sessionDir.as_deref(), scope) {
            let _ = conn
                .request(
                    "session/close",
                    json!({ "sessionId": sessionId }),
                    Some(Duration::from_secs(10)),
                )
                .await;
        }
        Ok(())
    }

    pub async fn action(self: &Arc<Self>, sessionId: &str, action: KernelAction) -> Result<KernelActionResult, AcpError> {
        if let Some(conn) = self.sessions.lock().get(sessionId).and_then(|s| s.conn.clone()) {
            conn.support.require()?;
            if matches!(action, KernelAction::Branch { .. }) && !conn.support.allows("fork") {
                return Err(self.unsupported("分叉会话"));
            }
        }
        match (self.vendor.id(), action) {
            (AcpVendorId::Dsh, action) => self.dshAction(sessionId, action).await,
            (AcpVendorId::Grok, KernelAction::Rename { name }) => {
                let loadLock = self.sessionLoadLocks.get(sessionId);
                let _loadGuard = loadLock.lock().await;
                let conn = self.sessionConnection(sessionId).await?;
                let (cwd, _) = self.locate(sessionId).ok_or_else(|| self.connectionReset())?;
                let change = grok::rename(&conn, sessionId, &cwd, &name).await?;
                self.handleSessionUpdate(&conn, &change);
                Ok(KernelActionResult::default())
            }
            _ => Err(self.unsupported("这个操作")),
        }
    }

    pub async fn setConfigOption(
        self: &Arc<Self>,
        sessionId: &str,
        request: AcpSetConfigRequest,
    ) -> Result<AcpSetConfigResponse, AcpError> {
        // 与来信锁定权限、重新载入排队，免得交错后把锁定的权限改回去。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let conn = self.sessionConnection(sessionId).await?;
        conn.support.require()?;
        if self.vendor.id() == AcpVendorId::Dsh
            && let Some(active) = dshActions::planChoice(&request.configId, &request.value)
        {
            self.setDshPlan(&conn, sessionId, active).await?;
            let options = self.sessions.lock().get(sessionId).map(|state| state.configOptions.clone());
            return Ok(AcpSetConfigResponse { configOptions: options.unwrap_or_default() });
        }
        let (isMode, presetMode, held) = {
            let mut guard = self.sessions.lock();
            match guard.get_mut(sessionId) {
                Some(state) => {
                    let option = state.configOptions.iter().find(|o| o.id == request.configId);
                    let isMode = option.is_some_and(isModeOption);
                    if self.vendor.id() == AcpVendorId::Grok && !option.is_some_and(|item| {
                        matches!(item.id.as_str(), "model" | "reasoning_effort" | crate::parts::planOptionId)
                            && item.options.iter().any(|choice| choice.value == request.value)
                    }) {
                        return Err(self.unsupported("切换该配置"));
                    }
                    if self.vendor.id() == AcpVendorId::Generic && !option.is_some_and(|item| {
                        let supported = isModelOption(item) || matches!(item.id.as_str(), "thought_level" | "reasoning_effort")
                            || item.category.as_deref() == Some("thought_level");
                        supported && !isMode && item.options.iter().any(|choice| choice.value == request.value)
                    }) {
                        return Err(self.unsupported("切换该配置"));
                    }
                    // 选过模型就不再替主人换默认模型。
                    if option.is_some_and(isModelOption) {
                        state.modelPending = false;
                    }
                    if isMode {
                        state.scope.requireOwnerChoice(state.engaged())?;
                    }
                    (isMode, state.presetMode, state.held.is_some())
                }
                None => (false, false, false),
            }
        };
        // `dsh` 的权限预设不在 ACP 里：经模型桥交给插件切换，记住哪个非完全访问的预设由前端写 `settings.preset`；完全访问只作用于当前会话、不写设置。
        if isMode && presetMode {
            // 来信留下的后台任务只有插件看得到：还没停时由它拒绝。
            let confirm = if held { DshConfirm::Settle } else { DshConfirm::Off };
            self.applyPreset(&conn, sessionId, &request.value, confirm).await?;
        } else {
            self.applyConfig(&conn, sessionId, &request.configId, &request.value).await?;
            if request.configId == "model" && conn.grokCatalog.get().is_some()
                && let Some(models) = self.vendor.grokModels()
            {
                let row = self.sessions.lock().get(sessionId).map(SessionState::summary).ok_or_else(|| self.connectionReset())?;
                models.remember(row, Some(request.value.clone()), false)?;
            }
        }
        let mut sessions = self.sessions.lock();
        let Some(state) = sessions.get_mut(sessionId) else {
            return Ok(AcpSetConfigResponse { configOptions: Vec::new() });
        };
        if isMode {
            // 主人自己选过，就不再恢复来信之前的权限。
            state.held = None;
        }
        Ok(AcpSetConfigResponse { configOptions: state.configOptions.clone() })
    }

    /// 收件权限不符时留给用户处理。持锁期间只固定已选模式。
    pub(super) async fn hold(self: &Arc<Self>, sessionId: &str, confirm: Confirm) -> Result<Uuid, AcpError> {
        // 发送也要这把锁：切换期间主人发不出消息，来信不会撞上主人的回合。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let conn = self.sessionConnection(sessionId).await?;
        self.requireAsking()?;
        let (hold, earlier) = {
            let mut guard = self.sessions.lock();
            let state = guard
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话不存在"))?;
            // 同一封来信可能投两次：前一次的回合还没开始时，后一次不能接过它的锁定。
            let arriving = state.held.as_ref().is_some_and(|hold| hold.arriving);
            if arriving || state.working() {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            let Some(mode) = state.configOptions.iter().find(|o| isModeOption(o)) else {
                return Err(AcpError::unavailable("ACP_CONFIG_FAILED", match confirm {
                    Confirm::Letter => "这个会话暂时不能切到逐项确认，来信没有投递",
                    _ => "这个会话暂时不能降低权限",
                }));
            };
            let hold = AskHold::next(state.held.as_ref(), &mode.currentValue, confirm);
            if !hold.confirm.accepts(self.vendor.modeLevel(Some(&mode.currentValue))) {
                return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请先在收件会话选择逐项确认"));
            }
            (hold.clone(), state.held.replace(hold))
        };
        if let Err(error) = self.alignPermission(&conn, sessionId).await {
            let fresh = earlier.is_none();
            if let Some(state) = self.sessions.lock().get_mut(sessionId) {
                state.held = earlier;
            }
            if fresh {
                let _ = self.restoreMode(&conn, sessionId, &hold.previous, DshConfirm::Off).await;
            }
            return Err(error);
        }
        Ok(hold.letter)
    }

    /// 来信或消息引出的活动都停下后恢复原来的权限。还没停下或没恢复成功时报错，权限保持锁定，由调用方过会儿再试。
    pub(super) async fn releaseAsk(self: &Arc<Self>, sessionId: &str, letter: Uuid) -> Result<(), AcpError> {
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let (conn, previous) = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                return Ok(());
            };
            let working = state.working();
            let Some(hold) = state.held.as_mut() else {
                return Ok(());
            };
            if !hold.settle(letter) || working {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            let previous = hold.previous.clone();
            // 连接已断的会话下次载入时重新对齐。先把档位记回原来的，不然会把锁定时的当成它自己的。
            let Some(conn) = state.conn.clone().filter(|conn| state.loaded && !conn.isClosed()) else {
                state.held = None;
                if let Some(mode) = state.configOptions.iter_mut().find(|option| isModeOption(option)) {
                    mode.currentValue = previous;
                }
                return Ok(());
            };
            (conn, previous)
        };
        self.restoreMode(&conn, sessionId, &previous, DshConfirm::Settle).await?;
        if let Some(state) = self.sessions.lock().get_mut(sessionId) {
            state.held = None;
        }
        Ok(())
    }

    async fn restoreMode(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        value: &str,
        confirm: DshConfirm,
    ) -> Result<(), AcpError> {
        let mode = self.sessions.lock().get(sessionId).and_then(|state| {
            let option = state.configOptions.iter().find(|o| isModeOption(o))?;
            Some((option.id.clone(), state.presetMode))
        });
        match mode {
            Some((_, true)) => self.applyPreset(conn, sessionId, value, confirm).await,
            Some((configId, false)) => self.applyConfig(conn, sessionId, &configId, value).await.map(drop),
            None => Ok(()),
        }
    }

    /// 让 agy 切换一个配置项，更新会话状态并广播。模式来自旧版 `modes` 时走 `session/set_mode`；
    /// `session/set_config_option` 的应答按规范带回全部配置项，没带时只改这一项的当前值。
    async fn applyConfig(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        configId: &str,
        value: &str,
    ) -> Result<Vec<AcpConfigOption>, AcpError> {
        let legacyMode = self.sessions.lock().get(sessionId).is_some_and(|state| {
            state.legacyModes && state.configOptions.iter().any(|o| o.id == configId && isModeOption(o))
        });
        let wireValue = if configId == "model" && let Some(catalog) = conn.grokCatalog.get() {
            catalog.key(value)?
        } else {
            value
        };
        let returned = if legacyMode {
            conn.request(
                "session/set_mode",
                json!({ "sessionId": sessionId, "modeId": value }),
                Some(rpcTimeout),
            )
            .await
            .map_err(|err| self.rpcError("ACP_CONFIG_FAILED", err))?;
            Vec::new()
        } else {
            let res = conn
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": sessionId,
                        "configId": configId,
                        "value": wireValue,
                    }),
                    Some(rpcTimeout),
                )
                .await
                .map_err(|err| self.rpcError("ACP_CONFIG_FAILED", err))?;
            res.get("configOptions").map(parseConfigOptions).unwrap_or_default()
        };

        let options = {
            let mut guard = self.sessions.lock();
            match guard.get_mut(sessionId) {
                Some(entry) => {
                    let choosing = configId == "model" && conn.grokCatalog.get().is_some();
                    if choosing {
                        entry.grokModel = Some(value.to_owned());
                    }
                    if returned.is_empty() {
                        if let Some(option) = entry.configOptions.iter_mut().find(|o| o.id == configId) {
                            option.currentValue = value.to_owned();
                        }
                    } else {
                        entry.replaceConfigOptions(returned);
                    }
                    if choosing && entry.confirmedGrokModel().is_none() {
                        return Err(AcpError::bad("ACP_CONFIG_FAILED", "内核未选中指定的 Coda 模型"));
                    }
                    entry.configOptions.clone()
                }
                None => returned,
            }
        };
        self.broadcast(AcpStreamEvent::SessionUpdated {
            sessionId: sessionId.to_owned(),
            title: None,
            configOptions: Some(options.clone()),
            commands: None,
            running: None,
            usage: None,
            contextUsage: None,
            plan: None,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        });
        Ok(options)
    }

    /// 分叉当前 ACP 会话（官方 ACP `session/fork`，`dsh` 经插件）：在同工程目录派生出继承上下文的新会话。
    pub async fn forkSession(
        self: &Arc<Self>,
        sessionId: &str,
    ) -> Result<AcpSessionDetail, AcpError> {
        if !self.features().fork {
            return Err(self.unsupported("分叉会话"));
        }
        if self.vendor.id() == AcpVendorId::Dsh {
            return self.forkDsh(sessionId, None).await;
        }
        let (directory, scope, sourceTitle, sourceMessages, sourcePlan, sourceContextUsage) = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    "未找到可分叉的 Antigravity 会话",
                ));
            };
            (
                state.directory.clone(),
                state.scope,
                state.title.clone(),
                state.messages.clone(),
                state.plan.clone(),
                state.contextUsage.clone(),
            )
        };
        let conn = self.ensureSessionReady(sessionId).await?;
        if !conn.support.allows("fork") { return Err(self.unsupported("分叉会话")); }
        let createGuard = PendingCreationGuard::new(self.clone(), &conn);
        let tainted = self.sessionTainted(sessionId);
        let (mcpServers, grant) = self.injectFor(&directory, scope, tainted);
        let mut forkParams = json!({
            "sessionId": sessionId,
            "cwd": directory,
            "mcpServers": mcpServers,
        });
        self.attachSessionMeta(&mut forkParams, &mcpServers, &conn);
        let res = conn
            .request("session/fork", forkParams, Some(rpcTimeout))
            .await
            .inspect_err(|err| {
                self.revokeGrant(grant.clone());
                if err.code == -32601 { self.missing(&conn, "fork"); }
            })
            .map_err(|err| {
                if self.authError(&err) {
                    self.meta.lock().authState = AcpAuthState::AuthRequired;
                    AcpError::authRequired("请先登录当前内核")
                } else {
                    self.rpcError("ACP_FORK_FAILED", err)
                }
            })?;

        let Some(newSessionId) = res.get("sessionId").and_then(Value::as_str).map(str::to_owned) else {
            self.revokeGrant(grant);
            return Err(AcpError::badGateway("ACP_BAD_RESPONSE", "agy session/fork 未返回 sessionId"));
        };
        let (configOptions, legacyModes) = self.sessionOptions(&res);
        let tier = parseTierInfo(&res);
        if tier.is_some() {
            self.meta.lock().tier = tier.clone();
        }

        self.streams.setScope(&newSessionId, scope);
        let mut state = SessionState::new(newSessionId.clone(), directory.clone(), scope);
        state.loaded = true;
        state.conn = Some(conn.clone());
        state.title = if sourceTitle.is_empty() {
            String::new()
        } else {
            format!("{sourceTitle}（分叉）")
        };
        state.messages = sourceMessages;
        state.plan = sourcePlan;
        state.contextUsage = sourceContextUsage;
        state.configOptions = configOptions;
        state.legacyModes = legacyModes;
        state.tier = tier;
        state.toolkitGrant = grant;
        state.tainted = tainted;
        let replaced = {
            let mut guard = self.sessions.lock();
            if let Some(early) = self.earlyUpdates.lock().remove(&newSessionId) {
                early.apply(&mut state);
            }
            let replaced = guard
                .get_mut(&newSessionId)
                .and_then(|existing| existing.toolkitGrant.take());
            guard.insert(newSessionId.clone(), state);
            replaced
        };
        drop(createGuard);
        self.revokeGrant(replaced);
        self.unhideSession(&newSessionId);
        self.recordSessionDir(&newSessionId, &directory);
        self.tryAlign(&conn, &newSessionId).await;
        self.evictIdleSessions(&directory, &newSessionId);
        self.buildSessionDetail(&newSessionId)
    }

    /// 仅核对受约束的任务。普通会话使用内核返回的原生选项。
    async fn alignPermission(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) -> Result<(), AcpError> {
        let Some(fixed) = self.sessions.lock().get(sessionId).map(SessionState::fixed) else {
            return Ok(());
        };
        let aligned = match self.vendor.id() {
            AcpVendorId::Agy if fixed.is_some() => {
                self.requireAsking()?;
                if self.accessLevel(sessionId) != Some(AccessLevel::Ask) {
                    return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "当前内核权限不符合任务要求"));
                }
                Ok(())
            }
            AcpVendorId::Agy => Ok(()),
            AcpVendorId::Dsh => self.alignPreset(conn, sessionId, fixed).await,
            AcpVendorId::Codex | AcpVendorId::Claude | AcpVendorId::Grok | AcpVendorId::Generic => Ok(()),
        };
        aligned.map_err(|error| AcpError {
            message: format!("没能设置会话权限：{}", error.message),
            ..error
        })
    }

    /// 新建、续接后先对齐一次，让页面马上显示正确的权限；失败不影响打开会话。
    async fn tryAlign(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) {
        if let Err(error) = self.alignPermission(conn, sessionId).await {
            tracing::warn!(error = %error.message, "会话权限对齐失败");
        }
    }

    // ---------- `dsh` 模型路由插件与权限预设 ----------

    /// 插件经模型桥上报的事件（回调可能在任意线程，这里只做内存更新与广播）。
    fn onPluginEvent(self: &Arc<Self>, ticket: &str, event: DshPluginEvent) {
        let event = match event {
            DshPluginEvent::Live { events } => return self.onLive(ticket, events),
            DshPluginEvent::Session { sessionId, kind, data } => return self.onSession(ticket, &sessionId, &kind, &data),
            DshPluginEvent::Retry { sessionId, retry } => return self.onRetry(ticket, &sessionId, retry),
            event => event,
        };
        let (lost, connected) = (matches!(event, DshPluginEvent::Lost), matches!(event, DshPluginEvent::Connected));
        let (change, view) = {
            let mut routers = self.routers.lock();
            let Some(entry) = routers.get_mut(ticket) else {
                return;
            };
            (entry.apply(event), entry.view())
        };
        self.routerWake.notify_waiters();
        if let Some(conn) = &view.conn {
            if lost {
                self.loseDsh(conn);
            } else if connected {
                self.resyncDsh(conn);
            }
        }
        match change {
            Change::Nothing => {}
            Change::Status => self.pushRouterUpdates(&view, None, true),
            Change::Presets => self.pushRouterUpdates(&view, None, false),
            Change::Session(sessionId) => self.pushRouterUpdates(&view, Some(&sessionId), false),
        }
    }

    /// 结束这些会话的实时尾巴并撤回没定稿的块（回合结束、进程退出）；与实时分片、ACP 更新按同一顺序广播。
    fn finishLive(&self, sessionIds: &[String]) {
        let _order = self.liveOrder.lock();
        let drops: Vec<_> = {
            let mut sessions = self.sessions.lock();
            sessionIds.iter().filter_map(|id| sessions.get_mut(id).map(|state| state.live.finish(id))).flatten().collect()
        };
        for event in drops {
            self.broadcast(event);
        }
    }

    /// 插件转述的实时生成分片：只认绑在该进程上的会话（插件只能给自己进程里的会话发预览）。
    fn onLive(&self, ticket: &str, events: Vec<DshLiveEvent>) {
        let Some(conn) = self.routers.lock().get(ticket).and_then(|entry| entry.conn.clone()) else {
            return;
        };
        let _order = self.liveOrder.lock();
        let mut out = Vec::new();
        {
            let mut sessions = self.sessions.lock();
            for event in events {
                let sessionId = match &event {
                    DshLiveEvent::Start { sessionId, .. } | DshLiveEvent::Delta { sessionId, .. } | DshLiveEvent::End { sessionId, .. } => sessionId,
                };
                let Some(state) = sessions.get_mut(sessionId) else {
                    continue;
                };
                if state.replaying || !state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn)) {
                    continue;
                }
                match &event {
                    DshLiveEvent::Start { sessionId, attempt } => out.extend(state.live.start(sessionId, attempt)),
                    DshLiveEvent::Delta { sessionId, attempt, block, kind, text, toolCallId, toolName } => {
                        out.extend(state.endRetry());
                        let kind = match kind {
                            DshLiveKind::Thinking => AcpLiveKind::Thinking,
                            DshLiveKind::Text => AcpLiveKind::Text,
                            DshLiveKind::Tool => AcpLiveKind::Tool,
                        };
                        out.extend(state.live.delta(sessionId, attempt, *block, kind, text, toolCallId.clone(), toolName.clone()));
                    }
                    DshLiveEvent::End { sessionId, attempt, committed, messageId } => {
                        out.extend(state.live.end(sessionId, attempt, *committed, messageId.clone()));
                    }
                }
            }
        }
        for event in out {
            self.broadcast(event);
        }
    }

    /// 把一个进程的状态变化推给绑在它上面的会话：`withRouter` 时带上插件状态，模式项有变化时带上新的配置项。
    fn pushRouterUpdates(&self, view: &RouterView, only: Option<&str>, withRouter: bool) {
        let Some(conn) = &view.conn else {
            return;
        };
        let mut events = Vec::new();
        {
            let mut sessions = self.sessions.lock();
            for (id, state) in sessions.iter_mut() {
                if only.is_some_and(|wanted| wanted != id)
                    || !state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn))
                {
                    continue;
                }
                let changed =
                    state.syncPresetMode(view.presets.as_deref(), view.sessionPresets.get(id).map(String::as_str));
                if changed || withRouter {
                    events.push(AcpStreamEvent::SessionUpdated {
                        sessionId: id.clone(),
                        title: None,
                        configOptions: changed.then(|| state.configOptions.clone()),
                        commands: None,
                        running: None,
                        usage: None,
                        contextUsage: None,
                        plan: None,
                        focus: None,
                        background: None,
                        router: withRouter.then(|| view.status.clone()),
                        browserSessionId: None,
                    });
                }
            }
        }
        for event in events {
            self.broadcast(event);
        }
    }

    /// 会话所在进程的插件状态；只有 `dsh` 会话才有。连接上没有登记（宿主没有模型桥、登记失败）算 `disabled`。
    fn routerOf(&self, state: &SessionState) -> Option<AcpRouterStatus> {
        if let Some(catalog) = &state.grokCatalog {
            return Some(catalog.router.clone());
        }
        if self.vendor.id() != AcpVendorId::Dsh {
            return None;
        }
        let conn = state.conn.as_ref()?;
        let routers = self.routers.lock();
        Some(
            routers
                .values()
                .find(|entry| entry.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
                .map(RouterEntry::status)
                .unwrap_or(AcpRouterStatus {
                    state: AcpRouterState::Disabled,
                    routes: Vec::new(),
                }),
        )
    }

    /// 连接对应的模型桥登记号（没有插件的进程为 `None`）。
    fn ticketForConn(&self, conn: &Arc<AcpConnection>) -> Option<String> {
        self.routers
            .lock()
            .iter()
            .find(|(_, entry)| entry.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
            .map(|(ticket, _)| ticket.clone())
    }

    /// 这个进程的会话怎么把旧的模型编号对回现在的条目；没有模型桥时为空。
    fn modelAlias(&self, conn: &Arc<AcpConnection>) -> Option<ModelAlias> {
        let (ticket, host) = (self.ticketForConn(conn)?, self.vendor.modelHost()?);
        Some(Arc::new(move |route, modelId| host.currentModel(&ticket, route, modelId)))
    }

    /// 记下某会话刚切到的预设并推给页面（插件的 `SessionPreset` 上报与这里的结果通常先后到达，重复的不再广播）。
    fn recordSessionPreset(&self, ticket: &str, sessionId: &str, preset: &str) {
        let view = {
            let mut routers = self.routers.lock();
            let Some(entry) = routers.get_mut(ticket) else {
                return;
            };
            entry.sessionPresets.insert(sessionId.to_owned(), preset.to_owned());
            entry.view()
        };
        self.pushRouterUpdates(&view, Some(sessionId), false);
    }

    /// 等插件连上并报出预设表与本会话的当前预设。插件没加载 / 没有登记时立刻返回 `None`；超时则返回已有的快照。
    async fn waitRouterReady(&self, ticket: &str, sessionId: &str) -> Option<RouterView> {
        let deadline = Instant::now() + routerWait;
        loop {
            let notified = self.routerWake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let view = self.routers.lock().get(ticket).map(RouterEntry::view)?;
            match view.status.state {
                AcpRouterState::NotLoaded | AcpRouterState::Disabled => return None,
                AcpRouterState::Connected if view.presets.is_some() && view.sessionPresets.contains_key(sessionId) => {
                    return Some(view);
                }
                _ => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return (view.status.state == AcpRouterState::Connected).then_some(view);
            }
            let _ = tokio::time::timeout(remaining, notified).await;
        }
    }

    /// 新建或续接 `dsh` 会话后，等插件上报预设，把「权限」项合成进会话，并按设置对齐一次（§4.6）：
    /// 有记住的预设就切到它；没有记住的预设时只把误留在完全访问上的会话切回 `workspace-write`
    /// （预设表无此项则回退插件上报的非完全访问默认预设），从不自动切到完全访问（DS-C6）。
    /// 会话里没有可插入系统提示的机制，对齐的结果只经配置项（盾牌）广播给页面。
    /// 由宿主定死的权限不看记住的预设，还要让插件在工具执行前先问主人（`DshConfirm`）。
    async fn alignPreset(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        fixed: Option<Confirm>,
    ) -> Result<(), AcpError> {
        let fixed = fixed.map(|confirm| match confirm {
            Confirm::Letter => (readOnlyPreset, DshConfirm::Every),
            // 临时降权只做逐项确认这一档：更严，不会高于发起方。
            Confirm::Peer(_) => (readOnlyPreset, DshConfirm::Held),
            Confirm::ReadOnly => (readOnlyPreset, DshConfirm::ReadOnly),
        });
        if let Some((preset, confirm)) = fixed
            && self.sessions.lock().get(sessionId).is_some_and(|state| {
                let mode = state.configOptions.iter().find(|o| isModeOption(o));
                state.confirm == confirm && state.presetMode && mode.is_some_and(|o| o.currentValue == preset)
            })
        {
            return Ok(());
        }
        // 插件没连上就没有预设可切：平时保持原样，由宿主定死权限时不能当作已经生效。
        let absent = || fixed.map_or(Ok(()), |_| Err(presetUnavailable()));
        let Some(ticket) = self.ticketForConn(conn) else {
            return absent();
        };
        let Some(view) = self.waitRouterReady(&ticket, sessionId).await else {
            return absent();
        };
        // 预设可能在会话绑定到进程之前就报过了：这里主动合成，页面立刻能看到。
        self.pushRouterUpdates(&view, Some(sessionId), false);
        let Some((preset, confirm)) = fixed else { return Ok(()) };
        let actual = view.sessionPresets.get(sessionId).ok_or_else(presetUnavailable)?;
        if confirm != DshConfirm::ReadOnly && actual != preset {
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请先在收件会话选择逐项确认"));
        }
        self.applyPreset(conn, sessionId, preset, confirm).await
    }

    /// 新建的 `dsh` 会话先用 `dsh` 自己的默认模型；没配密钥时它不能用，换成能用的（规则见 `usableModel`，与 Codex 未登录时一致）。
    /// Coda 目录可能晚于会话建好才到，所以配置项每次更新都再看一次；主人选过模型或发过消息后不再动。
    async fn alignModel(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str) {
        let target = {
            let mut sessions = self.sessions.lock();
            let Some(state) = sessions.get_mut(sessionId).filter(|s| s.modelPending && s.boundTo(conn)) else {
                return;
            };
            let target = usableModel(&state.configOptions);
            state.modelPending = target.is_none();
            target
        };
        if let Some((configId, value)) = target
            && let Err(error) = self.applyConfig(conn, sessionId, &configId, &value).await
        {
            tracing::warn!(error = %error.message, "dsh 新会话切换到可用模型失败");
        }
    }

    /// `dsh` 会话切换权限预设和逐项确认的程度：经模型桥下发给插件并等回执，成功后同步配置项；失败原样带回插件给的原因（502）。
    async fn applyPreset(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        preset: &str,
        confirm: DshConfirm,
    ) -> Result<(), AcpError> {
        let (Some(ticket), Some(host)) = (self.ticketForConn(conn), self.vendor.modelHost()) else {
            return Err(presetUnavailable());
        };
        let params = json!({ "preset": preset, "confirm": confirm.asStr() });
        host.call(&ticket, sessionId, "preset", params, dshSession::askTimeout)
            .await
            .map_err(|reason| AcpError::badGateway("ACP_CONFIG_FAILED", reason))?;
        if let Some(state) = self.sessions.lock().get_mut(sessionId).filter(|state| state.boundTo(conn)) {
            state.confirm = if confirm == DshConfirm::Settle { DshConfirm::Off } else { confirm };
        }
        self.recordSessionPreset(&ticket, sessionId, preset);
        Ok(())
    }

    /// 要求模型桥重算该会话所在进程的 Coda 模型目录（打开模型弹层、页面聚焦时调用）；有变化才会推送。
    pub fn refreshModels(&self, sessionId: &str) -> Result<(), AcpError> {
        if self.vendor.id() != AcpVendorId::Dsh {
            return Err(self.unsupported("模型目录刷新"));
        }
        let conn = match self.sessions.lock().get(sessionId) {
            Some(state) => state.conn.clone(),
            None => {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            }
        };
        if let Some(conn) = conn {
            self.refreshCatalogFor(&conn);
        }
        Ok(())
    }

    /// 通知模型桥重算连接所在进程的目录（没有插件的进程什么也不做）。
    fn refreshCatalogFor(&self, conn: &Arc<AcpConnection>) {
        if let (Some(ticket), Some(host)) = (self.ticketForConn(conn), self.vendor.modelHost()) {
            host.refreshCatalog(&ticket);
        }
    }

    /// 只处理当前批次的回执。旧回执和仍有在途追加输入的批次不清理卡片与实时片段。
    fn finishPrompt(self: &Arc<Self>, sid: &str, turnId: Uuid, response: Result<Value, JsonRpcError>) {
        let usage = response.as_ref().ok().and_then(|val| match self.vendor.id() {
            AcpVendorId::Grok => grok::usage(val),
            _ => val.get("usage").and_then(parseUsage),
        });
        let authNeeded = response.as_ref().is_err_and(|error| self.authError(error))
            && !self.sessions.lock().get(sid).is_some_and(|state| state.grokCatalog.is_some());
        let end = match response {
            Ok(val) if self.vendor.id() == AcpVendorId::Grok && grok::bareEnd(&val)
                && self.sessions.lock().get(sid).and_then(|state| state.messages.last())
                    .is_some_and(|last| last.role == "user" && last.id == turnId.to_string()) =>
            {
                TurnEnd::Failed {
                    code: Some("GROK_MODEL_UNAVAILABLE".to_owned()),
                    message: "Grok Build 未接收本轮请求，请检查可用模型或新建会话".to_owned(),
                }
            }
            Ok(val) => TurnEnd::Stopped(val.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn").to_owned()),
            Err(err) => TurnEnd::Failed {
                code: if authNeeded {
                    Some("ACP_AUTH_REQUIRED".to_owned())
                } else {
                    (err.code == -32099).then(|| "ACP_EXITED".to_owned())
                },
                message: if self.vendor.id() == AcpVendorId::Dsh { super::dshView::plainFailure(&err.message) } else { err.message },
            },
        };
        let waiting = self.sessions.lock().get(sid).and_then(SessionState::turnState);
        if waiting.is_none_or(|(id, pending)| id != turnId || pending == 0) {
            return;
        }
        if authNeeded {
            self.meta.lock().authState = AcpAuthState::AuthRequired;
        }
        self.settleTurn(sid, turnId, end, usage.as_ref());
    }

    pub async fn promptSession(
        self: &Arc<Self>,
        sessionId: &str,
        request: AcpPromptRequest,
    ) -> Result<AcpPromptResponse, AcpError> {
        let (directory, science) = {
            let guard = self.sessions.lock();
            let Some(state) = guard.get(sessionId) else {
                return Err(AcpError::notFound(
                    "ACP_SESSION_NOT_FOUND",
                    format!(
                        "未找到已打开的 {} 会话，请先新建或打开会话",
                        self.vendor.id().displayName()
                    ),
                ));
            };
            (state.directory.clone(), state.scope.isScience())
        };

        if self.vendor.id() == AcpVendorId::Grok && grok::bypassCommand(&request.text) {
            return Err(self.unsupported("跳过工具授权"));
        }
        let isDsh = self.vendor.id() == AcpVendorId::Dsh;
        let (promptBlocks, displayAttachments) =
            buildPromptBlocks(&directory, &request.text, &request.attachments, isDsh || self.vendor.id() == AcpVendorId::Claude)?;
        if promptBlocks.is_empty() {
            return Err(AcpError::bad("ACP_EMPTY_PROMPT", "发送内容不能为空"));
        }

        // 沿用载入锁，把开始与结算的短操作和同名会话的关闭、重开排成同一顺序。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let start = loadLock.lock().await;
        let _moving = self.projectHistory.get().filter(|_| !science)
            .map(|history| history.gate(&directory).try_read_owned()).transpose()
            .map_err(|_| AcpError::conflict("KERNEL_BUSY", "正在更换项目位置"))?;
        if !science && (self.movedDirectory(sessionId, &directory).is_some_and(|dir| dir != directory)
            || self.sessions.lock().get(sessionId).is_none_or(|s| s.directory != directory)) {
            return Err(AcpError::conflict("ACP_SESSION_INVALID", "项目位置已更换，请从新位置重新打开会话"));
        }
        let conn = self.sessionConnection(sessionId).await?;
        conn.support.require()?;
        let fixed = match self.sessions.lock().get_mut(sessionId) {
            Some(state) => {
                if let Some(hold) = state.held.as_mut().filter(|hold| hold.arriving) {
                    if !request.exclusive {
                        return Err(hold.busy());
                    }
                    hold.arriving = false;
                }
                state.fixed().is_some()
            }
            None => false,
        };
        if fixed {
            self.alignPermission(&conn, sessionId).await?;
        }
        let messageId = Uuid::new_v4();
        let userMessage = AcpMessage {
            id: messageId.to_string(),
            role: "user".to_owned(),
            text: request.text,
            parts: Vec::new(),
            attachments: displayAttachments,
            createdAt: nowMs(),
        };
        let promptId = request.promptId.filter(|id| Uuid::parse_str(id).is_ok());
        if isDsh {
            let (tracked, busy) = {
                let sessions = self.sessions.lock();
                sessions.get(sessionId).map(|state| (state.tracked(), state.running())).unwrap_or_default()
            };
            if busy && !conn.support.allows("steering") {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "当前版本不支持插话，请等本轮结束"));
            }
            let command = !request.exclusive && request.attachments.is_empty() && self.isDshCommand(sessionId, &userMessage.text);
            let images = promptBlocks.iter().any(|block| block["type"] == "image");
            if command {
                let line = userMessage.text.clone();
                self.runCommand(&conn, sessionId, &line, Some(userMessage), promptId)?;
                self.recordPrompt(sessionId, &directory, science);
                return Ok(AcpPromptResponse { accepted: true, steered: false });
            }
            // 运行中追加，或带着图片：ACP 都做不到，经插件交给内核。
            if tracked && (busy && !request.exclusive || images && !busy) {
                self.refreshCatalogFor(&conn);
                self.sendDsh(&conn, sessionId, &promptBlocks, userMessage, promptId).await?;
                self.recordPrompt(sessionId, &directory, science);
                return Ok(AcpPromptResponse { accepted: true, steered: busy });
            }
        }

        let grokCoda = conn.grokCatalog.get().is_some();
        if grokCoda && let Some(models) = self.vendor.grokModels() {
            let (mut row, selected) = {
                let states = self.sessions.lock();
                let state = states.get(sessionId).filter(|s| s.boundTo(&conn) && !conn.isClosed())
                    .ok_or_else(|| self.connectionReset())?;
                if state.running() {
                    return Err(AcpError::conflict("ACP_TURN_RUNNING", "上一回合仍在进行，请等它结束后再发送"));
                }
                let selected = state.confirmedGrokModel()
                    .ok_or_else(|| AcpError::conflict("GROK_MODELS_UNAVAILABLE", "原模型已不可用，请重新选择 Coda 模型"))?;
                (state.summary(), selected.to_owned())
            };
            if self.vendor.id() == AcpVendorId::Claude && row.title.is_empty()
                && models.session(sessionId)?.is_none()
            {
                row.title = super::prompt::plainTitle(&userMessage.text).chars().take(120).collect();
            }
            models.remember(row, Some(selected), true)?;
        }

        // 与断连共用排序锁，避免先发结束、后发迟到的开始。索引写盘和模型桥通知在锁外。
        let order = self.liveOrder.lock();
        let (turnId, steered) = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话不存在"));
            };
            if !state.boundTo(&conn) || conn.isClosed() {
                return Err(self.connectionReset());
            }
            if grokCoda && state.confirmedGrokModel().is_none() {
                return Err(AcpError::conflict("GROK_MODELS_UNAVAILABLE", "请重新选择可用的 Coda 模型"));
            }
            let wasRunning = state.running();
            // `dsh` 的追加走插件，到这里说明插件没有连上。
            if wasRunning && (request.exclusive || isDsh || !self.features.steering || !conn.support.allows("steering")) {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "上一回合仍在进行，请等它结束后再发送",
                ));
            }
            (state.beginPrompt(messageId, Some(&userMessage)), wasRunning)
        };
        self.broadcast(AcpStreamEvent::TurnStart {
            sessionId: sessionId.to_owned(),
            promptId,
            userMessage: Some(userMessage),
        });
        if !steered {
            self.broadcast(turnEvent(sessionId.to_owned(), true, Some(false), None));
        }
        drop(order);

        // 发提示词前让模型桥重算一次目录（不等结果，有变化才推送）。
        self.refreshCatalogFor(&conn);
        if grokCoda {
            self.unhideSession(sessionId);
        } else {
            self.recordPrompt(sessionId, &directory, science);
        }

        // 先写出提问再返回：主人紧接着点的停止要排在它后面，否则内核当作没有回合，停止就丢了。
        let params = json!({ "sessionId": sessionId, "prompt": promptBlocks });
        let mut reply = Box::pin(async move { conn.request("session/prompt", params, None).await });
        let written = std::future::poll_fn(|cx| Poll::Ready(reply.as_mut().poll(cx))).await;
        // 等待远端回执期间不持锁，允许追加输入、关闭以及取消。
        drop(start);
        let hub = self.clone();
        let sid = sessionId.to_owned();
        tokio::spawn(async move {
            let res = match written {
                Poll::Ready(res) => res,
                Poll::Pending => reply.await,
            };

            let _finish = loadLock.lock().await;
            hub.finishPrompt(&sid, turnId, res);
        });

        Ok(AcpPromptResponse {
            accepted: true,
            steered,
        })
    }

    /// 仅在用户真实发出请求后才登记到工作区会话索引，切换模式空草稿不落左栏。
    fn recordPrompt(&self, sessionId: &str, directory: &str, science: bool) {
        if !science {
            self.unhideSession(sessionId);
        }
        self.historyProbes.lock().remove(sessionId);
        self.recordSessionDir(sessionId, directory);
    }

    pub async fn cancelSession(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        self.cancelPendingForSession(sessionId);
        let (boundConn, directory, scope) = {
            let guard = self.sessions.lock();
            guard
                .get(sessionId)
                .map(|s| (s.conn.clone(), Some(s.directory.clone()), s.scope))
                .unwrap_or_default()
        };
        if let Some(conn) = self.findLiveSessionConn(boundConn, directory.as_deref(), scope) {
            if self.vendor.id() == AcpVendorId::Dsh {
                self.haltDsh(&conn, sessionId).await;
            }
            conn.notify("session/cancel", json!({ "sessionId": sessionId }))
                .map_err(|err| self.rpcError("ACP_CANCEL_FAILED", err))?;
        }
        // 没有进行中的回合时停的是后台命令与 agy 自己接着的输出（agy 收到 session/cancel 会结束它的命令）：
        // 不会再有回合结束来收尾，这里直接收起后台运行态。
        if let Some(state) = self.sessions.lock().get_mut(sessionId)
            && !state.running()
        {
            state.clearBackground();
        }
        self.syncBackground(sessionId);
        Ok(())
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        request: AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        let cancelled = request.cancelled.unwrap_or(false) || request.optionId.is_none();
        let pending = {
            let mut guard = self.pendingPermissions.lock();
            let Some(item) = guard.get(&request.requestId) else {
                return Err(AcpError::notFound(
                    "ACP_PERMISSION_NOT_FOUND",
                    "授权请求已过期或已处理",
                ));
            };
            if item.request.sessionId != sessionId {
                return Err(AcpError::bad(
                    "ACP_SESSION_MISMATCH",
                    "授权请求不属于当前会话",
                ));
            }
            // 先校验选项再移除：无效答复不能吞掉请求，否则 agy 一直等不到回复，主人也无法重答。
            if !cancelled
                && !item
                    .request
                    .options
                    .iter()
                    .any(|opt| Some(opt.optionId.as_str()) == request.optionId.as_deref())
            {
                return Err(AcpError::bad("ACP_OPTION_INVALID", "无效的授权选项"));
            }
            guard.remove(&request.requestId).expect("verified entry")
        };

        let outcome = if cancelled {
            json!({ "outcome": { "outcome": "cancelled" } })
        } else {
            let optionId = request.optionId.as_deref().unwrap_or("");
            json!({ "outcome": { "outcome": "selected", "optionId": optionId } })
        };

        pending
            .conn
            .respondResult(pending.rpcId, outcome)
            .map_err(|err| self.rpcError("ACP_REPLY_FAILED", err))?;

        self.touchActivity(sessionId);
        self.broadcast(AcpStreamEvent::PermissionResolved {
            sessionId: sessionId.to_owned(),
            requestId: request.requestId,
            optionId: if cancelled { None } else { request.optionId },
            cancelled,
        });
        Ok(())
    }

    pub fn replyElicit(
        self: &Arc<Self>,
        sessionId: &str,
        request: AcpElicitReplyRequest,
    ) -> Result<(), AcpError> {
        if !self.features.elicit {
            return Err(self.unsupported("表单提问"));
        }
        // 先校验动作再移除挂起项，理由同 replyPermission。
        let action = match request.action.as_str() {
            "accept" | "decline" | "cancel" => request.action.clone(),
            _ => return Err(AcpError::bad("ACP_ELICIT_ACTION_INVALID", "无效的答复动作")),
        };
        let pending = {
            let mut guard = self.pendingElicitations.lock();
            let Some(item) = guard.get(&request.requestId) else {
                return Err(AcpError::notFound(
                    "ACP_ELICIT_NOT_FOUND",
                    "提问请求已过期或已处理",
                ));
            };
            if !item.request.sessionId.is_empty() && item.request.sessionId != sessionId {
                return Err(AcpError::bad(
                    "ACP_SESSION_MISMATCH",
                    "提问请求不属于当前会话",
                ));
            }
            let answers = item.reply.answers(&action, request.content.as_ref())?;
            (guard.remove(&request.requestId).expect("verified entry"), answers)
        };

        let (asked, answers) = pending;
        let send = |rpcId, value| asked.conn.respondResult(rpcId, value)
            .map_err(|err| self.rpcError("ACP_REPLY_FAILED", err));
        match asked.reply {
            ElicitReply::Rpc(id) => {
                let mut result = json!({ "action": action });
                if action == "accept" {
                    result["content"] = request.content.unwrap_or_else(|| json!({}));
                }
                send(id, result)?;
            }
            ElicitReply::Grok(id, question) => send(id, answers.unwrap_or_else(|| question.dismissed()))?,
            _ => self.deliverAnswer(asked.conn, sessionId, &request.requestId, answers),
        }

        self.touchActivity(sessionId);
        self.broadcast(AcpStreamEvent::ElicitResolved {
            sessionId: sessionId.to_owned(),
            requestId: request.requestId,
            action,
        });
        Ok(())
    }

    /// 主人刚答了卡片，agy 随后才接着输出：收尾计时从这里重新算，免得刚答完就收起后台运行态。
    fn touchActivity(&self, sessionId: &str) {
        if let Some(state) = self.sessions.lock().get_mut(sessionId) {
            state.lastActivity = Instant::now();
        }
    }

    fn hasPendingCards(&self, sessionId: &str) -> bool {
        self.pendingPermissions.lock().values().any(|p| p.request.sessionId == sessionId)
            || self.pendingElicitations.lock().values().any(|e| e.request.sessionId == sessionId)
    }

    /// 后台运行态变了就推给页面。
    fn syncBackground(&self, sessionId: &str) {
        let changed = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                return;
            };
            let now = state.backgroundNow();
            (now != state.background).then(|| {
                state.background = now;
                now
            })
        };
        if let Some(active) = changed {
            self.broadcast(backgroundEvent(sessionId.to_owned(), active));
        }
    }

    /// agy 自己接着输出时的收尾计时：安静满 `autonomousQuiet`、且没有待处理的授权或提问卡片时算它说完。
    fn spawnSettle(self: &Arc<Self>, sessionId: String) {
        let hub = self.clone();
        tokio::spawn(async move {
            loop {
                let waitingCard = hub.hasPendingCards(&sessionId);
                let wait = {
                    let mut guard = hub.sessions.lock();
                    let Some(state) = guard.get_mut(&sessionId) else {
                        return;
                    };
                    if !state.autonomous {
                        return;
                    }
                    let quiet = state.lastActivity.elapsed();
                    if quiet < autonomousQuiet {
                        autonomousQuiet - quiet
                    } else if waitingCard {
                        autonomousQuiet
                    } else {
                        state.autonomous = false;
                        break;
                    }
                };
                tokio::time::sleep(wait).await;
            }
            hub.syncBackground(&sessionId);
        });
    }

    pub async fn shutdown(&self) {
        self.disconnectAll().await;
        self.streams.clear();
        let pending = self.previewExit.lock().take();
        if let Some(exit) = pending {
            let _ = exit.await;
        }
    }

    /// 这条 JSON-RPC 错误是否表示要登录：只对有认证流程的供应商成立（`dsh` 没有，`-32000` 对它只是普通失败）。
    fn authError(&self, err: &JsonRpcError) -> bool {
        self.features.auth && isAuthRequiredError(err)
    }

    /// JSON-RPC 错误转成路由错误；没有认证流程的供应商不映射成「请先登录」。
    fn rpcError(&self, code: &'static str, err: JsonRpcError) -> AcpError {
        if self.features.auth {
            return mapRpcError(code, err);
        }
        if err.code == -32098 {
            return AcpError::timeout(err.message);
        }
        AcpError::badGateway(code, err.message)
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        let sessions = self.sessions.lock();
        let sessionDirs = self.sessionDirs.lock();
        let pendingPermissions = self.pendingPermissions.lock();
        let pendingElicitations = self.pendingElicitations.lock();

        let running = sessions
            .values()
            .filter(|s| s.running())
            .map(|s| AcpPulseRunningSession {
                surface: s.scope.surface,
                sessionId: s.sessionId.clone(),
                directory: s.directory.clone(),
                title: s.title.clone(),
                startedAtMs: s.startedAtMs(),
            })
            .collect();

        let resolveDir = |sessionId: &str| -> String {
            sessions
                .get(sessionId)
                .map(|s| s.directory.clone())
                .or_else(|| sessionDirs.get(sessionId).cloned())
                .unwrap_or_default()
        };

        let surfaceOf = |sessionId: &str| {
            sessions.get(sessionId).map(|s| s.scope.surface).unwrap_or_default()
        };

        let mut pending = Vec::new();
        for p in pendingPermissions.values() {
            pending.push(AcpPulsePendingItem {
                surface: surfaceOf(&p.request.sessionId),
                kind: "permission",
                requestId: p.request.requestId.clone(),
                sessionId: p.request.sessionId.clone(),
                directory: resolveDir(&p.request.sessionId),
                title: p.request.title.clone(),
                toolName: p.request.toolName.clone(),
            });
        }
        for e in pendingElicitations.values() {
            pending.push(AcpPulsePendingItem {
                surface: surfaceOf(&e.request.sessionId),
                kind: "elicit",
                requestId: e.request.requestId.clone(),
                sessionId: e.request.sessionId.clone(),
                directory: resolveDir(&e.request.sessionId),
                title: e.request.message.clone(),
                toolName: String::new(),
            });
        }

        AcpPulseSnapshot {
            vendor: self.vendor.id().asStr(),
            running,
            pending,
        }
    }

    /// 取消归属指定连接的待决授权与提问卡片，不影响其他工程的连接。
    fn cancelPendingForConn(&self, conn: &Arc<AcpConnection>) {
        let permIds: Vec<String> = self
            .pendingPermissions
            .lock()
            .iter()
            .filter(|(_, p)| Arc::ptr_eq(&p.conn, conn))
            .map(|(k, _)| k.clone())
            .collect();
        for id in permIds {
            if let Some(p) = self.pendingPermissions.lock().remove(&id) {
                self.broadcast(AcpStreamEvent::PermissionResolved {
                    sessionId: p.request.sessionId,
                    requestId: p.request.requestId,
                    optionId: None,
                    cancelled: true,
                });
            }
        }
        let elicitIds: Vec<String> = self
            .pendingElicitations
            .lock()
            .iter()
            .filter(|(_, e)| Arc::ptr_eq(&e.conn, conn))
            .map(|(k, _)| k.clone())
            .collect();
        for id in elicitIds {
            if let Some(e) = self.pendingElicitations.lock().remove(&id) {
                self.broadcast(AcpStreamEvent::ElicitResolved {
                    sessionId: e.request.sessionId,
                    requestId: e.request.requestId,
                    action: "cancel".to_owned(),
                });
            }
        }
    }

    fn cancelPendingForSession(&self, sessionId: &str) {
        let permIds: Vec<String> = self
            .pendingPermissions
            .lock()
            .iter()
            .filter(|(_, p)| p.request.sessionId == sessionId)
            .map(|(k, _)| k.clone())
            .collect();
        for id in permIds {
            if let Some(p) = self.pendingPermissions.lock().remove(&id) {
                let _ = p
                    .conn
                    .respondResult(p.rpcId, json!({ "outcome": { "outcome": "cancelled" } }));
                self.broadcast(AcpStreamEvent::PermissionResolved {
                    sessionId: sessionId.to_owned(),
                    requestId: id,
                    optionId: None,
                    cancelled: true,
                });
            }
        }
        let elicitIds: Vec<String> = self
            .pendingElicitations
            .lock()
            .iter()
            .filter(|(_, e)| e.request.sessionId == sessionId)
            .map(|(k, _)| k.clone())
            .collect();
        for id in elicitIds {
            if let Some(e) = self.pendingElicitations.lock().remove(&id) {
                // 插件转来的提问随回合一起撤回，不用答复。
                match e.reply {
                    ElicitReply::Rpc(id) => { let _ = e.conn.respondResult(id, json!({ "action": "cancel" })); }
                    ElicitReply::Grok(id, question) => { let _ = e.conn.respondResult(id, question.dismissed()); }
                    _ => {}
                }
                self.broadcast(AcpStreamEvent::ElicitResolved {
                    sessionId: sessionId.to_owned(),
                    requestId: id,
                    action: "cancel".to_owned(),
                });
            }
        }
    }

    /// 仅在前端需要完整详情时复制一次可见消息，重连和配置同步无需构造详情。
    pub(crate) fn turnError(&self, sessionId: &str) -> Option<String> {
        self.turnErrors.lock().get(sessionId).cloned()
    }

    pub(super) fn relayView(&self, sessionId: &str) -> Result<(AcpSessionDetail, bool), AcpError> {
        let fullAccess = self.settings.lock().fullAccess;
        Ok((self.buildSessionDetail(sessionId)?, fullAccess))
    }

    fn buildSessionDetail(&self, sessionId: &str) -> Result<AcpSessionDetail, AcpError> {
        let pendingPermissions = self
            .pendingPermissions
            .lock()
            .values()
            .filter(|p| p.request.sessionId == sessionId)
            .map(|p| p.request.clone())
            .collect();
        let pendingElicitations = self
            .pendingElicitations
            .lock()
            .values()
            .filter(|e| e.request.sessionId == sessionId)
            .map(|e| e.request.clone())
            .collect();
        let sessions = self.sessions.lock();
        let state = sessions.get(sessionId)
            .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
        Ok(AcpSessionDetail {
            compatibility: state.conn.as_ref().filter(|conn| !conn.isClosed()).map(|conn| conn.support.report()),
            sessionId: state.sessionId.clone(),
            directory: state.directory.clone(),
            title: state.title.clone(),
            running: state.running(),
            background: state.background,
            configOptions: state.configOptions.clone(),
            commands: state.commands.clone(),
            tier: state.tier.clone(),
            messages: state.messages.clone(),
            pendingPermissions,
            pendingElicitations,
            usage: state.usage.clone(),
            contextUsage: state.contextUsage.clone(),
            plan: state.plan.clone(),
            focus: state.focus.clone(),
            stopReason: state.stopReason.clone(),
            codexWriterBusy: None,
            router: self.routerOf(state),
            browserSessionId: state.browserSessionId.clone(),
            live: state.live.snapshot(),
            tasks: state.tasks.clone(),
            goal: state.goal.clone(),
            retry: state.retry.clone(),
            codaToolsFull: (state.scope == SessionScope::default() && state.toolkitGrant.is_some()).then_some(state.toolsFull),
            step: state.scope.step,
        })
    }

    fn recordSessionDir(&self, sessionId: &str, directory: &str) {
        let snapshot = {
            let mut guard = self.sessionDirs.lock();
            if guard.get(sessionId).is_some_and(|cur| cur == directory) {
                return;
            }
            guard.insert(sessionId.to_owned(), directory.to_owned());
            guard.clone()
        };
        let _ = saveSessionDirs(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn removeSessionDir(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.sessionDirs.lock();
            if guard.remove(sessionId).is_none() {
                return;
            }
            guard.clone()
        };
        let _ = saveSessionDirs(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    /// 不列进左栏的会话：主人移除的，工作流代开的，和换文件夹后已有新编号的。
    fn unlisted(&self) -> HashSet<String> {
        let mut ids = self.hiddenSessions.lock().clone();
        ids.extend(self.steps.ids());
        if let Some(history) = self.projectHistory.get() {
            ids.extend(history.replaced(self.vendor.key()));
        }
        ids
    }

    fn hideSession(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.hiddenSessions.lock();
            if !guard.insert(sessionId.to_owned()) {
                return;
            }
            if guard.len() > maxHiddenSessions {
                let overflow = guard.len() - maxHiddenSessions;
                let victims: Vec<String> = guard
                    .iter()
                    .filter(|id| id.as_str() != sessionId)
                    .take(overflow)
                    .cloned()
                    .collect();
                for victim in victims {
                    guard.remove(&victim);
                }
            }
            guard.clone()
        };
        let _ = saveHiddenSessions(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn unhideSession(&self, sessionId: &str) {
        let snapshot = {
            let mut guard = self.hiddenSessions.lock();
            if !guard.remove(sessionId) {
                return;
            }
            guard.clone()
        };
        let _ = saveHiddenSessions(&self.harnessDir, self.vendor.id().filePrefix(), &snapshot);
    }

    fn spawnInboundLoop(
        self: &Arc<Self>,
        conn: Arc<AcpConnection>,
        mut rx: mpsc::UnboundedReceiver<InboundMessage>,
        spec: LaunchSpec,
    ) {
        let hub = self.clone();
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                match msg {
                    InboundMessage::Notification { method, mut params } => {
                        let grok = hub.vendor.id() == AcpVendorId::Grok;
                        let modelChange = grok && method == "_x.ai/session_notification"
                            && params["update"]["sessionUpdate"] == "model_auto_switched";
                        if method == "session/update" || modelChange {
                            if grok {
                                grok::normalizeUpdate(&mut params);
                            }
                            hub.handleSessionUpdate(&conn, &params);
                        }
                    }
                    InboundMessage::Request { id, method, params } => {
                        hub.handleInboundRequest(&conn, id, &method, &params);
                    }
                    InboundMessage::Reply { waiter, result } => {
                        let _ = waiter.send(result);
                    }
                    InboundMessage::Closed { stderr } => {
                        // 进程已退出：删临时文件，并交还供应商（吊销登记号等）。
                        hub.releaseSpec(&spec);
                        let (stillTracked, anyConnected) = {
                            let mut pool = hub.conns.lock();
                            let removed = pool.removeConn(&conn);
                            (removed, pool.hasAlive())
                        };
                        // 仅在全部连接都已断开时才写入全局 lastError，避免单工程异常退出污染其他正常工程的状态。
                        if stillTracked && !anyConnected && !stderr.is_empty() {
                            hub.meta.lock().lastError =
                                Some((Some("ACP_EXITED".to_owned()), stderr.clone()));
                        }
                        hub.cancelPendingForConn(&conn);

                        let label = hub.vendor.id().processLabel();
                        let exitMsg = if stderr.is_empty() {
                            format!("{label} 进程意外断开")
                        } else {
                            format!("{label} 进程意外断开：{stderr}")
                        };
                        let statusChanged = hub.disconnectSessions(Some(&conn), &exitMsg);
                        if stillTracked || statusChanged {
                            let status = hub.buildStatus(anyConnected);
                            hub.broadcast(AcpStreamEvent::Status { status });
                        }
                        break;
                    }
                }
            }
        });
    }

    fn handleInboundRequest(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        id: Value,
        method: &str,
        params: &Value,
    ) {
        let grok = self.vendor.id() == AcpVendorId::Grok;
        // 归属检查到发卡之间不能让会话换绑，否则旧进程的请求会落到新连接上。
        let scoped = grok || matches!(self.vendor.id(), AcpVendorId::Generic | AcpVendorId::Claude);
        let _order = scoped.then(|| self.liveOrder.lock());
        if scoped && (conn.isClosed() || !params["sessionId"].as_str().is_some_and(|sid| {
            self.sessions.lock().get(sid).is_some_and(|state| state.boundTo(conn))
        })) {
            let _ = conn.respondError(id, -32602, "会话已关闭或不属于当前进程");
            return;
        }
        match method {
            "session/request_permission" => {
                let requestId = Uuid::new_v4().to_string();
                let Some(mut perm) = parsePermissionRequest(requestId.clone(), params) else {
                    let _ = conn.respondResult(id, json!({ "outcome": { "outcome": "cancelled" } }));
                    return;
                };
                // 只读的子会话不问主人。选「拒绝」而不是取消，回合才能接着跑。
                if self.stepAccess(&perm.sessionId) == Some(StepAccess::ReadOnly) {
                    let refusal = perm.options.iter().find(|option| option.kind.starts_with("reject"));
                    let outcome = refusal.map_or_else(
                        || json!({ "outcome": "cancelled" }),
                        |option| json!({ "outcome": "selected", "optionId": option.optionId }),
                    );
                    let _ = conn.respondResult(id, json!({ "outcome": outcome }));
                    return;
                }
                // `dsh` 的授权请求只带 `toolCallId`，工具名与参数在先到的 `tool_call` 通知里：从会话里已有的工具调用补全。
                if perm.title.is_empty()
                    && perm.toolName.is_empty()
                    && let Some(tool) = self
                        .sessions
                        .lock()
                        .get(&perm.sessionId)
                        .and_then(|state| state.findTool(&perm.toolCallId).cloned())
                {
                    perm.toolName = tool.name;
                    perm.title = tool.title;
                    perm.kind = tool.kind;
                    perm.args = tool.args;
                    perm.diffs = tool.diffs;
                }
                perm.tainted |= self.sessionTainted(&perm.sessionId);
                if self.sessions.lock().get(&perm.sessionId).is_some_and(|s| s.fixed() == Some(Confirm::Letter)) {
                    perm.options.retain(|o| matches!(o.kind.as_str(), "allow_once" | "reject_once"));
                }
                let isDsh = self.vendor.id() == AcpVendorId::Dsh;
                self.pendingPermissions.lock().insert(
                    requestId.clone(),
                    PendingPermission {
                        request: perm.clone(),
                        rpcId: id,
                        conn: conn.clone(),
                        shown: !isDsh,
                    },
                );
                let sessionId = perm.sessionId.clone();
                if isDsh {
                    self.showPermissionSoon(requestId);
                } else {
                    self.broadcast(AcpStreamEvent::PermissionRequested { permission: perm });
                }
                self.noteActivity(&sessionId);
            }
            "_x.ai/ask_user_question" | "_x.ai/exit_plan_mode" if grok => {
                let plan = method == "_x.ai/exit_plan_mode";
                let Some((request, question)) = grok::question(Uuid::new_v4().to_string(), params, plan) else {
                    let _ = conn.respondError(id, -32602, "Grok Build 的提问格式无效");
                    return;
                };
                self.ask(conn, request, ElicitReply::Grok(id, question));
            }
            "elicitation/create" | "session/elicit" if self.features.elicit => {
                if params.get("mode").and_then(Value::as_str).is_some_and(|mode| mode != "form") {
                    let _ = conn.respondError(id, -32602, "Coda 只支持表单提问");
                    return;
                }
                let Some(elicit) = parseElicitRequest(Uuid::new_v4().to_string(), params) else {
                    let _ = conn.respondResult(id, json!({ "action": "cancel" }));
                    return;
                };
                self.ask(conn, elicit, ElicitReply::Rpc(id));
            }
            _ => {
                let _ = conn.respondError(id, -32601, "未实现的客户端方法");
                self.missing(conn, "clientRequest");
            }
        }
    }

    fn ask(self: &Arc<Self>, conn: &Arc<AcpConnection>, elicit: AcpElicitRequest, reply: ElicitReply) {
        let sessionId = elicit.sessionId.clone();
        self.pendingElicitations.lock().insert(
            elicit.requestId.clone(),
            PendingElicit { request: elicit.clone(), reply, conn: conn.clone() },
        );
        self.broadcast(AcpStreamEvent::ElicitRequested { elicit });
        self.noteActivity(&sessionId);
    }

    /// 回合外 agy 发来卡片：同样算它自己接着在做事。
    fn noteActivity(self: &Arc<Self>, sessionId: &str) {
        let settle = self.sessions.lock().get_mut(sessionId).is_some_and(SessionState::noteActivity);
        self.syncBackground(sessionId);
        if settle {
            self.spawnSettle(sessionId.to_owned());
        }
    }

    fn bufferEarlyUpdate(
        &self,
        conn: &Arc<AcpConnection>,
        sessionId: &str,
        kind: &str,
        update: &serde_json::Map<String, Value>,
    ) {
        if !matches!(
            kind,
            "config_option_update"
                | "current_mode_update"
                | "available_commands_update"
                | "usage_update"
                | "plan"
                | "plan_update"
                | "plan_removed"
                | "session_info_update"
                | "model_auto_switched"
        ) {
            return;
        }
        let connPtr = Arc::as_ptr(conn) as usize;
        let mut early = self.earlyUpdates.lock();
        let creating = self.creatingConns.lock();
        if creating.get(&connPtr).copied().unwrap_or(0) == 0 {
            return;
        }
        drop(creating);

        let now = Instant::now();
        early.retain(|_, item| now.saturating_duration_since(item.updatedAt) < earlyUpdateTtl);
        if !early.contains_key(sessionId)
            && early.len() >= maxEarlyUpdates
            && let Some(oldestKey) = early
                .iter()
                .min_by_key(|(_, item)| item.updatedAt)
                .map(|(k, _)| k.clone())
        {
            early.remove(&oldestKey);
        }
        let entry = early
            .entry(sessionId.to_owned())
            .or_insert_with(|| EarlySessionUpdates::new(connPtr));
        entry.connPtr = connPtr;
        entry.updatedAt = now;
        entry.record(kind, update);
    }

    fn handleSessionUpdate(self: &Arc<Self>, conn: &Arc<AcpConnection>, params: &Value) {
        let Some(obj) = params.as_object() else {
            return;
        };
        let Some(sessionId) = obj.get("sessionId").and_then(Value::as_str) else {
            return;
        };
        let Some(update) = obj.get("update").and_then(Value::as_object) else {
            return;
        };
        let Some(kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
            return;
        };

        if kind == "model_auto_switched" && self.vendor.id() != AcpVendorId::Grok {
            return;
        }
        // 只读历史探测期间的回放通知只记是否读到实际内容，不写入内存会话表，也不向外广播。
        {
            let mut probing = self.probingSessions.lock();
            if let Some(entry) = probing.get_mut(sessionId) {
                if isReadableHistoryUpdate(kind, update) {
                    entry.sawHistory = true;
                }
                return;
            }
        }

        let order = self.liveOrder.lock();
        let (broadcastEvents, settle, modelPending) = {
            let mut guard = self.sessions.lock();
            let Some(state) = guard.get_mut(sessionId) else {
                // 不为未知或已关闭会话创建条目，仅在连接还有在途创建时暂存配置。
                self.bufferEarlyUpdate(conn, sessionId, kind, update);
                return;
            };
            // 同名会话可能已交给新进程。只看连接身份，不能按 loaded 过滤载入中的回放。
            if !state.boundTo(conn) {
                return;
            }
            let (events, settle) = state.applyUpdate(kind, update);
            (events, settle, state.modelPending && kind == "config_option_update")
        };
        for event in broadcastEvents {
            self.broadcast(event);
        }
        drop(order);
        if kind == "session_info_update" && conn.grokCatalog.get().is_some()
            && let Some(models) = self.vendor.grokModels()
        {
            let row = self.sessions.lock().get(sessionId).filter(|s| s.boundTo(conn) && !s.replaying).map(SessionState::summary);
            if let Some(row) = row && let Err(error) = models.remember(row, None, false) {
                tracing::warn!(code = ?error.code, "更新 Grok Build 会话标题失败");
            }
        }
        if modelPending {
            let (hub, conn, id) = (self.clone(), conn.clone(), sessionId.to_owned());
            tokio::spawn(async move { hub.alignModel(&conn, &id).await });
        }
        self.syncBackground(sessionId);
        if settle {
            self.spawnSettle(sessionId.to_owned());
        }
    }
}

/// 进程没了，回合只能算失败。
fn exitedTurn(message: &str) -> TurnEnd {
    TurnEnd::Failed { message: message.to_owned(), code: Some("ACP_EXITED".to_owned()) }
}

/// 只带后台运行态的会话更新。
fn backgroundEvent(sessionId: String, active: bool) -> AcpStreamEvent {
    AcpStreamEvent::SessionUpdated {
        sessionId,
        title: None,
        configOptions: None,
        commands: None,
        running: None,
        usage: None,
        contextUsage: None,
        plan: None,
        focus: None,
        background: Some(active),
        router: None,
        browserSessionId: None,
    }
}

/// 探测失败类的错误码（找不到可执行文件、探测命令失败）：探测重新成功后清掉。
fn isProbeFailureCode(code: &str) -> bool {
    code.ends_with("_NOT_FOUND")
        || code.ends_with("_PROBE_FAILED")
        || matches!(code, "AGY_ACP_UNSUPPORTED" | "AGY_PATH_INVALID" | "GROK_PATH_INVALID" | "CLAUDE_PATH_INVALID")
}

/// 删除启动描述里列出的临时文件；已不存在或删除失败都不影响会话。
fn removeCleanupFiles(spec: &LaunchSpec) {
    for path in &spec.cleanup {
        let _ = std::fs::remove_file(path);
    }
}

fn workspaceKey(dir: &str) -> String {
    let canonical =
        coda_core::path::canonicalizePath(Path::new(dir)).unwrap_or_else(|_| PathBuf::from(dir));
    let text = canonical.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        text.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

/// 仅在本批列表内复用目录比较结果。完全相同的路径不触发文件系统查询。
fn directoryMatcher(target: &str) -> impl FnMut(&str) -> bool + '_ {
    let mut canonical = None;
    let mut matched = HashMap::new();
    move |cwd| {
        if cwd == target {
            return true;
        }
        if let Some(found) = matched.get(cwd) {
            return *found;
        }
        let targetKey = canonical.get_or_insert_with(|| workspaceKey(target));
        let found = workspaceKey(cwd) == *targetKey;
        matched.insert(cwd.to_owned(), found);
        found
    }
}

fn pathsEqual(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    workspaceKey(a) == workspaceKey(b)
}

fn mapDirError(err: crate::WorkspaceDirError) -> AcpError {
    match err {
        crate::WorkspaceDirError::NotAbsolute => AcpError::bad("PATH_INVALID", "工作区目录必须为绝对路径"),
        crate::WorkspaceDirError::WindowsPosixPath => {
            AcpError::bad("PATH_INVALID", "Windows 下请使用本机绝对路径或 WSL UNC 路径")
        }
        crate::WorkspaceDirError::NotFound => AcpError::notFound("PATH_NOT_FOUND", "工作区目录不存在"),
        crate::WorkspaceDirError::NotDirectory => {
            AcpError::bad("PATH_INVALID", "指定路径不是目录")
        }
    }
}

fn presetUnavailable() -> AcpError {
    AcpError::unavailable("ACP_CONFIG_FAILED", "模型路由插件没有连上 Coda，不能切换权限")
}

fn mapRpcError(code: &'static str, err: JsonRpcError) -> AcpError {
    if isAuthRequiredError(&err) {
        return AcpError::authRequired("请先登录当前内核");
    }
    if err.code == -32098 {
        return AcpError::timeout(err.message);
    }
    AcpError::badGateway(code, err.message)
}

fn loadSettings(harnessDir: &Path, prefix: &str) -> AcpSettings {
    AcpSettings::load(&harnessDir.join(format!("{prefix}Settings.json")))
}

fn saveSettings(harnessDir: &Path, prefix: &str, settings: &AcpSettings) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}Settings.json"));
    let tmp = harnessDir.join(format!("{prefix}Settings.{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("写入设置失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("保存设置失败：{e}")))?;
    Ok(())
}

fn loadHiddenSessions(harnessDir: &Path, prefix: &str) -> HashSet<String> {
    let path = harnessDir.join(format!("{prefix}HiddenSessions.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return HashSet::new();
    };
    serde_json::from_slice::<Vec<String>>(&bytes)
        .map(|list| list.into_iter().collect())
        .unwrap_or_default()
}

fn saveHiddenSessions(harnessDir: &Path, prefix: &str, set: &HashSet<String>) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}HiddenSessions.json"));
    let tmp = harnessDir.join(format!("{prefix}HiddenSessions.{}.tmp", Uuid::new_v4()));
    let mut list: Vec<&str> = set.iter().map(String::as_str).collect();
    list.sort_unstable();
    let bytes = serde_json::to_vec(&list)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("写入隐藏索引失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("保存隐藏索引失败：{e}")))?;
    Ok(())
}

fn loadSessionDirs(harnessDir: &Path, prefix: &str) -> HashMap<String, String> {
    let path = harnessDir.join(format!("{prefix}Sessions.json"));
    let Ok(bytes) = std::fs::read(path) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn saveSessionDirs(harnessDir: &Path, prefix: &str, map: &HashMap<String, String>) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("创建目录失败：{e}")))?;
    let path = harnessDir.join(format!("{prefix}Sessions.json"));
    let tmp = harnessDir.join(format!("{prefix}Sessions.{}.tmp", Uuid::new_v4()));
    let bytes = serde_json::to_vec(map)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("序列化失败：{e}")))?;
    std::fs::write(&tmp, bytes)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("写入索引失败：{e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| AcpError::unavailable("INDEX_WRITE_FAILED", format!("保存索引失败：{e}")))?;
    Ok(())
}

#[cfg(test)]
// 测试进度直接打到终端，不走诊断日志。
#[allow(clippy::disallowed_macros)]
mod tests {
    use super::*;
    use crate::acp::agy::AgyVendor;

    #[test]
    fn workspaceKeyNormalizesEquivalentDirs() {
        let base = std::env::temp_dir().join(format!("coda-acp-key-{}", Uuid::new_v4()));
        let dirA = base.join("ProjA");
        let dirB = base.join("ProjB");
        std::fs::create_dir_all(&dirA).expect("create dirA");
        std::fs::create_dir_all(&dirB).expect("create dirB");

        let aStr = dirA.to_string_lossy().into_owned();
        let aWithDot = dirA.join(".").to_string_lossy().into_owned();
        let bStr = dirB.to_string_lossy().into_owned();

        assert_eq!(workspaceKey(&aStr), workspaceKey(&aWithDot));
        assert!(pathsEqual(&aStr, &aWithDot));
        assert_ne!(workspaceKey(&aStr), workspaceKey(&bStr));
        assert!(!pathsEqual(&aStr, &bStr));

        #[cfg(windows)]
        {
            let upper = aStr.to_ascii_uppercase();
            let lower = aStr.to_ascii_lowercase();
            assert_eq!(workspaceKey(&upper), workspaceKey(&lower));
            assert!(pathsEqual(&upper, &lower));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn controlGuardTracksInFlightCount() {
        let base = std::env::temp_dir().join(format!("coda-acp-ctrl-{}", Uuid::new_v4()));
        let hub = AcpHub::new(base.clone(), "0.0.0-test", Arc::new(AgyVendor));
        assert_eq!(hub.conns.lock().controlUsers, 0);
        {
            hub.conns.lock().controlUsers += 1;
            let _g1 = ControlGuard::new(hub.clone());
            assert_eq!(hub.conns.lock().controlUsers, 1);
            {
                hub.conns.lock().controlUsers += 1;
                let _g2 = ControlGuard::new(hub.clone());
                assert_eq!(hub.conns.lock().controlUsers, 2);
            }
            assert_eq!(hub.conns.lock().controlUsers, 1);
        }
        assert_eq!(hub.conns.lock().controlUsers, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn connectingGuardCleansUpSlotAndNotifiesOnDrop() {
        let base = std::env::temp_dir().join(format!("coda-acp-slot-{}", Uuid::new_v4()));
        let hub = AcpHub::new(base.clone(), "0.0.0-test", Arc::new(AgyVendor));
        let (tx, rx) = watch::channel(false);
        let waiter = rx.clone();
        hub.conns
            .lock()
            .workspaces
            .insert("proj-a".to_owned(), ConnSlot::Connecting(rx.clone()));
        {
            let _guard = ConnectingGuard::new(hub.clone(), Some("proj-a".to_owned()), tx, rx);
            assert!(hub.conns.lock().workspaces.contains_key("proj-a"));
            assert!(!*waiter.borrow());
        }
        assert!(!hub.conns.lock().workspaces.contains_key("proj-a"));
        assert!(*waiter.borrow());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 实机验收（需本机已安装并登录官方 `agy`）：验证 `AcpHub` 按工程目录隔离 `agy acp` 进程，
    /// 不会跨工程串台 `Active Workspaces` / `AGENTS.md`，也不会混入宿主进程启动目录，并在建会话后退休控制连接。
    #[tokio::test]
    #[ignore]
    async fn realAgyIsolatesWorkspacesAcrossProjects() {
        let base = std::env::temp_dir().join(format!("coda-acp-e2e-{}", Uuid::new_v4()));
        let harnessDir = base.join("harnessData");
        let dirA = base.join("projA");
        let dirB = base.join("projB");
        std::fs::create_dir_all(&harnessDir).expect("create harnessDir");
        std::fs::create_dir_all(&dirA).expect("create dirA");
        std::fs::create_dir_all(&dirB).expect("create dirB");
        std::fs::write(dirA.join("AGENTS.md"), "MARKER_HUB_ONLY_A").expect("write A rules");
        std::fs::write(dirB.join("AGENTS.md"), "MARKER_HUB_ONLY_B").expect("write B rules");

        let hub = AcpHub::new(harnessDir, "0.0.0-test", Arc::new(AgyVendor));
        let status = hub.status(true).await;
        assert!(status.available, "本机需安装官方 agy");
        assert_eq!(status.authState, AcpAuthState::Authenticated, "本机 agy 需已登录");

        let mut stream = hub.openStream();
        let sessA = hub
            .createSession(AcpCreateSessionRequest {
                directory: dirA.to_string_lossy().into_owned(),
                scope: SessionScope::default(),
            })
            .await
            .expect("create session A");
        let sessB = hub
            .createSession(AcpCreateSessionRequest {
                directory: dirB.to_string_lossy().into_owned(),
                scope: SessionScope::default(),
            })
            .await
            .expect("create session B");

        {
            let pool = hub.conns.lock();
            assert_eq!(pool.workspaces.len(), 2, "两个工程应各自拥有独立 agy acp 进程");
            assert!(pool.control.is_none(), "工程连接就绪后应退休控制连接");
        }

        hub.promptSession(
            &sessB.sessionId,
            AcpPromptRequest {
                promptId: None,
                text: "List every path in Active Workspaces and any MARKER_HUB_* strings in your rules. Reply in 1 line, no tool calls.".to_owned(),
                attachments: Vec::new(),
                ..Default::default()
            },
        )
        .await
        .expect("prompt session B");

        let mut reply = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let line = tokio::time::timeout_at(deadline, stream.lines.recv())
                .await
                .expect("等待 agy 回复超时")
                .expect("事件流意外关闭");
            let event: Value = serde_json::from_slice(&line).expect("解析事件");
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            let sid = event.get("sessionId").and_then(Value::as_str).unwrap_or("");
            if sid != sessB.sessionId {
                continue;
            }
            match kind {
                "acp.turn.text" => {
                    if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                        reply.push_str(delta);
                    }
                }
                "acp.turn.done" => break,
                "acp.turn.error" => {
                    let message = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    panic!("session B 返回错误：{message}");
                }
                _ => {}
            }
        }
        eprintln!("session B reply: {reply}");

        assert!(reply.contains("projB"), "应包含当前工程 projB：{reply}");
        assert!(
            reply.contains("MARKER_HUB_ONLY_B"),
            "应包含当前工程规则 MARKER_HUB_ONLY_B：{reply}"
        );
        assert!(
            !reply.contains("projA") && !reply.contains("MARKER_HUB_ONLY_A"),
            "不得混入其他工程 projA 或其规则：{reply}"
        );
        if let Ok(hostCwd) = std::env::current_dir() {
            let hostNorm = coda_core::path::canonicalizePath(&hostCwd).unwrap_or(hostCwd);
            let dirBNorm = coda_core::path::canonicalizePath(&dirB).unwrap_or_else(|_| dirB.clone());
            if !dirBNorm.starts_with(&hostNorm) {
                let hostLower = hostNorm.to_string_lossy().to_ascii_lowercase();
                let hostSlash = hostLower.replace('\\', "/");
                let replyLower = reply.to_ascii_lowercase();
                let replySlash = replyLower.replace('\\', "/");
                assert!(
                    !replyLower.contains(&hostLower) && !replySlash.contains(&hostSlash),
                    "不得混入宿主启动目录：{reply}"
                );
            }
        }

        let _ = hub
            .closeSession(AcpCloseSessionRequest {
                sessionId: sessA.sessionId,
            })
            .await;
        let _ = hub
            .closeSession(AcpCloseSessionRequest {
                sessionId: sessB.sessionId,
            })
            .await;
        hub.shutdown().await;
        assert!(!hub.conns.lock().hasAlive(), "shutdown 后应无残留连接");
        let _ = std::fs::remove_dir_all(&base);
    }
}
