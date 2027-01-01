//! 应用级 `CodexHub`：托管本机官方 `codex app-server --stdio` 的双通道连接池（`Native` 原生账号/配置通道与
//! `Coda` 本机模型桥通道），管理延迟草稿、历史回放、实时流式输出与 Steering、权限/提问挂起回执、账号额度、
//! 工具包注入与单条多路复用 NDJSON 事件流；对外全部类型与 `AcpHub` 保持逐字段一致。

mod actions;
mod agents;
mod items;

use agents::{AgentThread, updatePolicy};
use super::binary::{
    CodexProbe, buildCodaLaunchSpec, buildNativeLaunchSpec, probeCodex, resolveCodexBinary,
};
use super::host::{CodexCodaCatalog, CodexModelHost};
use super::catalog;
use super::mapper::{
    Asking, CodexApprovalKind, CodexSkill, NativeModelEntry, allowSearchOption, askPreset, assistantText,
    buildApprovalReply, buildConfigOptions, buildMcpServersConfig, buildRouterStatus,
    buildUserInputReply, capToolOutput, codexAuthMethods, codexFeatures, decodeModelValue,
    defaultEffortForModel, nativePreset, effortChoicesForModel, fullAccessPreset, heldPreset, isCodaRoute, readOnlyPreset,
    isValidPreset, mapItemToToolCall, normalizeEffortForCodex, parseAccountInfo, serverLabel, standing,
    parseApprovalRequest, parseModelList, parsePlanUpdate, parseRateLimitsQuota, parseSkills, presetLevel, stepPreset,
    parseUserInputRequest, pickDefaultModel, pickDefaultModelForLane,
    applyApprovalPolicy, attachedFile, attachedMaterial, goalNotice, guardEvent, guardNotice, hookNotice, isMcpApproval, readableError, lastStop, replayAgents, replayTurns,
    ThreadUsage, historyTitle, messageTitle, skillInputs, threadName, threadTitle, threadUsage, turnFailure, unixSecToRfc3339, utf16Len,
};
use crate::acp::{
    AcpError, InjectOptions, LetterGuard, McpInjector,
    hub::maxWarmSessions,
    api::{
        AcpAgentCapabilities, AcpAuthRequest, AcpAuthResponse, AcpAuthState,
        AcpCloseSessionRequest, AcpConfigOption, AcpContextUsage, AcpCreateSessionRequest,
        AcpElicitReplyRequest, AcpElicitRequest, AcpGoal, AcpListSessionsRequest, AcpListSessionsResponse,
        AcpMessage, AcpMessageAttachment, AcpMessagePart, AcpNotice, AcpNoticeKind, AcpOpenSessionRequest,
        AcpPermissionReplyRequest, AcpPermissionRequest, AcpPlanEntry, AcpPromptAttachment,
        AcpPromptCapabilities, AcpPromptRequest, AcpPromptResponse, AcpRetry, AcpSessionDetail,
        AcpSessionSummary, AcpSetConfigRequest, AcpSetConfigResponse, AcpSettings,
        AcpSettingsUpdateRequest, AcpStatusResponse, AcpStreamEvent, AcpTask, AcpTierInfo, AcpToolCall,
        AcpUsage,
    },
    hub::{AcpPulsePendingItem, AcpPulseRunningSession, AcpPulseSnapshot, SessionLoadLocks},
    protocol::{AcpConnection, InboundMessage, JsonRpcError},
    stream::{AcpEventStream, EventStreams},
    vendor::{AcpVendorId, VendorFeatures, clientName},
};
use crate::parts::{QuestionMeta, collaborationOption, ensureAssistantMessage};
use crate::quota::AccountQuota;
use crate::scope::{AccessLevel, AskHold, Confirm, KernelSurface, SessionScope, StepAccess, elsewhere};
use crate::steps::StepSessions;
use crate::{WorkspaceDirError, validateCodingDirectory};
use coda_core::modelId::splitModelId;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const initTimeout: Duration = Duration::from_secs(20);
const rpcTimeout: Duration = Duration::from_secs(30);
/// 刚接下的回合还没真正开始时，Codex 会拒绝中断：在这段时间里隔一会儿再试。
const interruptPatience: Duration = Duration::from_secs(5);
const interruptGap: Duration = Duration::from_millis(100);
const preparing: &str = "Codex 还在准备这一回合，请稍后再停";
/// 只读子会话用的权限档名称，只写在载入线程的参数里，不进主人的配置文件。
const stepProfile: &str = "codaStep";
const usageCacheTtl: Duration = Duration::from_secs(30);
const maxFileAttachmentBytes: u64 = 512 * 1024;
const maxImageAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const controlKey: &str = "__control__";
const settingsFileName: &str = "codexSettings.json";
const hiddenFileName: &str = "codexHiddenSessions.json";

/// 原生通道通过浏览器 MCP 提供委派指引，保留线程原有的开发者指令。
const nativeBrowserDelegation: &str = "Use coda-browser for web pages. Reserve cua_repl for desktop apps. For multi-step browsing delegate once via spawn_agent only if permitted with the same model and fresh context. Pass goal, URL and session ID. Operators use coda-browser primitives only, never delegate and return verified findings and session ID. Otherwise use primitives directly.";

const codaBrowserDelegation: &str = r#"Use coda-browser for web pages. Reserve cua_repl for desktop apps. For multi-step goals call browser once with action="task", task and url or browserSessionId. The controller opens the page. Reuse the session. No subdelegation. Use primitives for single steps or MODEL_UNAVAILABLE. Stop on needsHuman. Verify partial results."#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Lane {
    Native,
    Coda,
}

#[derive(Clone)]
struct PoolEntry {
    conn: Arc<AcpConnection>,
    ticket: Option<String>,
    lane: Lane,
    /// 启动时写进模型目录的 Coda 模型；没有用目录时为空。
    models: Arc<HashSet<String>>,
}

// 初始化期间尚未入池，取消启动的 Future 也要释放进程与模型桥登记。
struct Connecting<'a> {
    hub: &'a CodexHub,
    ticket: Option<&'a str>,
    conn: Option<Arc<AcpConnection>>,
}

impl Drop for Connecting<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if let Some(ticket) = self.ticket
                && let Some(host) = self.hub.modelHost.lock().clone()
            {
                host.revoke(ticket);
            }
            self.hub.stopConnection(conn);
        }
    }
}

/// 登记一个正在接回的线程；会话就位后调用 [`Self::finish`] 处理期间到的通知，中途失败时自动撤销。
struct Opening<'a> {
    hub: &'a Arc<CodexHub>,
    threadId: String,
}

impl<'a> Opening<'a> {
    fn start(hub: &'a Arc<CodexHub>, threadId: &str) -> Self {
        hub.opening.lock().insert(threadId.to_owned(), Vec::new());
        Self { hub, threadId: threadId.to_owned() }
    }

    fn finish(self) {
        let held = self.hub.opening.lock().remove(&self.threadId).unwrap_or_default();
        let conn = self.hub.sessions.lock().values().find(|s| s.threadId.as_ref() == Some(&self.threadId)).and_then(|s| s.conn.clone());
        if let Some(conn) = conn {
            for (method, params) in held {
                self.hub.onThreadEvent(&conn, &method, &params);
            }
        }
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.hub.opening.lock().remove(&self.threadId);
    }
}

struct PendingApproval {
    request: AcpPermissionRequest,
    /// 提出请求的线程：主会话或子代理。
    threadId: String,
    asker: Asker,
}

/// 谁在等答复。
enum Asker {
    Codex { kind: CodexApprovalKind, rpcId: Value, conn: Arc<AcpConnection> },
    /// 模型桥要代搜；没答复就丢掉等于没同意。
    Search(oneshot::Sender<bool>),
}

impl Asker {
    fn answer(self, optionId: Option<&str>, cancelled: bool) -> Result<(), JsonRpcError> {
        match self {
            Self::Codex { kind, rpcId, conn } => conn.respondResult(rpcId, buildApprovalReply(&kind, optionId, cancelled)),
            Self::Search(reply) => {
                let _ = reply.send(!cancelled && optionId == Some(allowSearchOption));
                Ok(())
            }
        }
    }
}

enum ElicitReplyKind {
    UserInput(Vec<QuestionMeta>),
    McpForm,
}

struct PendingElicit {
    request: AcpElicitRequest,
    threadId: String,
    kind: ElicitReplyKind,
    rpcId: Value,
    conn: Arc<AcpConnection>,
}

#[derive(Clone)]
struct CodexMeta {
    evidence: crate::compatibility::Evidence,
    binaryPath: Option<PathBuf>,
    binaryVersion: Option<String>,
    agentName: Option<String>,
    agentVersion: Option<String>,
    nativeAuthenticated: bool,
    supportsPlan: bool,
    nativeProviderId: String,
    nativeProviderLabel: String,
    knownProviders: Vec<String>,
    configDefaultModel: Option<String>,
    tier: Option<AcpTierInfo>,
    authMethod: Option<String>,
    nativeModels: Vec<NativeModelEntry>,
    codaCatalog: CodexCodaCatalog,
    lastError: Option<String>,
    lastErrorCode: Option<String>,
}

impl Default for CodexMeta {
    fn default() -> Self {
        Self {
            evidence: Default::default(),
            binaryPath: None,
            binaryVersion: None,
            agentName: Some("Codex".to_owned()),
            agentVersion: None,
            nativeAuthenticated: false,
            supportsPlan: false,
            nativeProviderId: "openai".to_owned(),
            nativeProviderLabel: "Codex".to_owned(),
            knownProviders: vec!["openai".to_owned(), "coda".to_owned()],
            configDefaultModel: None,
            tier: None,
            authMethod: None,
            nativeModels: Vec::new(),
            codaCatalog: CodexCodaCatalog::default(),
            lastError: None,
            lastErrorCode: None,
        }
    }
}

struct SessionState {
    sessionId: String,
    /// 真实 Codex 线程 ID；延迟草稿在发出首条消息前为 `None`。
    threadId: Option<String>,
    directory: String,
    /// 属于 Harness 还是 Science，决定注入的工具包、权限与事件去向。
    scope: SessionScope,
    title: String,
    /// 草稿被主人改过名，线程建立时写给 Codex。
    named: bool,
    running: bool,
    /// `thread/start` / `thread/resume` / `turn/start` 正在发起期间的并发互斥标记。
    starting: bool,
    activeTurnId: Option<String>,
    /// 最近一个回合，结束后也留着：晚到的子代理按它认主。
    lastTurnId: Option<String>,
    /// 被主人停止的回合，它名下晚到的子代理一露面就停。
    stoppedTurn: Option<String>,
    goal: Option<AcpGoal>,
    /// 子代理与转到后台的命令，先到的在前。
    tasks: Vec<AcpTask>,
    /// 子代理即使已经交回结果，仍可能被主会话再次唤醒。
    agents: HashMap<String, AgentThread>,
    /// 子代理正在改的文件，授权卡用它显示改动。
    agentEdits: HashMap<String, AcpToolCall>,
    /// 还没结束的命令 → 启动后是否已经过了一轮模型请求。
    commands: HashMap<String, bool>,
    /// 已经告诉页面的「后台仍在执行」。
    background: bool,
    retry: Option<AcpRetry>,
    startedAtMs: Option<i64>,
    lane: Option<Lane>,
    conn: Option<Arc<AcpConnection>>,
    modelValue: String,
    /// 只在给内核发新回合时固定，追加消息与 CLI 自主续轮沿用。
    turnBrowserModel: Option<String>,
    browserMixedSources: bool,
    effortValue: String,
    preset: String,
    /// 最近一个回合开始时的权限。回合中途改了权限，它也还按这个跑完。
    turnPreset: String,
    /// 正在处理远端来信或其他会话的消息，权限锁在较低的一档。
    held: Option<AskHold>,
    skills: Arc<[CodexSkill]>,
    /// 未切换过的默认会话不覆盖 CLI 原有模式配置。
    collaborationMode: Option<&'static str>,
    messages: Vec<AcpMessage>,
    /// 本回合已通过流式增量写入过的条目 ID（防止 `item/completed` 重复补写）。
    streamedTextItems: HashSet<String>,
    streamedReasoningItems: HashSet<String>,
    /// 回合期间收到 `error` 通知时暂存文案，由随后的 `turn/completed(failed)` 统一广播。
    pendingTurnError: Option<String>,
    planDraft: Option<items::PlanDraft>,
    /// 审查结论。Codex 随后会发一条相同的正文，没等到就在回合结束时补上。
    verdict: Option<String>,
    /// 自动审核拦下的操作，按审核编号。
    denied: HashMap<String, Value>,
    warned: HashSet<String>,
    heldNotices: Vec<AcpNotice>,
    /// 运行中追加、Codex 还没取走的消息。
    steers: Vec<String>,
    /// 线程从头到尾的累计用量，以及本回合开始前的累计。
    spent: Option<AcpUsage>,
    spentBefore: Option<AcpUsage>,
    /// 最近一个回合的用量。
    usage: Option<AcpUsage>,
    contextUsage: Option<AcpContextUsage>,
    plan: Vec<AcpPlanEntry>,
    focus: Option<String>,
    stopReason: Option<String>,
    writerBusy: bool,
    toolsFull: bool,
    toolkitGrant: Option<String>,
    /// 随授权签发的工具包条目，令牌只在内存。
    toolkits: Vec<Value>,
    /// 太久没用，已在内核里卸下：内容与授权都留着，再用时由 [`CodexHub::bindThread`] 接回。
    parked: bool,
    touched: Instant,
    /// 收到过远端来信，或收下过读过不可信内容的会话的消息：之后的授权卡按读过不可信内容处理。
    tainted: bool,
    browserSessionId: Option<String>,
    updatedAt: String,
}

impl SessionState {
    /// 刚建立、还没有任何内容的会话。
    fn new(sessionId: String, directory: String, scope: SessionScope, preset: String) -> Self {
        Self {
            sessionId,
            threadId: None,
            directory,
            scope,
            title: String::new(),
            named: false,
            running: false,
            starting: false,
            activeTurnId: None,
            lastTurnId: None,
            stoppedTurn: None,
            goal: None,
            tasks: Vec::new(),
            agents: HashMap::new(),
            agentEdits: HashMap::new(),
            commands: HashMap::new(),
            background: false,
            retry: None,
            startedAtMs: None,
            lane: None,
            conn: None,
            modelValue: String::new(),
            turnBrowserModel: None,
            browserMixedSources: false,
            effortValue: String::new(),
            turnPreset: preset.clone(),
            preset,
            held: None,
            skills: Arc::default(),
            collaborationMode: None,
            messages: Vec::new(),
            streamedTextItems: HashSet::new(),
            streamedReasoningItems: HashSet::new(),
            pendingTurnError: None,
            planDraft: None,
            verdict: None,
            denied: HashMap::new(),
            warned: HashSet::new(),
            heldNotices: Vec::new(),
            steers: Vec::new(),
            spent: None,
            spentBefore: None,
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            stopReason: None,
            writerBusy: false,
            toolsFull: false,
            toolkitGrant: None,
            toolkits: Vec::new(),
            parked: false,
            touched: Instant::now(),
            tainted: false,
            browserSessionId: None,
            updatedAt: unixSecToRfc3339(nowSecs()),
        }
    }

    fn goalActive(&self) -> bool {
        self.goal.as_ref().is_some_and(|goal| goal.status == "active")
    }

    /// 还有活动没停下，这时不能锁定或恢复权限。有目标时 Codex 回合结束后还会自己接着做，子代理也还会来要授权。
    fn working(&self) -> bool {
        self.running || self.starting || self.goalActive() || self.agentsOpen()
    }

    /// 还没处理完的那次锁定。
    fn engaged(&self) -> Option<&AskHold> {
        AskHold::engaged(self.held.as_ref(), self.working())
    }

    /// 重新载入后要沿用的权限预设；完全访问不沿用。
    fn keptPreset(&self) -> Option<String> {
        let preset = self.held.as_ref().map_or(&self.preset, |hold| &hold.previous);
        (preset != fullAccessPreset).then(|| preset.clone())
    }

    /// 没有任何正在进行的事，可以先从内核里卸下。
    fn settled(&self) -> bool {
        let busy = self.running || self.starting || self.inBackground() || self.goalActive() || !self.commands.is_empty();
        !busy && self.held.is_none() && self.browserSessionId.is_none()
    }

    /// MCP 授权由主线程和后台子代理共用，无法识别延迟到下一回合的旧调用。
    /// 同一授权用过不同来源后不再隐式委派，保留单步浏览和主人指定的控制器。
    fn bindBrowserModel(&mut self, value: &str) {
        fn provider(id: &str) -> Option<&str> {
            id.strip_prefix("custom:")?.split(':').next()
        }
        let model = super::mapper::codaModelId(value);
        if self.lane == Some(Lane::Coda) {
            self.browserMixedSources |= model.is_none() || self.turnBrowserModel.as_deref()
                .is_some_and(|old| provider(old) != model.as_deref().and_then(provider));
        }
        self.turnBrowserModel = model;
    }

    /// 准备开始一个新回合。
    fn resetTurn(&mut self) {
        self.turnPreset.clone_from(&self.preset);
        self.stopReason = None;
        self.pendingTurnError = None;
        self.stoppedTurn = None;
        self.verdict = None;
        self.planDraft = None;
        self.usage = None;
        self.spentBefore.clone_from(&self.spent);
        self.streamedTextItems.clear();
        self.streamedReasoningItems.clear();
    }

    /// Codex 只报线程累计，减去回合开始前的累计才是这一轮的；不知道开始前是多少时，按最近一次请求倒推。
    fn countUsage(&mut self, found: ThreadUsage) -> Option<AcpUsage> {
        if self.running {
            let known = self.spentBefore.take().filter(|before| before.totalTokens <= found.total.totalTokens);
            let before = known.unwrap_or_else(|| found.total.since(&found.last));
            self.usage = Some(found.total.since(&before));
            self.spentBefore = Some(before);
        }
        self.spent = Some(found.total);
        if found.context.is_some() {
            self.contextUsage = found.context;
        }
        self.usage.clone().filter(|_| self.running)
    }

    fn buildConfigOptions(&self, meta: &CodexMeta) -> Vec<AcpConfigOption> {
        let mut options = buildConfigOptions(
            &meta.nativeModels,
            meta.nativeAuthenticated,
            &meta.nativeProviderLabel,
            &meta.codaCatalog,
            &self.modelValue,
            &self.effortValue,
            &self.preset,
        );
        if meta.supportsPlan || self.collaborationMode == Some("plan") {
            options.push(collaborationOption(self.collaborationMode));
        }
        options
    }

    fn toDetail(&self, meta: &CodexMeta, hasModelHost: bool, pendingPerms: Vec<AcpPermissionRequest>, pendingElicits: Vec<AcpElicitRequest>) -> AcpSessionDetail {
        AcpSessionDetail {
            compatibility: self.conn.as_ref().filter(|conn| !conn.isClosed()).map(|conn| conn.support.report()),
            sessionId: self.sessionId.clone(),
            directory: self.directory.clone(),
            title: self.title.clone(),
            running: self.running,
            background: self.inBackground(),
            configOptions: self.buildConfigOptions(meta),
            commands: self.skills.iter().map(|s| s.command.clone()).collect(),
            tier: meta.tier.clone(),
            messages: self.messages.clone(),
            pendingPermissions: pendingPerms,
            pendingElicitations: pendingElicits,
            usage: self.usage.clone(),
            contextUsage: self.contextUsage.clone(),
            plan: self.plan.clone(),
            focus: self.focus.clone(),
            stopReason: self.stopReason.clone(),
            codexWriterBusy: self.writerBusy.then_some(true),
            router: Some(buildRouterStatus(&meta.codaCatalog, hasModelHost)),
            browserSessionId: self.browserSessionId.clone(),
            live: None,
            tasks: self.tasks.clone(),
            goal: self.goal.clone(),
            retry: self.retry.clone(),
            codaToolsFull: (self.scope == SessionScope::default()).then_some(self.toolsFull),
            step: self.scope.step,
        }
    }
}

pub struct CodexHub {
    pub projectHistory: std::sync::OnceLock<Arc<crate::history::ProjectHistory>>,
    harnessDir: PathBuf,
    clientVersion: String,
    botLane: Option<Lane>,
    previewExit: Mutex<Option<tokio::task::JoinHandle<()>>>,
    settings: Mutex<AcpSettings>,
    meta: Mutex<CodexMeta>,
    conns: Mutex<HashMap<(Lane, String), PoolEntry>>,
    connectLock: tokio::sync::Mutex<()>,
    probeLock: tokio::sync::Mutex<()>,
    connEpoch: AtomicU64,
    sessions: Mutex<HashMap<String, SessionState>>,
    sessionLoadLocks: SessionLoadLocks,
    /// 真实 Codex `threadId` → 前端持有的 `sessionId`（延迟草稿发出首条后建立映射）。
    threadToSession: Mutex<HashMap<String, String>>,
    /// 主人给过「本会话允许」的线程，Codex 之后不再为同样的操作来问。移除会话后线程可能还在内核里，所以应用运行期间一直记着。
    standing: Mutex<HashSet<String>>,
    hiddenSessions: Mutex<HashSet<String>>,
    /// 工作流代开的子会话。还没开始的记草稿编号，之后换成线程 ID。
    steps: StepSessions,
    pendingPermissions: Mutex<HashMap<String, PendingApproval>>,
    pendingElicitations: Mutex<HashMap<String, PendingElicit>>,
    /// 正在接回的线程：接回的回执之后立即到的用量与目标先记在这里，会话就位后再处理。
    opening: Mutex<HashMap<String, Vec<(String, Value)>>>,
    streams: EventStreams,
    /// 各会话最近一轮的失败原因，新回合开始时清除。失败只经事件流通知，后来才读取会话的一端从这里补看。
    turnErrors: Mutex<HashMap<String, String>>,
    usageCache: Mutex<Option<(Instant, AccountQuota)>>,
    injector: Mutex<Option<Arc<dyn McpInjector>>>,
    modelHost: Mutex<Option<Arc<dyn CodexModelHost>>>,
}

impl CodexHub {
    pub fn new(harnessDir: PathBuf, clientVersion: impl Into<String>) -> Arc<Self> {
        Self::build(harnessDir, clientVersion.into(), None, None)
    }

    /// Bot 在发送前已经确定通道，单轮中枢不读取 Harness 设置或启动另一侧进程。
    pub fn forBot(root: PathBuf, version: &str, bridge: Option<Arc<dyn CodexModelHost>>) -> Arc<Self> {
        let lane = if bridge.is_some() { Lane::Coda } else { Lane::Native };
        Self::build(root, version.into(), Some(lane), bridge)
    }

    fn build(
        harnessDir: PathBuf,
        clientVersion: String,
        botLane: Option<Lane>,
        bridge: Option<Arc<dyn CodexModelHost>>,
    ) -> Arc<Self> {
        let (settings, hiddenSessions) = if botLane.is_some() {
            (AcpSettings { browserToolkit: false, ..Default::default() }, HashSet::new())
        } else {
            // 上次运行留下的模型目录：这时还没有 Codex 进程在用。
            let _ = std::fs::remove_dir_all(harnessDir.join(catalog::dirName));
            (AcpSettings::load(&harnessDir.join(settingsFileName)), loadHiddenSessions(&harnessDir))
        };
        let steps = StepSessions::load(&harnessDir, AcpVendorId::Codex.filePrefix());
        Arc::new(Self {
            projectHistory: Default::default(),
            harnessDir,
            clientVersion,
            botLane,
            previewExit: Mutex::new(None),
            settings: Mutex::new(settings),
            meta: Mutex::new(CodexMeta::default()),
            conns: Mutex::new(HashMap::new()),
            connectLock: tokio::sync::Mutex::new(()),
            probeLock: tokio::sync::Mutex::new(()),
            connEpoch: AtomicU64::new(0),
            sessions: Mutex::new(HashMap::new()),
            sessionLoadLocks: SessionLoadLocks::default(),
            threadToSession: Mutex::new(HashMap::new()),
            standing: Mutex::default(),
            hiddenSessions: Mutex::new(hiddenSessions),
            steps,
            pendingPermissions: Mutex::new(HashMap::new()),
            pendingElicitations: Mutex::new(HashMap::new()),
            opening: Mutex::new(HashMap::new()),
            turnErrors: Mutex::new(HashMap::new()),
            streams: EventStreams::default(),
            usageCache: Mutex::new(None),
            injector: Mutex::new(None),
            modelHost: Mutex::new(bridge),
        })
    }

    pub fn setMcpInjector(self: &Arc<Self>, injector: Arc<dyn McpInjector>) {
        let weak = Arc::downgrade(self);
        injector.setBrowserSink(Arc::new(move |grantId, browserSessionId| {
            if let Some(hub) = weak.upgrade() {
                hub.onBrowserActivity(grantId, browserSessionId);
            }
        }));
        *self.injector.lock() = Some(injector);
    }

    /// 按登录与实际模型目录预检单聊。Harness 的回放菜单可能附带已经下线的旧值。
    pub fn botInputCapabilities(&self, value: &str) -> Option<(bool, bool)> {
        let (route, id) = decodeModelValue(value)?;
        let meta = self.meta.lock();
        if isCodaRoute(&route) {
            return meta.codaCatalog.find(&route, &id).map(|m| (m.vision, false));
        }
        if route != super::mapper::codexOwnRouteId || !meta.nativeAuthenticated {
            return None;
        }
        meta.nativeModels.iter().find(|m| m.model == id && m.listed && !m.hidden)
            .map(|m| (m.vision, m.audio))
    }

    /// Codex 一次返回全部模型的档位，菜单切换模型不必为每个选项再启动进程。
    pub fn botEfforts(&self, value: &str) -> Vec<crate::acp::api::AcpConfigChoice> {
        let meta = self.meta.lock();
        effortChoicesForModel(&meta.nativeModels, &meta.codaCatalog, value)
    }

    /// 延迟草稿在首次 prompt 后才有可恢复的原生线程 ID。
    pub fn nativeThreadId(&self, session: &str) -> Option<String> {
        self.sessions.lock().get(session)?.threadId.clone()
    }

    pub fn setModelHost(self: &Arc<Self>, host: Arc<dyn CodexModelHost>) {
        let weak = Arc::downgrade(self);
        host.onRetry(Arc::new(move |threadId, retry| {
            if let Some(hub) = weak.upgrade() {
                hub.onBridgeRetry(threadId, retry);
            }
        }));
        let weak = Arc::downgrade(self);
        host.onSearch(Arc::new(move |threadId, query| {
            let hub = weak.upgrade();
            Box::pin(async move {
                match hub {
                    Some(hub) => hub.allowSearch(&threadId, query).await,
                    None => Err("Codex 已停止".to_owned()),
                }
            })
        }));
        *self.modelHost.lock() = Some(host);
    }

    fn hasModelHost(&self) -> bool {
        self.modelHost.lock().is_some()
    }

    /// 菜单中下一轮的选择不能改变正在运行的浏览器任务的模型来源。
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
        if state.scope != SessionScope::default() || state.working() || state.held.is_some() {
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请在空闲的主会话中调整 Coda 工具授权"));
        }
        state.toolsFull = full;
        drop(sessions);
        self.broadcast(AcpStreamEvent::ToolAccess { sessionId: sessionId.to_owned(), full });
        Ok(())
    }

    pub fn browserModel(&self, grantId: &str) -> Option<String> {
        let sessions = self.sessions.lock();
        let session = sessions.values().find(|s| s.toolkitGrant.as_deref() == Some(grantId))?;
        if !session.running || session.lane != Some(Lane::Coda) || session.browserMixedSources {
            return None;
        }
        session.turnBrowserModel.clone()
    }

    fn onBrowserActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let next = browserSessionId.filter(|s| !s.trim().is_empty());
        let updated = {
            let mut map = self.sessions.lock();
            map.values_mut()
                .find(|s| s.toolkitGrant.as_deref() == Some(grantId))
                .and_then(|s| {
                    if s.browserSessionId == next {
                        None
                    } else {
                        s.browserSessionId = next.clone();
                        Some(s.sessionId.clone())
                    }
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
                browserSessionId: Some(next.unwrap_or_default()),
            });
        }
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

    pub fn openStream(&self) -> AcpEventStream {
        let status = self.buildStatus(self.hasAnyAlive());
        self.streams.openPage(Some(AcpStreamEvent::Status { status }))
    }

    pub fn openSessionStream(&self, sessionId: &str) -> AcpEventStream {
        self.streams.openSession(sessionId)
    }

    pub fn closeStream(self: &Arc<Self>, streamId: &str) {
        self.streams.close(streamId);
        if !self.streams.hasPage() && self.sessions.lock().values().any(|s| s.goalActive()) {
            let hub = self.clone();
            tokio::spawn(async move {
                if !hub.streams.hasPage() {
                    hub.pauseUnattendedGoals().await;
                }
            });
        }
    }

    /// 常规线程由 Codex 读取自身配置。只读工作流使用独立的受限线程。
    fn initialPreset(&self, scope: SessionScope) -> String {
        scope.fixed(None).map_or(nativePreset, heldPreset).to_owned()
    }

    /// 不列进左栏的会话：主人移除的、Science 的，和工作流代开的。
    fn unlisted(&self) -> HashSet<String> {
        let mut ids = self.hiddenSessions.lock().clone();
        ids.extend(self.steps.ids());
        ids
    }

    /// Harness 与 Science 共用 Codex 自己的历史：Science 的线程不列进 Harness 左栏；Harness 打开的重新列出。
    fn listInHarness(&self, ids: &[&str], listed: bool) {
        let snapshot = {
            let mut hidden = self.hiddenSessions.lock();
            let mut changed = false;
            for id in ids {
                changed |= if listed { hidden.remove(*id) } else { hidden.insert((*id).to_owned()) };
            }
            changed.then(|| hidden.clone())
        };
        if let Some(hidden) = snapshot {
            let _ = saveHiddenSessions(&self.harnessDir, &hidden);
        }
    }

    async fn pauseUnattendedGoals(&self) {
        let ids: Vec<_> = self.sessions.lock().values().filter(|s| s.goalActive())
            .map(|s| s.sessionId.clone()).collect();
        for sid in ids {
            let _ = self.pauseGoal(&sid, "automatic").await;
        }
    }

    fn hasAnyAlive(&self) -> bool {
        self.conns.lock().values().any(|e| !e.conn.isClosed())
    }

    fn buildStatus(&self, connected: bool) -> AcpStatusResponse {
        let settings = self.settings.lock().clone();
        let meta = self.meta.lock().clone();
        let compatibility = meta.evidence.report(AcpVendorId::Codex, meta.binaryVersion.as_deref(), connected);
        let features = crate::compatibility::restrict(codexFeatures(), &compatibility);
        let available = meta.binaryPath.is_some() && compatibility.level != "blocked";
        let hasCodaModels = !meta.codaCatalog.models.is_empty();
        // 只要 Codex 自身已登录（或使用免 OpenAI 认证的自定义配置），或本机已有可用 Coda 模型，即可进入对话态。
        let authState = if !available {
            AcpAuthState::Unknown
        } else if meta.nativeAuthenticated || hasCodaModels {
            AcpAuthState::Authenticated
        } else if connected {
            AcpAuthState::AuthRequired
        } else {
            AcpAuthState::Unknown
        };
        let binaryPathStr = meta
            .binaryPath
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        AcpStatusResponse {
            vendor: AcpVendorId::Codex.asStr().to_owned(),
            vendorFeatures: features,
            compatibility,
            available,
            binaryPath: binaryPathStr,
            binaryVersion: meta.binaryVersion.clone(),
            versionCheck: None,
            agyPath: None,
            agyVersion: None,
            agentName: meta.agentName,
            agentVersion: meta.agentVersion.or(meta.binaryVersion),
            launchArgs: vec!["app-server".to_owned(), "--stdio".to_owned()],
            connected,
            authState,
            authMethods: codexAuthMethods(),
            tier: meta.tier,
            error: meta.lastError,
            errorCode: meta.lastErrorCode,
            sandbox: false,
            remoteToolkit: settings.remoteToolkit,
            workspaceToolkit: settings.workspaceToolkit,
            browserToolkit: settings.browserToolkit,
            memoryToolkit: settings.memoryToolkit,
            sessionToolkit: settings.sessionToolkit,
            fullAccess: false,
            configuredPath: settings.path,
            preset: (!settings.preset.is_empty()).then_some(settings.preset),
            promptCapabilities: AcpPromptCapabilities {
                image: true,
                audio: meta.nativeModels.iter().any(|m| m.audio),
                audioModels: meta.nativeModels.iter().filter(|m| m.audio)
                    .map(|m| super::mapper::encodeModelValue("codex", &m.model)).collect(),
                embeddedContext: true,
            },
            capabilities: AcpAgentCapabilities {
                grokCodaModels: false,
                fork: features.fork,
                additionalDirectories: false,
                logout: meta.nativeAuthenticated,
                autoReview: false,
            },
        }
    }

    async fn probeBinary(&self) -> Result<CodexProbe, AcpError> {
        let _guard = self.probeLock.lock().await;
        let configured = self.settings.lock().path.clone();
        let result = tokio::task::spawn_blocking(move || {
            let binary = resolveCodexBinary(&configured)?;
            probeCodex(&binary)
        })
        .await
        .map_err(|_| AcpError::unavailable("CODEX_PROBE_FAILED", "探测 codex 任务被中断"))?;

        let mut meta = self.meta.lock();
        match result {
            Ok(probe) => {
                meta.binaryPath = Some(probe.binary.clone());
                meta.binaryVersion = Some(probe.version.clone());
                meta.lastError = None;
                meta.lastErrorCode = None;
                Ok(probe)
            }
            Err(err) => {
                meta.binaryPath = None;
                meta.binaryVersion = None;
                meta.lastError = Some(err.message.clone());
                meta.lastErrorCode = err.code.map(str::to_owned);
                Err(err)
            }
        }
    }

    async fn refreshCodaCatalog(&self, directory: &str) -> CodexCodaCatalog {
        let host = self.modelHost.lock().clone();
        let Some(host) = host else {
            return CodexCodaCatalog::default();
        };
        let cat = host.catalog(directory.to_owned()).await;
        self.meta.lock().codaCatalog = cat.clone();
        cat
    }

    async fn ensureConnection(
        self: &Arc<Self>,
        lane: Lane,
        directory: Option<&str>,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        let (conn, _) = self.ensureConnectionInner(lane, directory).await?;
        Ok(conn)
    }

    async fn ensureConnectionInner(
        self: &Arc<Self>,
        lane: Lane,
        directory: Option<&str>,
    ) -> Result<(Arc<AcpConnection>, bool), AcpError> {
        if self.botLane.is_some_and(|expected| lane != expected) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "此单聊不能跨 Codex 通道"));
        }
        let key = directory.map(workspaceKey).unwrap_or_else(|| controlKey.to_owned());

        // 原生无目录调用优先复用已有活跃工程连接，避免多起控制进程。
        let existing = || {
            let map = self.conns.lock();
            let entry = if lane == Lane::Native && directory.is_none() {
                map.values().find(|e| e.lane == Lane::Native && !e.conn.isClosed())
            } else {
                map.get(&(lane, key.clone())).filter(|e| !e.conn.isClosed())
            };
            entry.map(|e| e.conn.clone())
        };
        if let Some(conn) = existing() {
            return Ok((conn, false));
        }
        let _guard = self.connectLock.lock().await;
        if let Some(conn) = existing() {
            return Ok((conn, false));
        }

        let epoch = self.connEpoch.load(Ordering::Acquire);
        let probe = self.probeBinary().await?;
        crate::manifest::require(AcpVendorId::Codex, &probe.version)?;
        let mut models = Arc::default();
        let spec = match lane {
            Lane::Native => buildNativeLaunchSpec(&probe.binary)?,
            Lane::Coda => {
                let dir = directory.ok_or_else(|| {
                    AcpError::bad("PATH_INVALID", "使用 Coda 模型需要有效的工程目录")
                })?;
                let host = self.modelHost.lock().clone().ok_or_else(|| {
                    AcpError::unavailable("CODEX_BRIDGE_UNAVAILABLE", "当前环境不能使用 Coda 模型")
                })?;
                let ticket = host.register(dir.to_owned()).await.map_err(|msg| {
                    AcpError::unavailable("CODEX_BRIDGE_UNAVAILABLE", msg)
                })?;
                self.meta.lock().codaCatalog = ticket.catalog.clone();
                let (used, home, listed) = (probe.clone(), self.harnessDir.clone(), ticket.catalog.clone());
                let tools = self.botLane.is_none();
                let args = tokio::task::spawn_blocking(move || catalog::launchArgs(&used, &home, &listed, tools))
                    .await
                    .unwrap_or_default();
                if !args.is_empty() {
                    models = Arc::new(ticket.catalog.models.iter().map(|model| model.id.clone()).collect());
                }
                match buildCodaLaunchSpec(&probe.binary, &ticket, args) {
                    Ok(spec) => spec,
                    Err(err) => {
                        host.revoke(&ticket.id);
                        return Err(err);
                    }
                }
            }
        };

        let cwdPath = directory.map(Path::new);
        let (conn, inboundRx) = crate::manifest::require(AcpVendorId::Codex, &probe.version)
            .and_then(|()| {
                AcpConnection::spawn(&spec, cwdPath, AcpVendorId::Codex, &probe.version, None)
                    .map_err(|err| AcpError::unavailable("CODEX_SPAWN_FAILED", format!("启动 codex app-server 失败：{err}")))
            })
            .inspect_err(|_| {
                if let Some(ticket) = &spec.ticket
                    && let Some(host) = self.modelHost.lock().clone()
                {
                    host.revoke(ticket);
                }
            })?;

        let mut connecting = Connecting {
            hub: self,
            ticket: spec.ticket.as_deref(),
            conn: Some(conn.clone()),
        };
        let hubRef = self.clone();
        let connRef = conn.clone();
        let ticketRef = spec.ticket.clone();
        let keyRef = key.clone();
        tokio::spawn(async move {
            hubRef
                .runInboundLoop(connRef, lane, keyRef, ticketRef, inboundRx)
                .await;
        });

        // 执行 Codex `initialize` + `initialized` 握手（clientInfo 如实申报产品名）。
        let initVal = conn
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": clientName(),
                        "version": self.clientVersion,
                    },
                    "capabilities": {
                        "experimentalApi": true,
                    }
                }),
                Some(initTimeout),
            )
            .await
            .map_err(|err| mapRpcError("CODEX_INIT_FAILED", err))?;
        if !initVal.is_object() {
            self.meta.lock().evidence.rejected(&probe.version);
            return Err(AcpError::badGateway("CODEX_INIT_FAILED", "Codex 握手结果无效"));
        }
        conn.notify("initialized", json!({}))
            .map_err(|err| mapRpcError("CODEX_INIT_FAILED", err))?;

        if let Some(ua) = initVal["userAgent"].as_str() {
            tracing::debug!(lane = ?lane, userAgent = %ua, "codex app-server 已握手");
        }

        // 若握手期间发生过停服或配置重置，直接丢弃该进程，防止僵尸进程入池。
        if self.connEpoch.load(Ordering::Acquire) != epoch {
            return Err(AcpError::unavailable("ACP_DISCONNECTED", "连接已重置，请重试"));
        }

        // 工程原生连接就绪后，退休闲置控制连接。
        let retiredCtrl = if lane == Lane::Native && directory.is_some() {
            self.conns.lock().remove(&(Lane::Native, controlKey.to_owned()))
        } else {
            None
        };
        self.conns.lock().insert(
            (lane, key),
            PoolEntry {
                conn: conn.clone(),
                ticket: spec.ticket.clone(),
                lane,
                models,
            },
        );
        self.meta.lock().evidence.connected(&conn);
        connecting.conn = None;
        if let Some(ctrl) = retiredCtrl {
            self.stopConnection(ctrl.conn);
        }

        if lane == Lane::Native {
            self.refreshNativeMetadata(&conn).await;
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status { status });
        Ok((conn, true))
    }

    /// 取得能跑这个模型的连接。模型是进程启动后才加进账号的，就换一个新进程，会话随后在上面接回；
    /// 有别的会话正在用时先不换，按后备参数跑。
    async fn modelConnection(
        self: &Arc<Self>,
        sessionId: &str,
        lane: Lane,
        directory: &str,
        modelId: &str,
    ) -> Result<Arc<AcpConnection>, AcpError> {
        if lane == Lane::Coda {
            // 换过默认分组的旧编号不在进程的目录里，裸模型 ID 在就够了：Codex 按最长前缀取模型参数，换进程也不会更全。
            let bare = if modelId.starts_with("custom:") { modelId } else { splitModelId(modelId).0 };
            let key = (lane, workspaceKey(directory));
            let stale = {
                let mut conns = self.conns.lock();
                let entry = conns.get(&key).filter(|entry| !entry.models.is_empty() && !entry.models.contains(modelId) && !entry.models.contains(bare));
                let busy = entry.is_some_and(|entry| {
                    self.sessions.lock().values().any(|sess| {
                        // 别的会话正在启动，可能还没记下连接。
                        let starting = sess.starting && sess.sessionId != sessionId && workspaceKey(&sess.directory) == key.1;
                        let bound = sess.conn.as_ref().is_some_and(|conn| Arc::ptr_eq(conn, &entry.conn));
                        starting || bound && (sess.running || sess.goalActive() || sess.inBackground())
                    })
                });
                if entry.is_some() && !busy { conns.remove(&key) } else { None }
            };
            // 旧进程放开写锁以后，新进程才接得回会话。
            if let Some(exit) = stale.and_then(|entry| self.stopConnection(entry.conn)) {
                let _ = exit.await;
            }
        }
        self.ensureConnection(lane, Some(directory)).await
    }

    fn broadcastAllSessionConfigs(&self) {
        let meta = self.meta.lock().clone();
        let router = buildRouterStatus(&meta.codaCatalog, self.hasModelHost());
        let updates: Vec<(String, Vec<AcpConfigOption>)> = {
            let sessions = self.sessions.lock();
            sessions
                .iter()
                .map(|(sid, s)| (sid.clone(), s.buildConfigOptions(&meta)))
                .collect()
        };
        for (sessionId, configOptions) in updates {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                title: None,
                configOptions: Some(configOptions),
                commands: None,
                running: None,
                usage: None,
                contextUsage: None,
                plan: None,
                focus: None,
                background: None,
                router: Some(router.clone()),
                browserSessionId: None,
            });
        }
    }

    async fn planSupport(conn: &AcpConnection) -> Option<bool> {
        let resp = conn.request("collaborationMode/list", json!({}), Some(rpcTimeout)).await.ok()?;
        Some(resp["data"].as_array().is_some_and(|list| {
            ["default", "plan"]
                .iter()
                .all(|mode| list.iter().any(|m| m["mode"] == *mode))
        }))
    }

    async fn refreshNativeMetadata(&self, conn: &Arc<AcpConnection>) {
        // 只读 RPC 并行。旧 CLI 不支持实验性模式查询时仍可正常对话。
        let (account, config, models, modes) = tokio::join!(
            conn.request("account/read", json!({}), Some(rpcTimeout)),
            conn.request("config/read", json!({}), Some(rpcTimeout)),
            conn.request("model/list", json!({ "limit": 100 }), Some(rpcTimeout)),
            Self::planSupport(conn),
        );
        let pool = self.conns.lock();
        if conn.isClosed() || !pool.values().any(|e| Arc::ptr_eq(&e.conn, conn)) {
            return;
        }
        let mut meta = self.meta.lock();
        drop(pool);
        if let Some(supported) = modes {
            meta.supportsPlan = supported;
        }
        if let Ok(acc) = account {
            let (authed, tier, authMethod) = parseAccountInfo(&acc);
            meta.nativeAuthenticated = authed;
            meta.tier = tier;
            meta.authMethod = authMethod;
        }

        // 配置与目录共同确定实际模型，只刷新其中一项会把自定义模型换成内置默认值。
        if (models.is_ok() && config.is_ok()) || meta.nativeModels.is_empty() {
            let config = config
                .as_ref()
                .map(|cfg| &cfg["config"])
                .unwrap_or(&Value::Null);
            meta.nativeModels = parseModelList(models.as_ref().unwrap_or(&Value::Null), config);
        }
        if let Ok(cfg) = config {
            let config = &cfg["config"];
            if let Some(mp) = config["model_provider"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                meta.nativeProviderId = mp.to_owned();
                meta.nativeProviderLabel = if mp == "openai" {
                    "Codex".to_owned()
                } else {
                    format!("Codex · {mp}")
                };
            }
            meta.configDefaultModel = config["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut providers = vec![meta.nativeProviderId.clone(), "openai".to_owned(), "coda".to_owned()];
            if let Some(obj) = config["model_providers"].as_object() {
                for k in obj.keys() {
                    if !providers.contains(k) {
                        providers.push(k.clone());
                    }
                }
            }
            providers.sort();
            providers.dedup();
            meta.knownProviders = providers;
        }
    }

    async fn refreshNative(self: &Arc<Self>, directory: Option<&str>) -> Result<(), AcpError> {
        let (conn, justCreated) = self.ensureConnectionInner(Lane::Native, directory).await?;
        if !justCreated {
            self.refreshNativeMetadata(&conn).await;
        }
        Ok(())
    }

    pub async fn status(self: &Arc<Self>, probeConnect: bool) -> AcpStatusResponse {
        if !probeConnect {
            let _ = self.probeBinary().await;
            return self.buildStatus(self.hasAnyAlive());
        }
        let (_, native) = tokio::join!(self.refreshCodaCatalog(""), self.refreshNative(None));
        // 启动或握手没成功时把原因写进状态，界面据此提示（探测成功会先清掉旧错误）。
        if let Err(err) = &native {
            let mut meta = self.meta.lock();
            meta.lastError = Some(err.message.clone());
            meta.lastErrorCode = err.code.map(str::to_owned);
        }
        let status = self.buildStatus(self.hasAnyAlive());
        if native.is_ok() {
            self.broadcast(AcpStreamEvent::Status { status: status.clone() });
        }
        status
    }

    pub async fn updateSettings(
        self: &Arc<Self>,
        patch: AcpSettingsUpdateRequest,
    ) -> Result<AcpStatusResponse, AcpError> {
        let restart = {
            let mut cur = self.settings.lock();
            let before = cur.clone();
            if let Some(path) = patch.path {
                cur.path = path.trim().to_owned();
            }
            if let Some(preset) = patch.preset {
                let p = preset.trim();
                if p.is_empty() || (isValidPreset(p) && p != fullAccessPreset) {
                    cur.preset = p.to_owned();
                }
            }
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
            if let Some(sessionToolkit) = patch.sessionToolkit {
                cur.sessionToolkit = sessionToolkit;
            }
            if *cur != before {
                saveSettings(&self.harnessDir, &cur)?;
            }
            cur.path != before.path
        };

        if restart {
            self.disconnectAll().await;
            let _ = self.probeBinary().await;
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        Ok(status)
    }

    pub async fn authenticate(
        self: &Arc<Self>,
        req: AcpAuthRequest,
    ) -> Result<AcpAuthResponse, AcpError> {
        let methodId = req.methodId.trim();
        let loginParam = match methodId {
            "chatgpt" => json!({ "type": "chatgpt" }),
            "chatgptDeviceCode" => json!({ "type": "chatgptDeviceCode" }),
            _ => {
                return Err(AcpError::bad(
                    "ACP_AUTH_METHOD_UNSUPPORTED",
                    format!("Codex 不支持认证方式：{methodId}"),
                ));
            }
        };
        let conn = self.ensureConnection(Lane::Native, None).await?;
        let res = conn
            .request("account/login/start", loginParam, Some(rpcTimeout))
            .await
            .map_err(|err| mapRpcError("ACP_AUTH_FAILED", err))?;

        let authUrl = res["authUrl"].as_str().map(str::to_owned);
        let userCode = res["userCode"].as_str().map(str::to_owned);
        let verificationUrl = res["verificationUrl"].as_str().map(str::to_owned);

        let status = self.buildStatus(true);
        Ok(AcpAuthResponse {
            ok: status.authState == AcpAuthState::Authenticated && authUrl.is_none() && userCode.is_none(),
            status,
            authUrl,
            userCode,
            verificationUrl,
        })
    }

    pub async fn logout(self: &Arc<Self>) -> Result<AcpStatusResponse, AcpError> {
        let conn = self.ensureConnection(Lane::Native, None).await?;
        conn.request("account/logout", json!({}), Some(rpcTimeout))
            .await
            .map_err(|err| mapRpcError("ACP_LOGOUT_FAILED", err))?;
        *self.usageCache.lock() = None;
        self.refreshNativeMetadata(&conn).await;
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status {
            status: status.clone(),
        });
        self.broadcastAllSessionConfigs();
        Ok(status)
    }

    pub async fn usage(self: &Arc<Self>, force: bool) -> Result<AccountQuota, AcpError> {
        if !self.features().usage {
            return Err(AcpError::unsupported("当前 Codex 版本不支持额度查询"));
        }
        if !force
            && let Some((at, quota)) = self.usageCache.lock().clone()
            && at.elapsed() < usageCacheTtl
        {
            let mut cached = quota;
            cached.cached = true;
            return Ok(cached);
        }
        let conn = self.ensureConnection(Lane::Native, None).await?;
        if !conn.support.allows("usage") {
            return Err(AcpError::unsupported("当前 Codex 版本不支持额度查询"));
        }
        let (authed, tier, authMethod) = {
            let meta = self.meta.lock();
            (
                meta.nativeAuthenticated,
                meta.tier.as_ref().map(|t| t.name.clone()),
                meta.authMethod.clone(),
            )
        };
        if !authed {
            return Err(AcpError::authRequired(
                "尚未登录 Codex / ChatGPT 账号，请先完成后查看额度",
            ));
        }
        let resp = conn
            .request("account/rateLimits/read", json!({}), Some(rpcTimeout))
            .await
            .inspect_err(|err| {
                if err.code == -32601 {
                    *self.usageCache.lock() = None;
                    self.missing(&conn, "usage");
                }
            })
            .map_err(|err| mapRpcError("ACP_USAGE_FAILED", err))?;
        let quota = parseRateLimitsQuota(&resp, tier, authMethod);
        *self.usageCache.lock() = Some((Instant::now(), quota.clone()));
        Ok(quota)
    }

    pub(crate) fn movedDirectory(&self, threadId: &str, directory: &str) -> Option<String> {
        self.projectHistory.get()?.moved("codex", threadId, directory)
    }

    pub fn projectBusy(&self, directory: &str) -> bool {
        self.sessions.lock().values().any(|s| s.directory == directory && !s.scope.isScience()
            && (s.starting || s.running || s.inBackground() || s.goalActive()))
    }

    fn nativeOwner(&self, item: &Value, id: &str, directory: &str) -> String {
        let Some(history) = self.projectHistory.get() else { return directory.to_owned() };
        let time = crate::acp::timestamp::parseTimestampValue(&item["createdAt"])
            .or_else(|| crate::acp::timestamp::parseTimestampValue(&item["updatedAt"]));
        history.native("codex", id, directory, time)
    }

    pub async fn listSessions(
        self: &Arc<Self>,
        req: AcpListSessionsRequest,
    ) -> Result<AcpListSessionsResponse, AcpError> {
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();
        // `thread/list` 按 `cwd` 过滤，任一原生进程都能列任意工程：复用已有连接，不为每个工程各起一个常驻进程。
        let conn = self.ensureConnection(Lane::Native, None).await?;
        let providers = self.meta.lock().knownProviders.clone();
        let limit = req.limit.unwrap_or(100).clamp(1, 200);

        let params = json!({
            "cwd": dirStr,
            "archived": false,
            "modelProviders": providers,
            "limit": limit.saturating_add(20),
            "sortKey": "updated_at",
        });
        let mut listRes = match conn.request("thread/list", params.clone(), Some(rpcTimeout)).await {
            Ok(v) => v,
            // 复用的控制连接可能在工程连接就绪时被退休、请求途中断开：换到当前存活的原生连接再列一次
            Err(_) if conn.isClosed() => self
                .ensureConnection(Lane::Native, None)
                .await?
                .request("thread/list", params.clone(), Some(rpcTimeout))
                .await
                .map_err(|err| mapRpcError("ACP_LIST_FAILED", err))?,
            Err(err) => return Err(mapRpcError("ACP_LIST_FAILED", err)),
        };

        // 只合并旧目录在搬家前的线程。旧目录复用后可能有多页更新的无关线程。
        let mut more = listRes["nextCursor"].is_string();
        if let Some(history) = self.projectHistory.get() {
            for from in history.previous(&dirStr).into_iter().skip(1) {
                let mut query = params.clone();
                query["cwd"] = json!(from);
                let mut cursors = HashSet::new();
                let mut count = 0;
                loop {
                    let Ok(page) = conn.request("thread/list", query.clone(), Some(rpcTimeout)).await else {
                        tracing::warn!("Codex 原目录暂时无法列出会话，保留已读取的历史");
                        break;
                    };
                    for row in page["data"].as_array().into_iter().flatten() {
                        if row["cwd"].as_str().is_some_and(|cwd| pathsEqual(cwd, &from)) && !row["parentThreadId"].is_string() && !row["agentRole"].is_string()
                            && let Some(id) = row["id"].as_str()
                            && self.nativeOwner(row, id, &from) == dirStr
                            && let Some(data) = listRes["data"].as_array_mut()
                        {
                            data.push(row.clone());
                            count += 1;
                        }
                    }
                    let Some(cursor) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else { break };
                    if count > limit || !cursors.insert(cursor.to_owned()) || cursors.len() > 100 {
                        more = true;
                        break;
                    }
                    query["cursor"] = json!(cursor);
                }
            }
        }
        let hidden = self.unlisted();
        let aliases = self.threadToSession.lock().clone();
        // 列表只快照当前工程的可读摘要，避免复制其他工程、完整回放、工具输出与图片。
        let mut byId: HashMap<String, AcpSessionSummary> = self
            .sessions
            .lock()
            .values()
            .filter(|s| {
                (s.running || !s.messages.is_empty())
                    && !s.scope.isScience()
                    && pathsEqual(&s.directory, &dirStr)
                    && s.threadId.as_ref().is_none_or(|id| self.movedDirectory(id, &s.directory).is_none_or(|dir| dir == dirStr))
                    && !hidden.contains(&s.sessionId)
                    && !s.threadId.as_ref().is_some_and(|id| hidden.contains(id))
            })
            .map(|s| {
                let summary = AcpSessionSummary {
                    sessionId: s.sessionId.clone(),
                    cwd: s.directory.clone(),
                    title: s.title.clone(),
                    updatedAt: s.updatedAt.clone(),
                    running: s.running,
                    background: s.inBackground(),
                };
                (s.sessionId.clone(), summary)
            })
            .collect();
        for item in listRes["data"].as_array().into_iter().flatten() {
            let Some(threadId) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            // 跳过子代理线程（有 parentThreadId 或 agentRole）。
            if item["parentThreadId"].is_string() || item["agentRole"].is_string() {
                continue;
            }
            let sessionId = aliases
                .get(threadId)
                .cloned()
                .unwrap_or_else(|| threadId.to_owned());
            if hidden.contains(&sessionId) || hidden.contains(threadId) {
                continue;
            }
            let cwd = item["cwd"].as_str().unwrap_or(&dirStr);
            if !pathsEqual(&self.nativeOwner(item, threadId, cwd), &dirStr) { continue; }
            if let Some(history) = self.projectHistory.get() {
                history.observe("codex", threadId, &dirStr);
            }
            let active = byId.get(&sessionId);
            let title = threadTitle(item, active.map(|s| s.title.as_str()));
            // 过滤无可读内容的空线程（仍在运行或内存已有消息的除外）。
            if title.is_none() && active.is_none() && item["preview"].as_str().is_none_or(|s| s.trim().is_empty()) {
                continue;
            }
            let updatedAt = item["updatedAt"]
                .as_i64()
                .map(unixSecToRfc3339)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| active.map(|s| s.updatedAt.clone()).unwrap_or_default());
            let (running, background) = active.map(|s| (s.running, s.background)).unwrap_or_default();
            byId.insert(
                sessionId.clone(),
                AcpSessionSummary {
                    sessionId,
                    cwd: dirStr.clone(),
                    title: title.unwrap_or_default(),
                    updatedAt,
                    running,
                    background,
                },
            );
        }

        let mut sessions: Vec<AcpSessionSummary> = byId.into_values().collect();
        for session in &mut sessions {
            if session.title.is_empty() {
                session.title = "Codex 会话".to_owned();
            }
        }
        sessions.sort_unstable_by(|a, b| {
            b.updatedAt.cmp(&a.updatedAt).then_with(|| a.sessionId.cmp(&b.sessionId))
        });
        let hasMore = sessions.len() > limit || more;
        sessions.truncate(limit);

        Ok(AcpListSessionsResponse { sessions, hasMore })
    }

    async fn sessionSource(
        self: &Arc<Self>,
        directory: &str,
    ) -> Result<(CodexCodaCatalog, Arc<AcpConnection>), AcpError> {
        if let Some(lane) = self.botLane {
            // 桥接进程注册时已取得目录，不再先启动原生进程、再取第二份目录。
            let conn = self.ensureConnection(lane, Some(directory)).await?;
            return Ok((self.meta.lock().codaCatalog.clone(), conn));
        }
        let (catalog, conn) = tokio::join!(
            self.refreshCodaCatalog(directory),
            self.ensureConnection(Lane::Native, Some(directory)),
        );
        Ok((catalog, conn?))
    }

    async fn sessionSkills(&self, conn: &AcpConnection, directory: &str) -> Arc<[CodexSkill]> {
        if self.botLane.is_some() {
            return Arc::default();
        }
        loadSkills(conn, directory, false).await
    }

    pub async fn createSession(
        self: &Arc<Self>,
        req: AcpCreateSessionRequest,
        _desktopDraft: bool,
    ) -> Result<AcpSessionDetail, AcpError> {
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();

        let (codaCatalog, conn) = self.sessionSource(&dirStr).await?;
        let skills = self.sessionSkills(&conn, &dirStr).await;

        let meta = self.meta.lock().clone();
        let defaultModel = pickDefaultModel(
            &meta.nativeModels,
            meta.nativeAuthenticated,
            &codaCatalog,
            meta.configDefaultModel.as_deref(),
        );
        let defaultEffort = defaultEffortForModel(&meta.nativeModels, &codaCatalog, &defaultModel)
            .unwrap_or_default();
        let scope = req.scope;
        let preset = self.initialPreset(scope);

        // 延迟草稿：尚未发送首条消息前不调 `thread/start`，避免在 `~/.codex/sessions` 留下空线程，
        // 同时允许用户在发送前自由切换 Coda 模型与 Codex 原生模型。
        let sessionId = format!("draft-{}", Uuid::new_v4().simple());
        let state = SessionState {
            modelValue: defaultModel,
            effortValue: defaultEffort,
            skills,
            ..SessionState::new(sessionId.clone(), dirStr, scope, preset)
        };

        if let Some(access) = scope.step {
            self.steps.add(&sessionId, access)?;
        }
        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.streams.setScope(&sessionId, scope);
        self.sessions.lock().insert(sessionId, state);
        Ok(detail)
    }

    pub async fn openSession(
        self: &Arc<Self>,
        req: AcpOpenSessionRequest,
    ) -> Result<AcpSessionDetail, AcpError> {
        let sessionId = req.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "无效的会话 ID"));
        }
        let canonical = validateCodingDirectory(&req.directory).map_err(mapDirError)?;
        let dirStr = canonical.to_string_lossy().into_owned();
        let scope = req.scope;
        // Science 只记线程 ID。线程若还挂在本次启动时新建的草稿会话下，沿用那个会话，不重复续接。
        let live = scope
            .isScience()
            .then(|| self.resolveSessionId(sessionId))
            .flatten()
            .filter(|id| self.sessions.lock().contains_key(id));
        let sessionId = live.as_deref().unwrap_or(sessionId);

        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let scope = scope.restored(self.stepAccess(sessionId))?;
        // Science 会话换了权限：活跃线程当场切换预设，其余情况在下面续接时带上。
        let known = self
            .sessions
            .lock()
            .get(sessionId)
            .map(|s| (s.scope, s.running || s.starting));
        match known {
            Some((current, _)) if !current.sameSession(scope) => return Err(elsewhere()),
            Some((current, false)) if current != scope => {
                let preset = self.initialPreset(scope);
                self.syncPreset(sessionId, &preset, preset == askPreset).await?;
                if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                    sess.scope = scope;
                    sess.preset = preset;
                }
            }
            _ => {}
        }
        // 活跃会话只在生成详情时复制一次消息，断连会话只取真实线程 ID。
        let threadId = {
            let mut sessions = self.sessions.lock();
            if let Some(existing) = sessions.get_mut(sessionId) {
                let moved = existing.threadId.as_deref().filter(|_| !scope.isScience())
                    .and_then(|id| self.movedDirectory(id, &existing.directory));
                if !pathsEqual(moved.as_deref().unwrap_or(&existing.directory), &dirStr) {
                    return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
                }
                if moved.is_some() && (existing.running || existing.starting || existing.inBackground() || existing.goalActive()) {
                    return Err(AcpError::conflict("ACP_TURN_RUNNING", "请先等待原目录的会话结束"));
                }
                existing.touched = Instant::now();
                if moved.is_none() && (existing.threadId.is_none()
                    || existing.parked
                    || existing.conn.as_ref().is_some_and(|c| !c.isClosed()))
                {
                    let meta = self.meta.lock().clone();
                    let (perms, elicits) = self.pendingForSession(sessionId);
                    return Ok(existing.toDetail(&meta, self.hasModelHost(), perms, elicits));
                }
                existing.threadId.clone().unwrap_or_else(|| sessionId.to_owned())
            } else {
                sessionId.to_owned()
            }
        };

        let (codaCatalog, source) = self.sessionSource(&dirStr).await?;
        // 先确认所属工程和通道。只有 Harness 的历史面板需要回放消息。
        let readRes = source
            .request(
                "thread/read",
                json!({ "threadId": threadId, "includeTurns": false }),
                Some(rpcTimeout),
            )
            .await
            .map_err(|err| mapRpcError("ACP_OPEN_FAILED", err))?;

        let thread = &readRes["thread"];
        let matchesWorkspace = |item: &Value| item["id"] == threadId && item["cwd"].as_str().is_some_and(|cwd| {
            if !scope.isScience() {
                let target = self.nativeOwner(item, &threadId, cwd);
                if target != cwd { return target == dirStr; }
            }
            pathsEqual(cwd, &dirStr)
                || validateCodingDirectory(cwd).is_ok_and(|dir| dir == canonical)
        });
        if !matchesWorkspace(thread) {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
        }
        let modelProvider = thread["modelProvider"].as_str().unwrap_or("openai");
        let threadModel = thread["model"].as_str().unwrap_or("");
        let lane = if modelProvider == "coda" {
            Lane::Coda
        } else {
            Lane::Native
        };

        let targetConn = self.ensureConnection(lane, Some(&dirStr)).await?;
        let tainted = self.sessionTainted(sessionId);
        let (grantId, mcpServers) = self.issueToolkits(&dirStr, scope, tainted, lane);
        // 开着的会话因内核进程退出或换新而重新载入：用它自己的权限，不套用之后在别的会话里选的。
        let (kept, held) = {
            let sessions = self.sessions.lock();
            let own = sessions.get(sessionId).filter(|_| scope.fixed(None).is_none());
            (own.and_then(SessionState::keptPreset), own.and_then(|sess| sess.held.clone()))
        };
        let mut preset = kept.unwrap_or_else(|| self.initialPreset(scope));
        // 权限已经为其他会话的消息降下来、消息还没交进来：接着锁住，不能让它按原来的权限跑。
        let held = held.filter(|hold| hold.arriving && hold.confirm != Confirm::Letter);
        let held = held.map(|hold| AskHold { previous: preset.clone(), ..hold });
        if held.as_ref().is_some_and(|hold| !hold.confirm.accepts(
            (preset != nativePreset).then(|| presetLevel(&preset))
        )) {
            self.revokeGrant(grantId.as_deref());
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "内核重连后权限已变化，请重新投递"));
        }
        let resumeParams = self.threadParams(&targetConn, &dirStr, scope, &preset, &mcpServers).await;
        let mut resumeParams = resumeParams.inspect_err(|_| self.revokeGrant(grantId.as_deref()))?;
        resumeParams["threadId"] = json!(threadId);
        if self.botLane.is_some() {
            resumeParams["excludeTurns"] = json!(true);
        }

        let opening = Opening::start(self, &threadId);
        let (resumeRes, conn, grantId) = match resumeThread(&targetConn, &dirStr, &preset, resumeParams).await {
            Ok((found, actual)) => {
                preset = actual;
                (found, Some(targetConn), grantId)
            }
            Err(err) => {
                self.revokeGrant(grantId.as_deref());
                if err.code != -32600
                    || err.message != format!("thread {threadId} already has an active writer")
                {
                    return Err(mapRpcError("ACP_OPEN_FAILED", err));
                }
                if self.botLane.is_some() {
                    return Err(AcpError::conflict("ACP_TURN_RUNNING", "Codex 线程仍在使用中，请稍后发送"));
                }
                // 其他进程仍持有写锁。只取快照，不关联写连接或工具授权。
                let snapshot = source
                    .request(
                        "thread/read",
                        json!({ "threadId": threadId, "includeTurns": true }),
                        Some(rpcTimeout),
                    )
                    .await
                    .map_err(|err| mapRpcError("ACP_OPEN_FAILED", err))?;
                if !matchesWorkspace(&snapshot["thread"]) {
                    return Err(AcpError::bad("ACP_SESSION_INVALID", "该 Codex 会话不属于当前工程"));
                }
                (snapshot, None, None)
            }
        };

        let collaborationMode = (resumeRes["collaborationMode"]["mode"] == "plan").then_some("plan");
        if self.botLane.is_some() && collaborationMode.is_some() {
            // 桥接不启动原生账号进程，只有实际恢复出计划模式才需向本通道确认支持情况。
            if lane == Lane::Coda {
                let supported = Self::planSupport(&source).await.unwrap_or(false);
                self.meta.lock().supportsPlan = supported;
            }
            if !self.meta.lock().supportsPlan {
                self.revokeGrant(grantId.as_deref());
                return Err(AcpError::conflict("ACP_CONFIG_FAILED", "当前 Codex 未提供计划模式，请检查 CLI 版本"));
            }
        }
        let skills = self.sessionSkills(&source, &dirStr).await;
        let turns = resumeRes["thread"]["turns"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let messages = if self.botLane.is_some() { Vec::new() } else { replayTurns(turns) };
        let title = historyTitle(&resumeRes["thread"], thread, &messages).unwrap_or_default();

        let resumedModel = resumeRes["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(threadModel);
        let modelValue = if !resumedModel.is_empty() {
            if lane == Lane::Coda {
                let route = if resumedModel.starts_with("custom:") {
                    "coda-custom"
                } else {
                    "coda"
                };
                super::mapper::encodeModelValue(route, resumedModel)
            } else {
                super::mapper::encodeModelValue("codex", resumedModel)
            }
        } else {
            let meta = self.meta.lock();
            pickDefaultModelForLane(
                &meta.nativeModels,
                meta.nativeAuthenticated,
                &codaCatalog,
                meta.configDefaultModel.as_deref(),
                lane == Lane::Coda,
            )
        };
        let effortValue = resumeRes["reasoningEffort"]
            .as_str()
            .or_else(|| thread["reasoningEffort"].as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                let meta = self.meta.lock();
                defaultEffortForModel(&meta.nativeModels, &codaCatalog, &modelValue)
            })
            .unwrap_or_default();
        let updatedAt = thread["updatedAt"]
            .as_i64()
            .map(unixSecToRfc3339)
            .unwrap_or_else(|| unixSecToRfc3339(nowSecs()));

        // 若旧会话此前有 grant，先吊销旧 grant。
        let oldGrant = self
            .sessions
            .lock()
            .get(sessionId)
            .and_then(|s| s.toolkitGrant.clone());
        self.revokeGrant(oldGrant.as_deref());

        let state = SessionState {
            threadId: Some(threadId.clone()),
            title,
            lane: Some(lane),
            writerBusy: conn.is_none(),
            conn,
            modelValue,
            effortValue,
            skills,
            collaborationMode,
            tasks: if self.botLane.is_some() { Vec::new() } else { replayAgents(turns) },
            stopReason: lastStop(turns),
            messages,
            toolkitGrant: grantId,
            toolkits: mcpServers,
            held,
            tainted,
            updatedAt,
            ..SessionState::new(sessionId.to_owned(), dirStr, scope, preset)
        };

        let meta = self.meta.lock().clone();
        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.threadToSession
            .lock()
            .insert(threadId.clone(), sessionId.to_owned());
        self.streams.setScope(sessionId, scope);
        let replaced = self.sessions.lock().insert(sessionId.to_owned(), state);
        // 续接期间才被标记为读过不可信内容的，补到新会话和新授权上。
        if !tainted && replaced.is_some_and(|old| old.tainted) {
            self.taintSession(sessionId);
        }
        opening.finish();
        self.parkIdle(sessionId);
        self.listInHarness(&[sessionId, &threadId], !scope.isScience());
        // 用量与目标在接回的回执之后才到，补进详情。
        let (permissions, questions) = self.pendingForSession(sessionId);
        let current = self.sessions.lock().get(sessionId).map(|sess| sess.toDetail(&meta, self.hasModelHost(), permissions, questions));
        Ok(current.unwrap_or(detail))
    }

    pub async fn closeSession(
        self: &Arc<Self>,
        req: AcpCloseSessionRequest,
    ) -> Result<(), AcpError> {
        let sessionId = req.sessionId.trim();
        if sessionId.is_empty() {
            return Err(AcpError::bad("ACP_SESSION_INVALID", "无效的会话 ID"));
        }
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _loadGuard = loadLock.lock().await;
        let working = self.sessions.lock().get(sessionId).is_some_and(|sess| sess.running || sess.inBackground());
        if working {
            self.cancelSession(sessionId).await?;
        } else {
            self.pauseGoal(sessionId, "user").await?;
        }
        // 退订后线程还会在内核里留一会儿，先收紧权限：很快又打开时不能沿用宽松的旧权限。只读的子会话已经最紧。
        if self.stepAccess(sessionId) != Some(StepAccess::ReadOnly) {
            let _ = self.syncPreset(sessionId, askPreset, false).await;
        }
        self.abandonTurn(sessionId);
        let removed = self.sessions.lock().remove(sessionId);
        let persistedTid = removed.as_ref().and_then(|s| s.threadId.clone());
        let threadId = persistedTid
            .clone()
            .unwrap_or_else(|| sessionId.to_owned());
        self.threadToSession.lock().remove(&threadId);

        if let Some(sess) = &removed {
            self.revokeGrant(sess.toolkitGrant.as_deref());
            if let (Some(conn), Some(tid)) = (&sess.conn, &sess.threadId)
                && !conn.isClosed()
            {
                let _ = conn
                    .request(
                        "thread/unsubscribe",
                        json!({ "threadId": tid }),
                        Some(Duration::from_secs(5)),
                    )
                    .await;
            }
        }
        self.cancelPending(|owner, _| owner == sessionId);
        if persistedTid.is_some() || !sessionId.starts_with("draft-") {
            let hidden = {
                let mut h = self.hiddenSessions.lock();
                if !sessionId.starts_with("draft-") {
                    h.insert(sessionId.to_owned());
                }
                h.insert(threadId);
                h.clone()
            };
            let _ = saveHiddenSessions(&self.harnessDir, &hidden);
        } else {
            // 没开始过的草稿不会再打开。
            self.steps.remove(sessionId);
        }
        Ok(())
    }

    /// 由权限切换和目标启动共用的会话锁保护。原生自动回合不经过 startTurn，
    /// 必须先暂停并中断旧权限回合，再确认 CLI 已更新后续回合的沙盒。
    /// `strict` 时有线程收不紧就不切。
    async fn syncPreset(self: &Arc<Self>, sid: &str, preset: &str, strict: bool) -> Result<(), AcpError> {
        // 空闲时卸下的会话先接回来：它的子代理线程可能还在内核里，权限要一起改。
        let apart = self.sessions.lock().get(sid).is_some_and(|sess| sess.parked && sess.preset != preset && !sess.agents.is_empty());
        if apart {
            self.ensureThread(sid).await?;
        }
        let binding = {
            let sessions = self.sessions.lock();
            let sess = sessions.get(sid).ok_or_else(|| {
                AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话")
            })?;
            if sess.preset == preset {
                return Ok(());
            }
            sess.conn.clone().zip(sess.threadId.clone()).map(|(conn, id)| {
                let working = sess.running || sess.inBackground();
                (conn, id, sess.goalActive(), sess.preset.clone(), working)
            })
        };
        let Some((conn, id, goalActive, current, working)) = binding else {
            return Ok(());
        };
        if conn.isClosed() {
            return Ok(());
        }
        let leavingFull = current == fullAccessPreset || current == nativePreset;
        if goalActive || (leavingFull && working) {
            self.cancelSession(sid).await?;
            if self.sessions.lock().get(sid).is_some_and(SessionState::hasAgentTurn) {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "仍有子代理在运行，权限未切换"));
            }
        }
        // 中断和清理适用于所有线程。只有接受直接输入的子代理才允许单独改设置。
        let agents: Vec<_> = self.sessions.lock().get(sid).map(|sess| sess.agents.keys().cloned().collect()).unwrap_or_default();
        if leavingFull {
            self.clearTerminals(&conn, sid, agents.iter().chain([&id])).await;
        }
        let mut changed = Vec::new();
        let mut failure = None;
        for thread in agents.iter().chain([&id]) {
            let result = if thread == &id {
                updatePolicy(&conn, thread, preset).await.map(|_| true)
            } else {
                self.updateAgentPolicy(&conn, sid, thread, preset).await
            };
            match result {
                Ok(true) => changed.push(thread),
                // 联调来信、其他会话的消息和 Science 的逐项确认都以收紧为前提，不能把沿用旧权限的线程当作已经收紧。
                Ok(false) if strict && self.sessions.lock().get(sid)
                    .and_then(|sess| sess.agents.get(thread)).is_some_and(|agent| agent.exceeds(preset)) => {
                    failure = Some(AcpError::conflict("ACP_PERMISSION_FIXED", "Codex 无法收紧已有子代理的权限，请使用新会话"));
                    break;
                }
                Ok(false) => {}
                // 未提供此方法的旧版本也不能经本面板启动原生目标，普通回合仍逐次传递权限。
                Err(e) if e.code == -32601 && !goalActive && agents.is_empty() => return Ok(()),
                Err(e) if e.code == -32601 && !agents.is_empty() => {
                    failure = Some(AcpError::conflict("ACP_CONFIG_FAILED", "这个版本的 Codex 不能调整子代理的权限，请更新 Codex，或换一个新会话"));
                    break;
                }
                Err(e) => {
                    failure = Some(mapRpcError("ACP_CONFIG_FAILED", e));
                    break;
                }
            }
        }
        let Some(failure) = failure else { return Ok(()) };
        // 没切成时会话还是原来的权限，已经改掉的也改回去。
        for thread in changed {
            let _ = updatePolicy(&conn, thread, &current).await;
        }
        Err(failure)
    }

    pub async fn setConfigOption(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpSetConfigRequest,
    ) -> Result<AcpSetConfigResponse, AcpError> {
        let configId = req.configId.trim();
        let value = req.value.trim();
        if configId == "mode" {
            let loadLock = self.sessionLoadLocks.get(sessionId);
            let _permissionGuard = loadLock.lock().await;
            if !isValidPreset(value) {
                return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的权限预设"));
            }
            if let Some(sess) = self.sessions.lock().get(sessionId) {
                sess.scope.requireOwnerChoice(sess.engaged())?;
            }
            self.syncPreset(sessionId, value, false).await?;
            if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                // 主人自己选过，就不再恢复来信之前的权限。
                sess.held = None;
                sess.preset = value.to_owned();
            }
            return Ok(AcpSetConfigResponse { configOptions: self.announceConfig(sessionId) });
        }
        let meta = self.meta.lock().clone();

        {
            let mut sessions = self.sessions.lock();
            let sess = sessions
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            match configId {
                "model" => {
                    let Some((route, _)) = decodeModelValue(value) else {
                        return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的模型选项"));
                    };
                    let targetLane = if isCodaRoute(&route) {
                        Lane::Coda
                    } else {
                        Lane::Native
                    };
                    if let Some(boundLane) = sess.lane
                        && boundLane != targetLane
                    {
                        return Err(AcpError::bad(
                            "CODEX_CHANNEL_LOCKED",
                            "已开始的 Codex 会话不能在「Codex 自带」与「Coda 模型」之间跨通道切换，请新建对话后再选",
                        ));
                    }
                    sess.modelValue = value.to_owned();
                    let efforts = effortChoicesForModel(&meta.nativeModels, &meta.codaCatalog, value);
                    if !efforts.iter().any(|c| c.value == sess.effortValue) {
                        sess.effortValue =
                            defaultEffortForModel(&meta.nativeModels, &meta.codaCatalog, value)
                                .or_else(|| efforts.first().map(|c| c.value.clone()))
                                .unwrap_or_default();
                    }
                }
                "reasoning_effort" | "thought_level" => {
                    sess.effortValue = value.to_owned();
                }
                "collaborationMode"
                    if meta.supportsPlan || sess.collaborationMode == Some("plan") =>
                {
                    if sess.running || sess.starting {
                        return Err(AcpError::conflict(
                            "ACP_TURN_RUNNING",
                            "请等待当前回合结束后再切换协作模式",
                        ));
                    }
                    sess.collaborationMode = match value {
                        "default" => meta.supportsPlan.then_some("default"),
                        "plan" if meta.supportsPlan => Some("plan"),
                        _ => return Err(AcpError::bad("ACP_CONFIG_FAILED", "无效的协作模式")),
                    };
                }
                _ => {
                    return Err(AcpError::bad("ACP_CONFIG_FAILED", "不支持的配置项"));
                }
            }
        }
        Ok(AcpSetConfigResponse {
            configOptions: self.announceConfig(sessionId),
        })
    }

    /// 把会话当前的配置项推给页面并返回。
    fn announceConfig(&self, sessionId: &str) -> Vec<AcpConfigOption> {
        let meta = self.meta.lock().clone();
        let options = self
            .sessions
            .lock()
            .get(sessionId)
            .map(|sess| sess.buildConfigOptions(&meta))
            .unwrap_or_default();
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
            router: Some(buildRouterStatus(&meta.codaCatalog, self.hasModelHost())),
            browserSessionId: None,
        });
        options
    }

    pub fn refreshModels(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        let dir = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            sess.directory.clone()
        };
        let hub = self.clone();
        tokio::spawn(async move {
            let _ = tokio::join!(hub.refreshCodaCatalog(&dir), hub.refreshNative(Some(&dir)));
            let hasConn = hub.hasAnyAlive();
            hub.broadcast(AcpStreamEvent::Status {
                status: hub.buildStatus(hasConn),
            });
            hub.broadcastAllSessionConfigs();
        });
        Ok(())
    }

    /// 分出新会话；`at` 是最后一个要带上的回合，为空时带上全部历史。
    pub async fn forkSession(
        self: &Arc<Self>,
        sessionId: &str,
        at: Option<&str>,
    ) -> Result<AcpSessionDetail, AcpError> {
        let (threadId, dirStr, origin, lane, modelValue, effortValue, preset, skills, collaborationMode) = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            let tid = sess
                .threadId
                .clone()
                .ok_or_else(|| AcpError::bad("ACP_FORK_FAILED", "空草稿无法分叉"))?;
            let lane = sess.lane.unwrap_or(Lane::Native);
            (
                tid,
                sess.directory.clone(),
                sess.scope,
                lane,
                sess.modelValue.clone(),
                sess.effortValue.clone(),
                // 来信期间固定的权限只属于原会话。
                sess.held.as_ref().map_or(&sess.preset, |hold| &hold.previous).clone(),
                sess.skills.clone(),
                sess.collaborationMode,
            )
        };

        // 从子会话分出来的是主人自己的会话，权限按主人记住的来。
        let scope = SessionScope { step: None, ..origin };
        // 分叉会话不继承「完全访问」，退回记住的非完全访问预设。
        let mut forkPreset = if preset == fullAccessPreset || origin.step.is_some() {
            self.initialPreset(scope)
        } else {
            preset
        };

        let conn = self.ensureConnection(lane, Some(&dirStr)).await?;
        if !conn.support.allows("fork") || !self.features().fork {
            return Err(AcpError::unsupported("当前 Codex 版本不支持分叉"));
        }
        let tainted = self.sessionTainted(sessionId);
        let (grantId, mcpServers) = self.issueToolkits(&dirStr, scope, tainted, lane);
        let mut params = json!({ "threadId": threadId, "cwd": dirStr });
        if forkPreset != nativePreset {
            let (sandbox, _) = applyApprovalPolicy(&mut params, &forkPreset);
            params["sandbox"] = json!(sandbox);
        }
        if let Some(mcpVal) = buildMcpServersConfig(&mcpServers) {
            params["config"] = json!({ "mcp_servers": mcpVal });
        }
        if let Some(at) = at {
            params["lastTurnId"] = json!(at);
        }
        let forkRes = match conn.request("thread/fork", params, Some(rpcTimeout)).await {
            Ok(v) => v,
            Err(err) => {
                self.revokeGrant(grantId.as_deref());
                if err.code == -32601 { self.missing(&conn, "fork"); }
                return Err(mapRpcError("ACP_FORK_FAILED", err));
            }
        };

        let newThreadId = forkRes["thread"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                self.revokeGrant(grantId.as_deref());
                AcpError::badGateway("ACP_BAD_RESPONSE", "Codex thread/fork 未返回新会话 ID")
            })?
            .to_owned();
        if forkPreset == nativePreset {
            forkPreset = settleThread(&conn, &newThreadId, &dirStr, &forkRes, None).await.to_owned();
        }

        // thread/fork 已包含历史，旧版未返回 turns 时才回读。
        let messages = if let Some(turns) = forkRes["thread"]["turns"].as_array() {
            replayTurns(turns)
        } else {
            match conn
                .request(
                    "thread/read",
                    json!({ "threadId": newThreadId, "includeTurns": true }),
                    Some(rpcTimeout),
                )
                .await
            {
                Ok(r) => replayTurns(r["thread"]["turns"].as_array().map(Vec::as_slice).unwrap_or(&[])),
                Err(_) => self.sessions.lock().get(sessionId).map(|s| s.messages.clone()).unwrap_or_default(),
            }
        };

        let title = historyTitle(&forkRes["thread"], &Value::Null, &messages)
            .unwrap_or_else(|| "分叉会话".to_owned());

        let state = SessionState {
            threadId: Some(newThreadId.clone()),
            title,
            lane: Some(lane),
            conn: Some(conn),
            modelValue,
            effortValue,
            skills,
            collaborationMode,
            messages,
            toolkitGrant: grantId,
            toolkits: mcpServers,
            tainted,
            ..SessionState::new(newThreadId.clone(), dirStr, scope, forkPreset)
        };

        let meta = self.meta.lock().clone();
        let detail = state.toDetail(&meta, self.hasModelHost(), Vec::new(), Vec::new());
        self.threadToSession
            .lock()
            .insert(newThreadId.clone(), newThreadId.clone());
        self.streams.setScope(&newThreadId, scope);
        self.sessions.lock().insert(newThreadId.clone(), state);
        self.parkIdle(&newThreadId);
        Ok(detail)
    }

    pub async fn promptSession(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpPromptRequest,
    ) -> Result<AcpPromptResponse, AcpError> {
        self.startTurn(sessionId, req, None).await
    }

    /// 新建与接回线程共用的参数：目录、权限和注入的工具包。只读的子会话没有工具包。
    async fn threadParams(
        &self,
        conn: &AcpConnection,
        directory: &str,
        scope: SessionScope,
        preset: &str,
        toolkits: &[Value],
    ) -> Result<Value, AcpError> {
        let mut params = json!({ "cwd": directory });
        let (sandbox, _) = applyApprovalPolicy(&mut params, preset);
        if !scope.readOnly() {
            if preset != nativePreset {
                params["sandbox"] = json!(sandbox);
            }
            if let Some(servers) = buildMcpServersConfig(toolkits) {
                params["config"] = json!({ "mcp_servers": servers });
            }
            return Ok(params);
        }
        let mut config = stepConfig(conn, directory).await?;
        // 主人点过「以后都允许」的命令，Codex 会跳过沙箱直接执行；权限档里有拒读项时才不跳过。
        // 拒读的是 Coda 自己目录下一个不存在的路径，不影响读工程。同时给 `sandbox` 会把这一项冲掉。
        // Windows 的非管理员沙箱遇到拒读项会拒绝执行所有命令，那边仍用原来的只读沙箱。
        if cfg!(windows) {
            params["sandbox"] = json!(sandbox);
        } else {
            let denied = self.harnessDir.join("stepDenied").to_string_lossy().into_owned();
            config["default_permissions"] = json!(stepProfile);
            config["permissions"] = json!({ stepProfile: { "filesystem": { ":root": "read", denied: "deny" } } });
        }
        params["config"] = config;
        Ok(params)
    }

    /// 备好会话的线程并返回它的 ID。旧进程已退出或重置的，在新进程上重签工具包并 `thread/resume`；
    /// 还没有线程的草稿按所选模型通道 `thread/start` 并注入工具包。调用方持有会话的载入锁。
    async fn bindThread(
        self: &Arc<Self>,
        sessionId: &str,
        conn: &Arc<AcpConnection>,
        lane: Lane,
        modelId: &str,
    ) -> Result<String, AcpError> {
        let closed = || AcpError::notFound("ACP_SESSION_NOT_FOUND", "该 Codex 会话已关闭");
        let (directory, scope, mut preset, existing, live, kept) = {
            let mut sessions = self.sessions.lock();
            let sess = sessions.get_mut(sessionId).ok_or_else(closed)?;
            sess.touched = Instant::now();
            let live = sess.conn.as_ref().is_some_and(|c| !c.isClosed() && Arc::ptr_eq(c, conn));
            // 卸下的线程可能还没退出，仍用着原来的工具包进程：沿用那份授权，令牌才不会作废。
            let kept = sess.parked.then(|| (sess.toolkitGrant.clone(), sess.toolkits.clone()));
            (sess.directory.clone(), sess.scope, sess.preset.clone(), sess.threadId.clone(), live, kept)
        };
        if live && let Some(threadId) = &existing {
            return Ok(threadId.clone());
        }
        let fresh = kept.is_none();
        let (grantId, mcpServers) =
            kept.unwrap_or_else(|| self.issueToolkits(&directory, scope, self.sessionTainted(sessionId), lane));
        let discard = || {
            if fresh {
                self.revokeGrant(grantId.as_deref());
            }
        };
        let params = self.threadParams(conn, &directory, scope, &preset, &mcpServers).await;
        let mut params = params.inspect_err(|_| discard())?;
        let mut opening = None;
        let threadId = if let Some(threadId) = &existing {
            params["threadId"] = json!(threadId);
            params["excludeTurns"] = json!(true);
            opening = Some(Opening::start(self, threadId));
            match resumeThread(conn, &directory, &preset, params).await {
                Ok((_, actual)) => preset = actual,
                Err(err) => {
                    discard();
                    return Err(mapRpcError("ACP_OPEN_FAILED", err));
                }
            }
            threadId.clone()
        } else {
            params["model"] = json!(modelId);
            if lane == Lane::Coda {
                params["modelProvider"] = json!("coda");
            }
            let started = match conn.request("thread/start", params, Some(rpcTimeout)).await {
                Ok(started) => started,
                Err(err) => {
                    discard();
                    return Err(mapRpcError("ACP_CREATE_FAILED", err));
                }
            };
            let Some(threadId) = started["thread"]["id"].as_str().filter(|s| !s.is_empty()) else {
                discard();
                return Err(AcpError::badGateway("ACP_BAD_RESPONSE", "Codex thread/start 未返回线程 ID"));
            };
            // 名单还是草稿编号的话，重启后就认不出这是子会话，不能开始。
            if scope.step.is_some() && let Err(err) = self.steps.rename(sessionId, threadId) {
                discard();
                let _ = conn
                    .request("thread/unsubscribe", json!({ "threadId": threadId }), Some(Duration::from_secs(5)))
                    .await;
                return Err(err);
            }
            threadId.to_owned()
        };
        let mut rename = None;
        let mut retuned = false;
        let bound = {
            let mut sessions = self.sessions.lock();
            match sessions.get_mut(sessionId).filter(|sess| sess.threadId == existing) {
                Some(sess) => {
                    rename = std::mem::take(&mut sess.named).then(|| sess.title.clone());
                    sess.threadId = Some(threadId.clone());
                    retuned = std::mem::replace(&mut sess.preset, preset) != sess.preset;
                    if fresh {
                        sess.turnBrowserModel = None;
                        sess.browserMixedSources = false;
                    }
                    sess.lane = Some(lane);
                    sess.conn = Some(conn.clone());
                    self.broadcast(AcpStreamEvent::Compatibility {
                        sessionId: sess.sessionId.clone(), compatibility: conn.support.report(),
                    });
                    sess.parked = false;
                    sess.toolkits = mcpServers;
                    // 签发之后才被标记为读过不可信内容的，新授权也要补上。
                    let marked = grantId.clone().filter(|_| sess.tainted);
                    Ok((std::mem::replace(&mut sess.toolkitGrant, grantId), marked))
                }
                None => Err(grantId),
            }
        };
        match bound {
            Ok((replaced, marked)) if fresh => {
                self.revokeGrant(replaced.as_deref());
                self.taintGrant(marked.as_deref());
            }
            Ok(_) => {}
            Err(orphaned) => {
                self.revokeGrant(orphaned.as_deref());
                let _ = conn
                    .request("thread/unsubscribe", json!({ "threadId": threadId }), Some(Duration::from_secs(5)))
                    .await;
                return Err(closed());
            }
        }
        if let Some(opening) = opening {
            opening.finish();
        }
        if let Some(name) = rename {
            let _ = conn.request("thread/name/set", json!({ "threadId": threadId, "name": name }), Some(rpcTimeout)).await;
        }
        if existing.is_none() {
            self.threadToSession.lock().insert(threadId.clone(), sessionId.to_owned());
            if scope.isScience() {
                self.listInHarness(&[&threadId], false);
            } else if scope.step.is_none() && let Some(history) = self.projectHistory.get() {
                history.observe("codex", &threadId, &directory);
            }
        }
        self.parkIdle(sessionId);
        if retuned {
            self.announceConfig(sessionId);
        }
        Ok(threadId)
    }

    /// 接着的线程太多时，卸下最久没用的空闲线程，Codex 随后结束它们的工具包进程。
    /// 内容、权限和工具包授权都留在会话上，打开时直接显示，真正要用时由 [`Self::bindThread`] 接回。
    fn parkIdle(&self, keep: &str) {
        if self.botLane.is_some() {
            return;
        }
        let parked: Vec<_> = {
            let mut sessions = self.sessions.lock();
            let bound = || sessions.values().filter(|sess| sess.conn.is_some() && sess.threadId.is_some());
            let excess = bound().count().saturating_sub(maxWarmSessions);
            let mut idle: Vec<_> = bound()
                .filter(|sess| excess > 0 && sess.sessionId != keep && sess.settled())
                .map(|sess| (sess.touched, sess.sessionId.clone()))
                .collect();
            idle.sort();
            idle.into_iter()
                .take(excess)
                .filter_map(|(_, id)| {
                    // 正在切换设置或做别的操作的先不动。锁拿到卸完为止，马上再用时会等它。
                    let lock = self.sessionLoadLocks.get(&id).try_lock_owned().ok()?;
                    let sess = sessions.get_mut(&id)?;
                    let threadId = sess.threadId.clone()?;
                    let conn = sess.conn.take()?;
                    sess.parked = true;
                    Some((lock, conn, threadId))
                })
                .collect()
        };
        for (lock, conn, threadId) in parked {
            tokio::spawn(async move {
                let params = json!({ "threadId": threadId });
                let _ = conn.request("thread/unsubscribe", params, Some(Duration::from_secs(5))).await;
                drop(lock);
            });
        }
    }

    async fn startTurn(
        self: &Arc<Self>,
        sessionId: &str,
        req: AcpPromptRequest,
        native: Option<actions::NativeTurn>,
    ) -> Result<AcpPromptResponse, AcpError> {
        let trimmedText = req.text.trim();
        if trimmedText.is_empty() && req.attachments.is_empty() {
            return Err(AcpError::bad("ACP_EMPTY_PROMPT", "消息内容不能为空"));
        }

        // 重连补做的 resume 不能与打开、关闭或切换权限交错，排队等它们；连点发送仍立即返回冲突。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let loadGuard = match loadLock.try_lock() {
            Ok(guard) => guard,
            Err(_) if self.sessions.lock().get(sessionId).is_some_and(|sess| sess.starting) => {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "上一条消息正在启动，请稍候"));
            }
            Err(_) => loadLock.lock().await,
        };
        let _moving = self.projectHistory.get().and_then(|history| {
            self.sessions.lock().get(sessionId).filter(|s| !s.scope.isScience())
                .map(|s| history.gate(&s.directory).try_read_owned())
        }).transpose().map_err(|_| AcpError::conflict("KERNEL_BUSY", "正在更换项目位置"))?;
        struct StartingGuard {
            hub: Arc<CodexHub>,
            sessionId: String,
        }
        impl Drop for StartingGuard {
            fn drop(&mut self) {
                if let Some(sess) = self.hub.sessions.lock().get_mut(&self.sessionId) {
                    sess.starting = false;
                }
            }
        }

        let (
            dirStr,
            existingTurn,
            modelValue,
            effortValue,
            preset,
            collaborationMode,
            skills,
            _startGuard,
        ) = {
            let mut sessions = self.sessions.lock();
            let sess = sessions
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            if !sess.scope.isScience() && sess.threadId.as_ref().is_some_and(|id| self.movedDirectory(id, &sess.directory).is_some_and(|dir| dir != sess.directory)) {
                return Err(AcpError::conflict("ACP_SESSION_INVALID", "项目位置已更换，请从新位置重新打开会话"));
            }
            if sess.writerBusy {
                return Err(AcpError::conflict("ACP_OPEN_FAILED", "请先重新连接被占用的 Codex 会话"));
            }
            if native.is_some() && (sess.running || sess.goalActive() || sess.activeTurnId.is_some()) {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            if matches!(native, Some(actions::NativeTurn::Compact)) && sess.threadId.is_none() {
                return Err(AcpError::bad("ACP_SESSION_INVALID", "空草稿无需压缩"));
            }
            if sess.starting || (sess.running && sess.activeTurnId.is_none()) {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "上一条消息正在启动，请稍候",
                ));
            }
            if req.exclusive && (sess.running || sess.goalActive()) {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            if let Some(hold) = sess.held.as_mut().filter(|hold| hold.arriving) {
                if !req.exclusive {
                    return Err(hold.busy());
                }
                hold.arriving = false;
            }
            let guard = if sess.activeTurnId.is_none() {
                sess.starting = true;
                Some(StartingGuard {
                    hub: self.clone(),
                    sessionId: sessionId.to_owned(),
                })
            } else {
                None
            };
            (
                sess.directory.clone(),
                sess.activeTurnId.clone(),
                sess.modelValue.clone(),
                sess.effortValue.clone(),
                sess.preset.clone(),
                sess.collaborationMode,
                skillInputs(&req.text, &sess.skills),
                guard,
            )
        };

        let Some((route, modelId)) = decodeModelValue(&modelValue) else {
            return Err(AcpError::bad(
                "ACP_CONFIG_FAILED",
                "请先选择一个可用的模型再发送消息",
            ));
        };
        let targetLane = if isCodaRoute(&route) {
            Lane::Coda
        } else {
            Lane::Native
        };

        if req.attachments.iter().any(|att| matches!(att, AcpPromptAttachment::Audio { .. }))
            && (targetLane != Lane::Native || !self.meta.lock().nativeModels.iter().any(|m| m.audio && m.model == modelId))
        {
            return Err(AcpError::bad("ATTACHMENT_INVALID", "当前模型未声明支持音频输入"));
        }
        // 构建用户输入块与前端气泡展示附件。
        let (mut inputBlocks, displayAttachments) =
            buildCodexInputs(&dirStr, &req.text, &req.attachments)?;

        let conn = self.modelConnection(sessionId, targetLane, &dirStr, &modelId).await?;
        // Bot 没有技能面板，只在实际输入以 $技能 开头时解析当前目录。
        if self.botLane.is_some() && trimmedText.starts_with('$') {
            let available = loadSkills(&conn, &dirStr, false).await;
            inputBlocks.extend(skillInputs(&req.text, &available));
        } else {
            inputBlocks.extend(skills);
        }
        if collaborationMode == Some("plan") && !self.meta.lock().supportsPlan {
            return Err(AcpError::unsupported(
                "当前 Codex 未提供计划模式，请检查 CLI 版本或切回默认模式",
            ));
        }
        let threadId = self.bindThread(sessionId, &conn, targetLane, &modelId).await?;
        let preset = self.sessions.lock().get(sessionId).map_or(preset, |sess| sess.preset.clone());
        let userMsg = AcpMessage {
            id: format!("u-{}", Uuid::new_v4().simple()),
            role: "user".to_owned(),
            text: req.text.clone(),
            parts: Vec::new(),
            attachments: displayAttachments,
            createdAt: nowMs(),
        };

        // 回合运行中：走 Codex 原生 `turn/steer`。
        if let Some(turnId) = existingTurn {
            if !conn.support.allows("steering") {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "当前版本不支持插话，请等本轮结束"));
            }
            drop(loadGuard);
            if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                sess.steers.push(req.text.clone());
            }
            let params = json!({ "threadId": threadId, "expectedTurnId": turnId, "input": inputBlocks });
            if let Err(err) = conn.request("turn/steer", params, Some(rpcTimeout)).await {
                if err.code == -32601 { self.missing(&conn, "steering"); }
                if let Some(sess) = self.sessions.lock().get_mut(sessionId)
                    && let Some(at) = sess.steers.iter().rposition(|text| *text == req.text)
                {
                    sess.steers.remove(at);
                }
                return Err(mapRpcError("ACP_PROMPT_FAILED", err));
            }

            {
                let mut sessions = self.sessions.lock();
                if let Some(sess) = sessions.get_mut(sessionId) {
                    sess.messages.push(userMsg.clone());
                    sess.updatedAt = unixSecToRfc3339(nowSecs());
                }
            }
            self.broadcast(AcpStreamEvent::TurnStart {
                sessionId: sessionId.to_owned(),
                promptId: req.promptId.filter(|id| Uuid::parse_str(id).is_ok()),
                userMessage: Some(userMsg),
            });
            return Ok(AcpPromptResponse {
                accepted: true,
                steered: true,
            });
        }

        let mut settings = actions::turnSettings(&threadId, &modelId, &preset, &effortValue, collaborationMode);
        let (method, params) = if let Some(action) = &native {
            // 审查与压缩本身不接受权限参数，先向已绑定线程同步当前选择。
            actions::request(&conn, "thread/settings/update", settings).await?;
            action.params(&threadId)
        } else {
            settings["input"] = Value::Array(inputBlocks);
            ("turn/start", settings)
        };
        self.seedTitle(sessionId, || messageTitle(&userMsg));
        // 审查与压缩由消息流里的提示交代，不算主人发的消息。
        let message = matches!(native, None | Some(actions::NativeTurn::Shell(_))).then_some(userMsg);
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else {
                return Err(AcpError::notFound("ACP_SESSION_NOT_FOUND", "该 Codex 会话已关闭"));
            };
            sess.running = true;
            sess.startedAtMs = Some(nowMs() as i64);
            sess.resetTurn();
            sess.bindBrowserModel(&modelValue);
            sess.messages.extend(message.iter().cloned());
            sess.updatedAt = unixSecToRfc3339(nowSecs());
        }
        self.broadcast(AcpStreamEvent::TurnStart {
            sessionId: sessionId.to_owned(),
            promptId: req.promptId.filter(|id| Uuid::parse_str(id).is_ok()),
            userMessage: message,
        });
        self.releaseNotices(sessionId);
        self.syncBackground(sessionId);

        let turnRes = conn
            .request(method, params, Some(rpcTimeout))
            .await;
        match turnRes {
            Ok(v) => {
                if let Some(turnId) = v["turn"]["id"].as_str().filter(|s| !s.is_empty()) {
                    let mut sessions = self.sessions.lock();
                    // 事件泵可能已先处理 turn/completed，不能把已结束的回合重新标为可追加。
                    if let Some(sess) = sessions.get_mut(sessionId)
                        && sess.running
                        && sess.activeTurnId.is_none()
                        && sess.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                    {
                        sess.activeTurnId = Some(turnId.to_owned());
                        sess.lastTurnId = Some(turnId.to_owned());
                    }
                }
                Ok(AcpPromptResponse {
                    accepted: true,
                    steered: false,
                })
            }
            Err(err) => {
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(sessionId) {
                        sess.running = false;
                        sess.activeTurnId = None;
                        sess.startedAtMs = None;
                    }
                }
                let mut mapped = mapRpcError("ACP_PROMPT_FAILED", err);
                mapped.message = readableError(&mapped.message);
                self.failTurn(sessionId, mapped.message.clone(), None, mapped.code.unwrap_or("ACP_PROMPT_FAILED"));
                self.syncBackground(sessionId);
                Err(mapped)
            }
        }
    }

    /// 停止：主回合、名下的子代理一起停；没有主回合时停的是还在后台的子代理与命令。
    pub async fn cancelSession(self: &Arc<Self>, sessionId: &str) -> Result<(), AcpError> {
        let paused = self.pauseGoal(sessionId, "user").await;
        let idle = {
            let mut sessions = self.sessions.lock();
            let sess = sessions
                .get_mut(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            sess.stoppedTurn = sess.activeTurnId.clone().or_else(|| sess.lastTurnId.clone());
            !(sess.running || sess.starting)
        };
        self.cancelPending(|owner, _| owner == sessionId);
        let stopped = self.interruptTurn(sessionId).await;
        self.stopAgents(sessionId).await;
        if idle {
            self.stopJobs(sessionId).await?;
        }
        stopped.and(paused)
    }

    async fn interruptTurn(&self, sessionId: &str) -> Result<(), AcpError> {
        let deadline = Instant::now() + interruptPatience;
        // 这一轮还在启动进程或线程时没有可停的，放过去它照样会跑起来：等它开始再停。
        while self.sessions.lock().get(sessionId).is_some_and(|sess| sess.starting && !sess.running) {
            if Instant::now() >= deadline {
                return Err(AcpError::badGateway("ACP_CANCEL_FAILED", preparing));
            }
            tokio::time::sleep(interruptGap).await;
        }
        let started = self.sessions.lock().get(sessionId).and_then(|sess| sess.startedAtMs);
        loop {
            let (conn, threadId, turnId) = {
                let mut sessions = self.sessions.lock();
                // 只停这一刻在跑的回合：已经停下或换成下一个回合时不再管。
                let Some(sess) = sessions.get_mut(sessionId).filter(|sess| sess.running && sess.startedAtMs == started) else {
                    return Ok(());
                };
                sess.stoppedTurn = sess.activeTurnId.clone().or_else(|| sess.stoppedTurn.take());
                (sess.conn.clone(), sess.threadId.clone(), sess.activeTurnId.clone())
            };
            let (Some(conn), Some(threadId)) = (conn, threadId) else { return Ok(()) };
            if conn.isClosed() {
                return Ok(());
            }
            let failure = match turnId {
                Some(turnId) => {
                    let params = json!({ "threadId": threadId, "turnId": turnId });
                    match conn.request("turn/interrupt", params, Some(Duration::from_secs(10))).await {
                        Ok(_) => return Ok(()),
                        Err(err) => mapRpcError("ACP_CANCEL_FAILED", err),
                    }
                }
                None => AcpError::badGateway("ACP_CANCEL_FAILED", preparing),
            };
            if Instant::now() >= deadline {
                return Err(failure);
            }
            tokio::time::sleep(interruptGap).await;
        }
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        req: AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        let pending = self
            .pendingPermissions
            .lock()
            .remove(&req.requestId)
            .ok_or_else(|| AcpError::notFound("ACP_PERMISSION_NOT_FOUND", "该授权请求已失效"))?;
        if pending.request.sessionId != sessionId {
            self.pendingPermissions
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_SESSION_MISMATCH", "授权请求与会话不匹配"));
        }
        let cancelled = req.cancelled.unwrap_or(false) || req.optionId.is_none();
        if !cancelled
            && let Some(optId) = req.optionId.as_deref()
            && !pending.request.options.iter().any(|o| o.optionId == optId)
        {
            self.pendingPermissions
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_OPTION_INVALID", "无效的授权选项"));
        }
        pending
            .asker
            .answer(req.optionId.as_deref(), cancelled)
            .map_err(|err| mapRpcError("ACP_REPLY_FAILED", err))?;
        if !cancelled
            && req.optionId.as_deref().is_some_and(standing)
            && let Some(thread) = self.sessions.lock().get(sessionId).and_then(|sess| sess.threadId.clone())
        {
            self.standing.lock().insert(thread);
        }
        self.broadcast(AcpStreamEvent::PermissionResolved {
            sessionId: sessionId.to_owned(),
            requestId: req.requestId,
            optionId: req.optionId,
            cancelled,
        });
        Ok(())
    }

    pub fn replyElicit(&self, sessionId: &str, req: AcpElicitReplyRequest) -> Result<(), AcpError> {
        let action = req.action.trim();
        if !matches!(action, "accept" | "decline" | "cancel") {
            return Err(AcpError::bad("ACP_ELICIT_ACTION_INVALID", "无效的提问答复动作"));
        }
        let pending = self
            .pendingElicitations
            .lock()
            .remove(&req.requestId)
            .ok_or_else(|| AcpError::notFound("ACP_ELICIT_NOT_FOUND", "该提问请求已失效"))?;
        if pending.request.sessionId != sessionId {
            self.pendingElicitations
                .lock()
                .insert(req.requestId, pending);
            return Err(AcpError::bad("ACP_SESSION_MISMATCH", "提问请求与会话不匹配"));
        }
        let reply = match &pending.kind {
            ElicitReplyKind::UserInput(metas) => {
                buildUserInputReply(metas, action, req.content.as_ref())
            }
            ElicitReplyKind::McpForm => json!({
                "action": action,
                "content": req.content,
            }),
        };
        pending
            .conn
            .respondResult(pending.rpcId, reply)
            .map_err(|err| mapRpcError("ACP_REPLY_FAILED", err))?;
        self.broadcast(AcpStreamEvent::ElicitResolved {
            sessionId: sessionId.to_owned(),
            requestId: req.requestId,
            action: action.to_owned(),
        });
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.disconnectAll().await;
        self.streams.clear();
        let pending = self.previewExit.lock().take();
        if let Some(exit) = pending {
            let _ = exit.await;
        }
    }

    /// 返回的句柄在进程退出后完成；预览进程的句柄改由 `previewExit` 保管。
    fn stopConnection(&self, conn: Arc<AcpConnection>) -> Option<tokio::task::JoinHandle<()>> {
        let exit = tokio::task::spawn_blocking(move || conn.shutdown());
        // 模型菜单独占一个无工具进程。握手中断和已入池两条路径都要在删除临时目录前等它退出。
        if self.botLane.is_some() && self.injector.lock().is_none() {
            *self.previewExit.lock() = Some(exit);
            return None;
        }
        Some(exit)
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        let running = self
            .sessions
            .lock()
            .values()
            .filter(|s| s.running)
            .map(|s| AcpPulseRunningSession {
                surface: s.scope.surface,
                sessionId: s.sessionId.clone(),
                directory: s.directory.clone(),
                title: s.title.clone(),
                startedAtMs: s.startedAtMs,
            })
            .collect();
        let mut pending = Vec::new();
        let owners: HashMap<String, (KernelSurface, String)> = self
            .sessions
            .lock()
            .iter()
            .map(|(k, v)| (k.clone(), (v.scope.surface, v.directory.clone())))
            .collect();
        let ownerOf = |sessionId: &str| owners.get(sessionId).cloned().unwrap_or_default();
        for p in self.pendingPermissions.lock().values() {
            let (surface, directory) = ownerOf(&p.request.sessionId);
            pending.push(AcpPulsePendingItem {
                surface,
                kind: "permission",
                requestId: p.request.requestId.clone(),
                sessionId: p.request.sessionId.clone(),
                directory,
                title: p.request.title.clone(),
                toolName: p.request.toolName.clone(),
            });
        }
        for e in self.pendingElicitations.lock().values() {
            let (surface, directory) = ownerOf(&e.request.sessionId);
            pending.push(AcpPulsePendingItem {
                surface,
                kind: "elicit",
                requestId: e.request.requestId.clone(),
                sessionId: e.request.sessionId.clone(),
                directory,
                title: e.request.message.clone(),
                toolName: "request_user_input".to_owned(),
            });
        }
        AcpPulseSnapshot {
            vendor: AcpVendorId::Codex.asStr(),
            running,
            pending,
        }
    }

    // ---------- 内部辅助与入站事件泵 ----------

    /// 替换程序前断开空闲连接；有回合、进行中的目标或待确认的请求时拒绝。
    pub async fn releaseIdle(&self) -> Result<(), AcpError> {
        let busy = self.sessions.lock().values().any(|s| s.running || s.starting || s.goalActive() || s.inBackground())
            || !self.pendingPermissions.lock().is_empty()
            || !self.pendingElicitations.lock().is_empty();
        if busy {
            return Err(AcpError::conflict("KERNEL_BUSY", "有对话正在运行，请等它结束或先停止"));
        }
        // 进程退出后才注销占用登记，不等它会让紧接着的替换误判为仍在使用。
        for exit in self.disconnectAll().await {
            let _ = exit.await;
        }
        Ok(())
    }

    /// 工程换了文件夹：原目录的进程还握着已打开线程的写锁，不退出的话新目录只能读到快照。
    /// 还有会话在上面跑的（Science 可能用着同一个目录）先留着。
    pub async fn releaseProject(&self, directory: &str) {
        let key = workspaceKey(directory);
        let found: Vec<_> = self.conns.lock().iter().filter(|((_, dir), _)| *dir == key).map(|(key, entry)| (key.clone(), entry.conn.clone())).collect();
        for (key, conn) in found {
            let busy = self.sessions.lock().values().any(|s| s.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                && (s.running || s.starting || s.goalActive() || s.inBackground()));
            let idle = (!busy).then(|| {
                let mut conns = self.conns.lock();
                conns.get(&key).is_some_and(|entry| Arc::ptr_eq(&entry.conn, &conn)).then(|| conns.remove(&key)).flatten()
            }).flatten();
            // 会话状态、模型桥登记和工具授权由进程退出时的收尾统一处理。
            if let Some(exit) = idle.and_then(|entry| self.stopConnection(entry.conn)) {
                let _ = exit.await;
            }
        }
    }

    /// 程序被安装或更新后重新探测，并把新状态推给界面。
    pub async fn reprobe(self: &Arc<Self>) -> AcpStatusResponse {
        super::binary::forgetProbe();
        let status = self.status(false).await;
        self.broadcast(AcpStreamEvent::Status { status: status.clone() });
        status
    }

    async fn disconnectAll(&self) -> Vec<tokio::task::JoinHandle<()>> {
        self.connEpoch.fetch_add(1, Ordering::AcqRel);
        let _ = tokio::time::timeout(Duration::from_secs(2), self.pauseUnattendedGoals()).await;
        let _guard = self.connectLock.lock().await;
        let entries: Vec<PoolEntry> = self.conns.lock().drain().map(|(_, e)| e).collect();
        *self.usageCache.lock() = None;
        *self.meta.lock() = CodexMeta::default();
        let host = self.modelHost.lock().clone();
        let mut exits = Vec::new();
        for entry in entries {
            if let Some(ticket) = &entry.ticket
                && let Some(h) = &host
            {
                h.revoke(ticket);
            }
            exits.extend(self.stopConnection(entry.conn));
        }
        let grants: Vec<String> = self
            .sessions
            .lock()
            .values_mut()
            .filter_map(|s| {
                s.conn = None;
                s.running = false;
                s.starting = false;
                s.activeTurnId = None;
                s.pendingTurnError = None;
                s.goal = None;
                s.retry = None;
                s.dropTasks();
                self.takeGrant(s)
            })
            .collect();
        for g in grants {
            self.revokeGrant(Some(&g));
        }
        self.pendingPermissions.lock().clear();
        self.pendingElicitations.lock().clear();
        exits
    }

    fn issueToolkits(
        &self,
        directory: &str,
        scope: SessionScope,
        tainted: bool,
        lane: Lane,
    ) -> (Option<String>, Vec<Value>) {
        let injector = self.injector.lock().clone();
        let Some(injector) = injector else {
            return (None, Vec::new());
        };
        let mut opts = InjectOptions::new(&self.settings.lock(), self.features().sessions, scope, tainted);
        opts.browserDelegation = Some(match lane {
            Lane::Native => nativeBrowserDelegation,
            Lane::Coda => codaBrowserDelegation,
        });
        if opts.isEmpty() {
            return (None, Vec::new());
        }
        match injector.issue(directory, opts) {
            Some(injected) => (Some(injected.grantId), injected.entries),
            None => (None, Vec::new()),
        }
    }

    /// 取下准备吊销的授权。读过不可信内容的标记留在会话上，换了授权继续有效。
    fn takeGrant(&self, sess: &mut SessionState) -> Option<String> {
        sess.parked = false;
        sess.toolkits.clear();
        let grant = sess.toolkitGrant.take()?;
        if !sess.tainted {
            sess.tainted = self.injector.lock().as_ref().is_some_and(|i| i.tainted(&grant));
        }
        Some(grant)
    }

    fn revokeGrant(&self, grantId: Option<&str>) {
        if let Some(id) = grantId
            && let Some(injector) = self.injector.lock().clone()
        {
            injector.revoke(id);
        }
    }

    fn hasBotGrant(&self, sessionId: &str) -> bool {
        let grant = self.sessions.lock().get(sessionId).and_then(|s| s.toolkitGrant.clone());
        grant.is_some_and(|id| self.injector.lock().as_ref().is_some_and(|inj| inj.hasBotGrant(&id)))
    }

    pub(crate) fn sessionTainted(&self, sessionId: &str) -> bool {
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

    pub(crate) fn taintSession(&self, sessionId: &str) {
        let grant = self.sessions.lock().get_mut(sessionId).and_then(|sess| {
            sess.tainted = true;
            sess.toolkitGrant.clone()
        });
        self.taintGrant(grant.as_deref());
    }

    fn taintGrant(&self, grantId: Option<&str>) {
        if let (Some(grantId), Some(injector)) = (grantId, self.injector.lock().clone()) {
            injector.taint(grantId);
        }
    }

    pub(crate) fn sessionByGrant(&self, grantId: &str) -> Option<String> {
        let sessions = self.sessions.lock();
        sessions.values().find(|sess| sess.toolkitGrant.as_deref() == Some(grantId)).map(|sess| sess.sessionId.clone())
    }

    pub(crate) fn held(&self, sessionId: &str) -> bool {
        self.sessions.lock().get(sessionId).is_some_and(|sess| sess.held.is_some())
    }

    pub(crate) fn accessLevel(&self, sessionId: &str) -> Option<AccessLevel> {
        let sessions = self.sessions.lock();
        let sess = sessions.get(sessionId)?;
        // 锁定的那一轮已经结束、只等恢复：接着开始的回合按恢复后的算。
        let restoring = sess.held.as_ref().filter(|_| sess.engaged().is_none());
        if sess.preset == nativePreset || (sess.running && sess.turnPreset == nativePreset) {
            return None;
        }
        let level = presetLevel(restoring.map_or(&sess.preset, |hold| &hold.previous));
        // 回合中途调低了权限，正在跑的这一轮也还按开始时的执行：取两者中较高的。
        Some(if sess.running { level.max(presetLevel(&sess.turnPreset)) } else { level })
    }

    pub(crate) fn guardLetter(&self, sessionId: &str, guard: Weak<dyn LetterGuard>) -> Option<String> {
        let grant = self.sessions.lock().get_mut(sessionId).and_then(|sess| {
            sess.tainted = true;
            sess.toolkitGrant.clone()
        })?;
        if let Some(injector) = self.injector.lock().clone() {
            injector.guardLetter(&grant, guard);
        }
        Some(grant)
    }

    pub(crate) fn activity(&self, sessionId: &str) -> (bool, bool) {
        let sessions = self.sessions.lock();
        sessions.get(sessionId).map(|s| (s.running || s.starting, s.agentsOpen())).unwrap_or_default()
    }

    pub(crate) fn turnStarted(&self, sessionId: &str) -> Option<i64> {
        self.sessions.lock().get(sessionId).filter(|sess| sess.running)?.startedAtMs
    }

    pub(crate) fn features(&self) -> VendorFeatures {
        let meta = self.meta.lock();
        let report = meta.evidence.report(AcpVendorId::Codex, meta.binaryVersion.as_deref(), true);
        crate::compatibility::restrict(codexFeatures(), &report)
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

    /// 子会话能做什么，不是子会话时为空。本次启动里新建的一直用草稿编号，名单里可能已经换成线程 ID，所以先看会话。
    pub(crate) fn stepAccess(&self, sessionId: &str) -> Option<StepAccess> {
        let open = self.sessions.lock().get(sessionId).and_then(|sess| sess.scope.step);
        open.or_else(|| self.steps.get(sessionId))
    }

    pub(crate) fn locate(&self, sessionId: &str) -> Option<(String, SessionScope)> {
        self.sessions.lock().get(sessionId).map(|s| (s.directory.clone(), s.scope))
    }

    pub(crate) fn title(&self, sessionId: &str) -> Option<String> {
        self.sessions.lock().get(sessionId).map(|s| s.title.clone())
    }

    pub(crate) fn lastingId(&self, sessionId: &str) -> Option<String> {
        self.sessions.lock().get(sessionId)?.threadId.clone().filter(|id| id != sessionId)
    }

    pub(crate) fn remoteLease(&self, sessionId: &str) -> Option<String> {
        let grant = self.sessions.lock().get(sessionId)?.toolkitGrant.clone()?;
        let injector = self.injector.lock().clone()?;
        injector.remoteLease(&grant)
    }

    /// 只接收现有权限满足条件的消息。投递到本轮结束期间锁住用户选择。
    /// 会话正忙、目标进行中、权限降不下来或切不过去时报错，不投递。
    pub(crate) async fn hold(self: &Arc<Self>, sessionId: &str, confirm: Confirm) -> Result<Uuid, AcpError> {
        // 发送也要这把锁：切换期间主人发不出消息，来信不会撞上主人的回合。
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _guard = loadLock.lock().await;
        let hold = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sessionId)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            // 同一封来信可能投两次：前一次的回合还没开始时，后一次不能接过它的锁定。
            let arriving = sess.held.as_ref().is_some_and(|hold| hold.arriving);
            if arriving || sess.working() {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }
            // 「本会话允许」记在 Codex 里、撤不回。除了命令，还可能是额外的目录、网络和 MCP 工具，降到自动也照样有效。
            if sess.threadId.as_ref().is_some_and(|thread| self.standing.lock().contains(thread)) {
                return Err(AcpError::conflict("ACP_PERMISSION_FIXED", match confirm {
                    Confirm::Letter => "这个会话里给过「本会话允许」，来信没法逐项确认，请换一个新会话接收",
                    _ => "这个会话里给过「本会话允许」，没法临时降低权限",
                }));
            }
            // 已经在后台跑的命令改不了权限，模型还能接着往里面输入。来信不查这一项（externalKernelDesign §4.2）。
            if confirm != Confirm::Letter && (sess.inBackground() || !sess.commands.is_empty()) {
                return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "这个会话有命令还在后台运行，没法临时降低权限"));
            }
            if confirm == Confirm::Letter && sess.preset != askPreset {
                return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请先在 Codex 会话选择逐项确认，再投递联调来信"));
            }
            if !confirm.accepts((sess.preset != nativePreset).then(|| presetLevel(&sess.preset))) {
                return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "请先在收件会话选择符合要求的内核权限"));
            }
            AskHold::next(sess.held.as_ref(), &sess.preset, confirm)
        };
        // 先备好线程：来信的主机限制按远程工具包的租约认，这一轮里不能再换授权。
        let (conn, thread) = self.ensureThread(sessionId).await?;
        if confirm != Confirm::Letter {
            // 做完的子代理留下的命令不在任务清单里，查不到，直接结束。
            let agents: Vec<_> = self.sessions.lock().get(sessionId).map(|sess| sess.agents.keys().cloned().collect()).unwrap_or_default();
            self.clearTerminals(&conn, sessionId, agents.iter().chain([&thread])).await;
        }

        let mut sessions = self.sessions.lock();
        let sess = sessions
            .get_mut(sessionId)
            .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
        let letter = hold.letter;
        sess.held = Some(hold);
        Ok(letter)
    }

    /// 来信引出的活动都停下后解除锁定。
    pub(crate) async fn releaseAsk(self: &Arc<Self>, sessionId: &str, letter: Uuid) -> Result<(), AcpError> {
        let loadLock = self.sessionLoadLocks.get(sessionId);
        let _guard = loadLock.lock().await;
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else {
                return Ok(());
            };
            let working = sess.working();
            let Some(hold) = sess.held.as_mut() else {
                return Ok(());
            };
            if !hold.settle(letter) || working {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束"));
            }

            sess.held = None;
        }
        Ok(())
    }

    pub(crate) fn turnError(&self, sessionId: &str) -> Option<String> {
        self.turnErrors.lock().get(sessionId).cloned()
    }

    pub(crate) fn relayView(&self, sessionId: &str) -> Result<(AcpSessionDetail, bool), AcpError> {
        let meta = self.meta.lock().clone();
        let (permissions, questions) = self.pendingForSession(sessionId);
        let sessions = self.sessions.lock();
        let state = sessions.get(sessionId).ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "会话已关闭"))?;
        let restricted = state.preset == fullAccessPreset || decodeModelValue(&state.modelValue)
            .is_some_and(|(route, model)| route == "coda-custom" || model.starts_with("custom:"));
        Ok((state.toDetail(&meta, self.hasModelHost(), permissions, questions), restricted))
    }

    fn pendingForSession(&self, sessionId: &str) -> (Vec<AcpPermissionRequest>, Vec<AcpElicitRequest>) {
        let perms = self
            .pendingPermissions
            .lock()
            .values()
            .filter(|p| p.request.sessionId == sessionId)
            .map(|p| p.request.clone())
            .collect();
        let elicits = self
            .pendingElicitations
            .lock()
            .values()
            .filter(|e| e.request.sessionId == sessionId)
            .map(|e| e.request.clone())
            .collect();
        (perms, elicits)
    }

    /// 撤下符合条件（会话, 提出请求的线程）的授权与提问。
    fn cancelPending(&self, matches: impl Fn(&str, &str) -> bool) {
        let permissions: Vec<PendingApproval> = {
            let mut map = self.pendingPermissions.lock();
            map.extract_if(|_, p| matches(&p.request.sessionId, &p.threadId)).map(|(_, p)| p).collect()
        };
        for p in permissions {
            let _ = p.asker.answer(None, true);
            self.broadcast(AcpStreamEvent::PermissionResolved {
                sessionId: p.request.sessionId,
                requestId: p.request.requestId,
                optionId: None,
                cancelled: true,
            });
        }
        let questions: Vec<PendingElicit> = {
            let mut map = self.pendingElicitations.lock();
            map.extract_if(|_, e| matches(&e.request.sessionId, &e.threadId)).map(|(_, e)| e).collect()
        };
        for e in questions {
            let reply = match &e.kind {
                ElicitReplyKind::UserInput(metas) => buildUserInputReply(metas, "cancel", None),
                ElicitReplyKind::McpForm => json!({ "action": "cancel" }),
            };
            let _ = e.conn.respondResult(e.rpcId, reply);
            self.broadcast(AcpStreamEvent::ElicitResolved {
                sessionId: e.request.sessionId,
                requestId: e.request.requestId,
                action: "cancel".to_owned(),
            });
        }
    }

    fn resolveSessionId(&self, threadId: &str) -> Option<String> {
        if let Some(mapped) = self.threadToSession.lock().get(threadId).cloned() {
            return Some(mapped);
        }
        self.sessions
            .lock()
            .contains_key(threadId)
            .then(|| threadId.to_owned())
    }

    async fn refreshSkills(&self, conn: &AcpConnection, key: &str) {
        let directory = self
            .sessions
            .lock()
            .values()
            .find(|s| workspaceKey(&s.directory) == key)
            .map(|s| s.directory.clone());
        let Some(directory) = directory else { return };
        let skills = loadSkills(conn, &directory, true).await;
        if conn.isClosed() {
            return;
        }
        let ids: Vec<_> = self
            .sessions
            .lock()
            .values_mut()
            .filter(|s| pathsEqual(&s.directory, &directory))
            .map(|s| {
                s.skills = skills.clone();
                s.sessionId.clone()
            })
            .collect();
        for sessionId in ids {
            self.broadcast(AcpStreamEvent::SessionUpdated {
                sessionId,
                commands: Some(skills.iter().map(|s| s.command.clone()).collect()),
                title: None,
                configOptions: None,
                running: None,
                usage: None,
                contextUsage: None,
                plan: None,
                focus: None,
                background: None,
                router: None,
                browserSessionId: None,
            });
        }
    }

    async fn runInboundLoop(
        self: Arc<Self>,
        conn: Arc<AcpConnection>,
        lane: Lane,
        key: String,
        ticket: Option<String>,
        mut rx: mpsc::UnboundedReceiver<InboundMessage>,
    ) {
        let mut skillRefresh: Option<tokio::task::JoinHandle<()>> = None;
        while let Some(msg) = rx.recv().await {
            match msg {
                InboundMessage::Reply { waiter, result } => {
                    let _ = waiter.send(result);
                }
                InboundMessage::Notification { method, .. }
                    if method == "skills/changed" && self.botLane.is_none() && lane == Lane::Native && key != controlKey =>
                {
                    // 事件泵本身还要派发 skills/list 的回执，不能原地等待。
                    if let Some(previous) = skillRefresh.take() {
                        previous.abort();
                    }
                    let hub = self.clone();
                    let conn = conn.clone();
                    let key = key.clone();
                    skillRefresh = Some(tokio::spawn(async move {
                        hub.refreshSkills(&conn, &key).await;
                    }));
                }
                InboundMessage::Notification { method, params } => {
                    self.handleNotification(&conn, lane, &method, &params);
                }
                InboundMessage::Request { id, method, params } => {
                    self.handleServerRequest(&conn, id, &method, &params);
                }
                InboundMessage::Closed { stderr } => {
                    self.handleConnClosed(&conn, lane, &key, ticket.as_deref(), &stderr);
                    break;
                }
            }
        }
    }

    fn handleNotification(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        lane: Lane,
        method: &str,
        params: &Value,
    ) {
        if matches!(method, "account/login/completed" | "account/updated") && lane == Lane::Native {
            let hub = self.clone();
            let c = conn.clone();
            tokio::spawn(async move {
                *hub.usageCache.lock() = None;
                hub.refreshNativeMetadata(&c).await;
                let status = hub.buildStatus(hub.hasAnyAlive());
                hub.broadcast(AcpStreamEvent::Status { status });
                hub.broadcastAllSessionConfigs();
            });
            return;
        }

        if method == "serverRequest/resolved" {
            let rpcId = &params["requestId"];
            if !rpcId.is_null() {
                let permRemoved: Option<(String, String)> = {
                    let mut map = self.pendingPermissions.lock();
                    let foundKey = map
                        .iter()
                        .find(|(_, p)| {
                            matches!(&p.asker, Asker::Codex { rpcId: id, conn: from, .. } if Arc::ptr_eq(from, conn) && id == rpcId)
                        })
                        .map(|(k, _)| k.clone());
                    foundKey.and_then(|k| map.remove(&k).map(|p| (p.request.sessionId, k)))
                };
                if let Some((sid, reqId)) = permRemoved {
                    self.broadcast(AcpStreamEvent::PermissionResolved {
                        sessionId: sid,
                        requestId: reqId,
                        optionId: None,
                        cancelled: true,
                    });
                }
                let elicitRemoved: Option<(String, String)> = {
                    let mut map = self.pendingElicitations.lock();
                    let foundKey = map
                        .iter()
                        .find(|(_, e)| Arc::ptr_eq(&e.conn, conn) && &e.rpcId == rpcId)
                        .map(|(k, _)| k.clone());
                    foundKey.and_then(|k| map.remove(&k).map(|e| (e.request.sessionId, k)))
                };
                if let Some((sid, reqId)) = elicitRemoved {
                    self.broadcast(AcpStreamEvent::ElicitResolved {
                        sessionId: sid,
                        requestId: reqId,
                        action: "cancel".to_owned(),
                    });
                }
            }
            return;
        }

        self.onThreadEvent(conn, method, params);
    }

    /// 某个线程上的通知。
    fn onThreadEvent(self: &Arc<Self>, conn: &Arc<AcpConnection>, method: &str, params: &Value) {
        let threadId = params["threadId"]
            .as_str()
            .or_else(|| params["thread"]["id"].as_str())
            .unwrap_or("");
        if threadId.is_empty() {
            if method == "warning" || method == "configWarning" {
                tracing::warn!(message = params["message"].as_str().or_else(|| params["summary"].as_str()), "Codex 提示");
            }
            return;
        }
        if let Some(held) = self.opening.lock().get_mut(threadId) {
            held.push((method.to_owned(), params.clone()));
            return;
        }
        let Some(sessionId) = self.resolveSessionId(threadId) else {
            self.onAgentEvent(conn, threadId, method, params);
            return;
        };
        if method.starts_with("item/") {
            self.setRetry(&sessionId, None);
        }

        match method {
            "thread/goal/updated" | "thread/goal/cleared" => {
                self.updateGoal(&sessionId, conn, &params["goal"]);
            }
            "turn/started" => {
                let turnId = params["turn"]["id"].as_str().map(str::to_owned);
                let goal = turnId.as_deref().map(goalNotice);
                let (fresh, goal) = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(&sessionId) else { return };
                    let fresh = !sess.running;
                    if fresh {
                        // 原生目标可以由 CLI 启动下一回合，不经过页面的发送入口。
                        sess.resetTurn();
                        self.broadcast(AcpStreamEvent::TurnStart {
                            sessionId: sessionId.clone(),
                            userMessage: None,
                            promptId: None,
                        });
                    }
                    sess.running = true;
                    if turnId.is_some() {
                        sess.lastTurnId.clone_from(&turnId);
                        sess.activeTurnId = turnId;
                    }
                    if sess.startedAtMs.is_none() {
                        sess.startedAtMs = Some(nowMs() as i64);
                    }
                    (fresh, goal.filter(|_| fresh && sess.goalActive()))
                };
                if let Some(notice) = goal {
                    self.pushPart(&sessionId, AcpMessagePart::Notice(notice));
                }
                if fresh {
                    self.releaseNotices(&sessionId);
                    self.syncBackground(&sessionId);
                }
            }
            "item/agentMessage/delta" | "item/plan/delta" | "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let delta = params["delta"].as_str().unwrap_or("");
                let itemId = params["itemId"].as_str().unwrap_or("");
                match method {
                    _ if delta.is_empty() => {}
                    "item/agentMessage/delta" => self.onText(&sessionId, itemId, delta),
                    "item/plan/delta" => self.onPlanDelta(&sessionId, itemId, delta),
                    _ => self.onThinking(&sessionId, itemId, delta),
                }
            }
            "item/reasoning/summaryPartAdded" => {
                if params["summaryIndex"].as_u64().unwrap_or(0) > 0 {
                    self.onThinking(&sessionId, params["itemId"].as_str().unwrap_or(""), "\n\n");
                }
            }
            "item/started" | "item/completed" => {
                self.onItem(conn, &sessionId, &params["item"], method == "item/completed");
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                let itemId = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("");
                if !itemId.is_empty() && !delta.is_empty() {
                    self.onToolOutput(&sessionId, itemId, delta);
                }
            }
            "item/mcpToolCall/progress" => {
                if let (Some(itemId), Some(line)) = (params["itemId"].as_str(), params["message"].as_str()) {
                    self.onToolOutput(&sessionId, itemId, &format!("{}\n", line.trim_end()));
                }
            }
            // 模型往后台命令里敲的内容；空的只是在等输出。
            "item/commandExecution/terminalInteraction" => {
                let typed = params["stdin"].as_str().unwrap_or("").trim_end();
                if let Some(itemId) = params["itemId"].as_str().filter(|_| !typed.is_empty()) {
                    self.onToolOutput(&sessionId, itemId, &format!("› {typed}\n"));
                }
            }
            "item/fileChange/patchUpdated" => {
                if let Some(itemId) = params["itemId"].as_str() {
                    self.onPatch(&sessionId, itemId, &params["changes"]);
                }
            }
            "hook/started" | "hook/completed" => {
                let run = &params["run"];
                let id = format!("hook-{}", run["id"].as_str().unwrap_or_default());
                let shown = self.sessions.lock().get(&sessionId).is_some_and(|sess| {
                    sess.messages.iter().rev().take(4).flat_map(|msg| &msg.parts).any(|part| part.id() == Some(&id))
                });
                if let Some(notice) = hookNotice(run, shown) {
                    self.notify(&sessionId, notice);
                }
            }
            "warning" => {
                let text = readableError(params["message"].as_str().unwrap_or_default());
                if !text.is_empty() {
                    self.notifyOnce(&sessionId, AcpNotice {
                        id: format!("warning-{}", Uuid::new_v4().simple()),
                        kind: AcpNoticeKind::Warning,
                        text,
                        detail: None,
                        running: false,
                        failed: false,
                    });
                }
            }
            "model/rerouted" => {
                let model = params["toModel"].as_str().unwrap_or("另一个模型");
                self.notify(&sessionId, AcpNotice {
                    id: format!("model-{}", params["turnId"].as_str().unwrap_or_default()),
                    kind: AcpNoticeKind::Model,
                    text: format!("Codex 改用 {model} 回答这一轮"),
                    detail: (params["reason"] == "highRiskCyberActivity").then(|| "内容涉及高风险网络安全操作".to_owned()),
                    running: false,
                    failed: false,
                });
            }
            "mcpServer/startupStatus/updated" => self.onServerStatus(&sessionId, params),
            "item/autoApprovalReview/completed" => {
                let Some(notice) = guardNotice(params) else { return };
                if params["review"]["status"] == "denied"
                    && let Some(id) = params["reviewId"].as_str()
                    && let Some(sess) = self.sessions.lock().get_mut(&sessionId)
                {
                    sess.denied.insert(id.to_owned(), guardEvent(params));
                }
                self.notify(&sessionId, notice);
            }
            "turn/plan/updated" => {
                let plan = parsePlanUpdate(params);
                {
                    let mut sessions = self.sessions.lock();
                    if let Some(sess) = sessions.get_mut(&sessionId) {
                        sess.plan = plan.clone();
                    }
                }
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: None,
                    usage: None,
                    contextUsage: None,
                    plan: Some(plan),
                    focus: None,
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
            "thread/tokenUsage/updated" => {
                self.settleCommands(&sessionId, false);
                let Some(found) = threadUsage(params) else { return };
                let contextUsage = found.context.clone();
                let usage = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(&sessionId) else { return };
                    sess.countUsage(found)
                };
                self.broadcast(AcpStreamEvent::SessionUpdated {
                    sessionId,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: None,
                    usage,
                    contextUsage,
                    plan: None,
                    focus: None,
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
            "thread/name/updated" => {
                let mut sessions = self.sessions.lock();
                let Some(sess) = sessions.get_mut(&sessionId) else { return };
                if !sess.conn.as_ref().is_some_and(|bound| Arc::ptr_eq(bound, conn)) {
                    return;
                }
                let title = threadName(&params["threadName"])
                    .or_else(|| threadName(&params["name"]))
                    .or_else(|| sess.messages.iter().find_map(messageTitle));
                if let Some(title) = title.filter(|title| *title != sess.title) {
                    sess.title.clone_from(&title);
                    self.announceTitle(&sessionId, title);
                }
            }
            "turn/completed" => {
                let turn = &params["turn"];
                let status = turn["status"].as_str().unwrap_or("completed");
                self.closeTurn(&sessionId, status == "completed");
                let (usage, pendingError) = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(&sessionId) else { return };
                    sess.running = false;
                    sess.activeTurnId = None;
                    sess.startedAtMs = None;
                    sess.updatedAt = unixSecToRfc3339(nowSecs());
                    let stopReason = match status {
                        "interrupted" => "cancelled",
                        "failed" => "error",
                        _ => "end_turn",
                    };
                    sess.stopReason = Some(stopReason.to_owned());
                    (sess.usage.clone(), sess.pendingTurnError.take())
                };
                self.setRetry(&sessionId, None);
                self.cancelPending(|_, asker| asker == threadId);
                if status == "failed" {
                    let message = turnFailure(&turn["error"])
                        .or(pendingError)
                        .unwrap_or_else(|| "Codex 没有完成这一轮".to_owned());
                    self.failTurn(&sessionId, message, None, "CODEX_TURN_FAILED");
                } else {
                    self.broadcast(AcpStreamEvent::TurnDone {
                        sessionId: sessionId.clone(),
                        stopReason: if status == "interrupted" {
                            "cancelled".to_owned()
                        } else {
                            "end_turn".to_owned()
                        },
                        usage,
                    });
                }
                self.settleCommands(&sessionId, true);
                self.syncBackground(&sessionId);
            }
            "error" => {
                if params["willRetry"] == true {
                    self.onWillRetry(&sessionId, &params["error"]);
                    return;
                }
                let message = turnFailure(&params["error"])
                    .or_else(|| params["message"].as_str().map(readableError))
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| "Codex 发生错误".to_owned());
                // 回合进行中暂存错误，交由紧随其后的 `turn/completed(failed)` 统一处理一次，避免双错误与双提示。
                let deferred = {
                    let mut sessions = self.sessions.lock();
                    sessions
                        .get_mut(&sessionId)
                        .filter(|sess| sess.running)
                        .map(|sess| sess.pendingTurnError = Some(message.clone()))
                };
                if deferred.is_none() {
                    self.failTurn(&sessionId, message, None, "CODEX_ERROR");
                }
            }
            _ => {}
        }
    }

    fn handleServerRequest(
        &self,
        conn: &Arc<AcpConnection>,
        id: Value,
        method: &str,
        params: &Value,
    ) {
        let threadId = params["threadId"].as_str().unwrap_or("");
        let owner = (!threadId.is_empty()).then(|| self.resolveSessionId(threadId).or_else(|| self.agentOwner(threadId)));
        let Some(sessionId) = owner.flatten() else {
            let _ = conn.respondError(id, -32602, "未找到对应的 Codex 会话");
            return;
        };

        let requestId = Uuid::new_v4().to_string();
        let asking = Asking {
            sessionId: &sessionId,
            requestId: &requestId,
            tainted: self.sessionTainted(&sessionId),
            agent: self.agentName(&sessionId, threadId),
        };
        let threadId = threadId.to_owned();
        // 只读的子会话不问主人，越权的申请和用户自己接的 MCP 一律拒绝；选拒绝而不是取消，回合才能接着跑。
        let readOnly = self.stepAccess(&sessionId) == Some(StepAccess::ReadOnly);
        // 主人已经按了停止，迟到的请求直接撤掉。
        match method {
            "item/commandExecution/requestApproval"
            | "item/fileChange/requestApproval"
            | "item/permissions/requestApproval"
            | "mcpServer/elicitation/request"
                if method != "mcpServer/elicitation/request"
                    || if self.botLane.is_some() {
                        super::mapper::botModuleApproval(params) && self.hasBotGrant(&sessionId)
                    } else {
                        isMcpApproval(params)
                    } => {
                let itemId = params["itemId"].as_str().unwrap_or("");
                let existingTool = (!itemId.is_empty()).then(|| {
                    self.sessions
                        .lock()
                        .get(&sessionId)
                        .and_then(|s| findToolCall(&s.messages, itemId).or_else(|| s.agentEdits.get(itemId).cloned()))
                }).flatten();
                let Some((mut permReq, kind)) = parseApprovalRequest(
                    method,
                    params,
                    asking,
                    existingTool.as_ref(),
                ) else {
                    let _ = conn.respondError(id, -32602, "无法解析审批请求");
                    return;
                };
                if readOnly {
                    let _ = conn.respondResult(id, buildApprovalReply(&kind, None, false));
                    return;
                }
                if self.sessions.lock().get(&sessionId).is_some_and(|s| s.held.as_ref().is_some_and(|h| h.confirm == Confirm::Letter)) {
                    permReq.options.retain(|o| matches!(o.kind.as_str(), "allow_once" | "reject_once"));
                }
                self.pendingPermissions.lock().insert(
                    requestId,
                    PendingApproval {
                        request: permReq.clone(),
                        threadId,
                        asker: Asker::Codex { kind, rpcId: id, conn: conn.clone() },
                    },
                );
                self.broadcast(AcpStreamEvent::PermissionRequested {
                    permission: permReq,
                });
            }
            "item/tool/requestUserInput" => {
                let Some((elicitReq, metas)) =
                    parseUserInputRequest(params, asking)
                else {
                    let _ = conn.respondResult(id, json!({ "answers": {} }));
                    return;
                };
                self.pendingElicitations.lock().insert(
                    requestId,
                    PendingElicit {
                        request: elicitReq.clone(),
                        threadId,
                        kind: ElicitReplyKind::UserInput(metas),
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                self.broadcast(AcpStreamEvent::ElicitRequested { elicit: elicitReq });
            }
            "mcpServer/elicitation/request" if readOnly => {
                let _ = conn.respondResult(id, buildApprovalReply(&CodexApprovalKind::McpTool, None, false));
            }
            "mcpServer/elicitation/request" => {
                // 第三方服务可能借表单要账号或令牌，要写明是谁在问。
                let server = serverLabel(params["serverName"].as_str().unwrap_or("未知"));
                let mut message = format!("来自 MCP 服务「{server}」：{}", params["message"].as_str().unwrap_or("需要你补充信息"));
                if let Some(url) = params["url"].as_str().filter(|url| !message.contains(*url)) {
                    message = format!("{message}\n{url}");
                }
                let elicitReq = AcpElicitRequest {
                    requestId: requestId.clone(),
                    sessionId: sessionId.clone(),
                    toolCallId: None,
                    message,
                    schema: params.get("requestedSchema").cloned(),
                    planId: None,
                    agent: asking.agent,
                };
                self.pendingElicitations.lock().insert(
                    requestId,
                    PendingElicit {
                        request: elicitReq.clone(),
                        threadId,
                        kind: ElicitReplyKind::McpForm,
                        rpcId: id,
                        conn: conn.clone(),
                    },
                );
                self.broadcast(AcpStreamEvent::ElicitRequested { elicit: elicitReq });
            }
            _ => {
                let _ = conn.respondError(id, -32601, "Coda 不支持此服务端请求");
                self.missing(conn, "clientRequest");
            }
        }
    }

    fn handleConnClosed(
        &self,
        conn: &Arc<AcpConnection>,
        lane: Lane,
        key: &str,
        ticket: Option<&str>,
        stderr: &str,
    ) {
        if let Some(t) = ticket
            && let Some(host) = self.modelHost.lock().clone()
        {
            host.revoke(t);
        }
        {
            let mut map = self.conns.lock();
            if map
                .get(&(lane, key.to_owned()))
                .is_some_and(|e| Arc::ptr_eq(&e.conn, conn))
            {
                map.remove(&(lane, key.to_owned()));
            }
        }
        let affected: Vec<_> = {
            let mut sessions = self.sessions.lock();
            sessions
                .values_mut()
                .filter(|s| s.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)))
                .map(|s| {
                    let wasRunning = s.running;
                    s.conn = None;
                    s.running = false;
                    s.starting = false;
                    s.activeTurnId = None;
                    s.startedAtMs = None;
                    s.pendingTurnError = None;
                    s.goal = None;
                    (s.sessionId.clone(), wasRunning, s.dropTasks(), self.takeGrant(s))
                })
                .collect()
        };
        let (reason, detail) = items::exitReason(stderr);
        for (sid, wasRunning, tasks, grant) in affected {
            self.revokeGrant(grant.as_deref());
            self.cancelPending(|owner, _| owner == sid);
            for task in tasks {
                self.announceTask(&sid, task);
            }
            if wasRunning {
                self.setRetry(&sid, None);
                self.closeTurn(&sid, false);
                self.failTurn(&sid, reason.clone(), detail.clone(), "ACP_EXITED");
            }
        }
        let status = self.buildStatus(self.hasAnyAlive());
        self.broadcast(AcpStreamEvent::Status { status });
    }
}

// ---------- 辅助函数 ----------

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn nowSecs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn workspaceKey(dir: &str) -> String {
    #[cfg(windows)]
    {
        dir.trim_end_matches(['\\', '/']).to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        dir.trim_end_matches('/').to_owned()
    }
}

fn pathsEqual(a: &str, b: &str) -> bool {
    a == b || workspaceKey(a) == workspaceKey(b)
}

fn mapDirError(err: WorkspaceDirError) -> AcpError {
    match err {
        WorkspaceDirError::NotAbsolute | WorkspaceDirError::WindowsPosixPath => {
            AcpError::bad("PATH_INVALID", "工作区目录必须是有效的绝对路径")
        }
        WorkspaceDirError::NotFound => AcpError::notFound("PATH_NOT_FOUND", "工作区目录不存在"),
        WorkspaceDirError::NotDirectory => AcpError::bad("PATH_INVALID", "指定路径不是目录"),
    }
}

/// 只读的子会话要停掉主人自己接的 MCP、插件和应用：其中标为只读的、主人设成总是允许的，
/// Codex 不来问就直接执行，沙箱也管不到。
async fn stepConfig(conn: &AcpConnection, directory: &str) -> Result<Value, AcpError> {
    let found = conn.request("config/read", json!({ "cwd": directory }), Some(rpcTimeout)).await;
    let found = found.map_err(|err| mapRpcError("ACP_OPEN_FAILED", err))?;
    let Some(config) = found["config"].as_object() else {
        return Err(AcpError::badGateway("ACP_BAD_RESPONSE", "没能读到 Codex 的设置，只读会话不能开始"));
    };
    let names = config.get("mcp_servers").and_then(Value::as_object).into_iter().flat_map(|servers| servers.keys());
    let servers: serde_json::Map<_, _> = names.map(|name| (name.clone(), json!({ "enabled": false }))).collect();
    // 功能开关逐个写：给整张 `features` 表会冲掉启动参数里的开关，模型就不能向主人提问了。
    Ok(json!({ "mcp_servers": servers, "features.plugins": false, "features.apps": false }))
}

/// 接回线程，返回回执和会话实际用的预设。线程自己记着上次的审批方式和完全访问，没写明权限时 Codex 照旧沿用，
/// 不看当前配置；会话是「内核默认」的，改回新会话在这个工程里会用的那一套。
async fn resumeThread(conn: &AcpConnection, directory: &str, preset: &str, mut params: Value) -> Result<(Value, String), JsonRpcError> {
    let threadId = params["threadId"].as_str().unwrap_or_default().to_owned();
    let mut preset = preset.to_owned();
    let mut wanted = None;
    // 进行中的目标一接回就自己接着跑，来不及事后核对，权限随请求带上。
    if preset == nativePreset && goalRunning(conn, &threadId).await {
        wanted = defaultPolicy(conn, directory).await;
        if let Some(policy) = &wanted {
            writePolicy(&mut params, policy, true);
        } else {
            preset = readOnlyPreset.to_owned();
            let (sandbox, _) = applyApprovalPolicy(&mut params, &preset);
            params["sandbox"] = json!(sandbox);
        }
    }
    let found = conn.request("thread/resume", params, Some(rpcTimeout)).await?;
    if preset == nativePreset {
        preset = settleThread(conn, &threadId, directory, &found, wanted).await.to_owned();
    }
    Ok((found, preset))
}

/// 「内核默认」的会话接回或分叉后按回执核对，和新会话的权限不一样就改回来。`wanted` 是已经问到的默认权限；
/// 没问过的，只在线程带着完全访问或「从不询问」时才去问。
async fn settleThread(conn: &AcpConnection, threadId: &str, directory: &str, response: &Value, wanted: Option<Value>) -> &'static str {
    let loose = response["approvalPolicy"] == "never" || response["sandbox"]["type"] == "dangerFullAccess";
    let wanted = match wanted {
        None if !loose => return nativePreset,
        None => defaultPolicy(conn, directory).await,
        known => known,
    };
    if let Some(policy) = wanted {
        if ["approvalPolicy", "sandbox"].iter().all(|key| policy[key] == response[key]) {
            return nativePreset;
        }
        let mut params = json!({ "threadId": threadId });
        writePolicy(&mut params, &policy, false);
        if conn.request("thread/settings/update", params, Some(rpcTimeout)).await.is_ok() {
            return nativePreset;
        }
    }
    // 问不出来或改不了时写明只读。这一步没成也不要紧：写明之后每个回合都自带权限。
    let _ = updatePolicy(conn, threadId, readOnlyPreset).await;
    readOnlyPreset
}

/// 有没有进行中的目标。查询被拒绝是这个版本没有目标，别的失败查不准，当作有。
async fn goalRunning(conn: &AcpConnection, threadId: &str) -> bool {
    match conn.request("thread/goal/get", json!({ "threadId": threadId }), Some(rpcTimeout)).await {
        Ok(found) => found["goal"]["status"] == "active",
        Err(err) => !matches!(err.code, -32600 | -32601),
    }
}

/// 新会话在这个工程里会用的权限。信任记录、权限档案、审批人和系统差异都由 Codex 自己算，宿主不另推一套：
/// 起一个不落盘的空线程，读到回执就退订。主人接的 MCP、插件、应用和钩子都不启动。
async fn defaultPolicy(conn: &AcpConnection, directory: &str) -> Option<Value> {
    let mut config = stepConfig(conn, directory).await.ok()?;
    config["features.hooks"] = json!(false);
    // 进程就在工程目录里启动，不另写 `cwd`：写了 Codex 会顺手在主人的配置里把工程记成信任。
    let params = json!({ "ephemeral": true, "config": config });
    let found = conn.request("thread/start", params, Some(rpcTimeout)).await.ok()?;
    let _ = conn
        .request("thread/unsubscribe", json!({ "threadId": found["thread"]["id"] }), Some(Duration::from_secs(5)))
        .await;
    (!found["approvalPolicy"].is_null() && found["sandbox"]["type"].is_string()).then_some(found)
}

/// 把回执里的权限写进请求。权限档案按名字给，不能再带沙箱。没有档案时，接回只收沙箱的名字，改设置要整份；
/// 改设置时内置档案也给整份沙箱，旧版不认得按名字给的。
fn writePolicy(params: &mut Value, policy: &Value, resuming: bool) {
    for key in ["approvalPolicy", "approvalsReviewer"] {
        if !policy[key].is_null() {
            params[key] = policy[key].clone();
        }
    }
    let profile = policy["activePermissionProfile"]["id"].as_str().filter(|id| resuming || !id.starts_with(':'));
    if let Some(profile) = profile {
        params["permissions"] = json!(profile);
    } else if resuming {
        params["sandbox"] = json!(match policy["sandbox"]["type"].as_str() {
            Some("dangerFullAccess") => "danger-full-access",
            Some("workspaceWrite") => "workspace-write",
            _ => "read-only",
        });
    } else {
        params["sandboxPolicy"] = policy["sandbox"].clone();
    }
}

fn mapRpcError(code: &'static str, err: JsonRpcError) -> AcpError {
    if err.code == -32098 {
        return AcpError::timeout(err.message);
    }
    if err.code == -32000 {
        return AcpError::authRequired(err.message);
    }
    AcpError::badGateway(code, err.message)
}

fn appendAssistantThinking(messages: &mut Vec<AcpMessage>, delta: &str) {
    let msg = ensureAssistantMessage(messages);
    if let Some(AcpMessagePart::Thinking { text, .. }) = msg.parts.last_mut() {
        text.push_str(delta);
    } else {
        msg.parts.push(AcpMessagePart::Thinking {
            text: delta.to_owned(),
            startedAt: Some(nowMs()),
            endedAt: None,
        });
    }
}

fn findToolCall(messages: &[AcpMessage], toolCallId: &str) -> Option<AcpToolCall> {
    for msg in messages.iter().rev() {
        for part in msg.parts.iter().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == toolCallId
            {
                return Some((**tool).clone());
            }
        }
    }
    None
}

fn upsertToolCall(messages: &mut Vec<AcpMessage>, incoming: AcpToolCall) -> AcpToolCall {
    for msg in messages.iter_mut().rev() {
        for part in msg.parts.iter_mut().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == incoming.toolCallId
            {
                tool.status = incoming.status;
                tool.startedAt = tool.startedAt.or(incoming.startedAt);
                tool.endedAt = incoming.endedAt.or(tool.endedAt);
                tool.lane = incoming.lane.or_else(|| tool.lane.take());
                if !incoming.title.is_empty() {
                    tool.title = incoming.title;
                }
                if incoming.output.as_deref().is_some_and(|s| !s.is_empty()) {
                    tool.output = incoming.output;
                    tool.outputLength = incoming.outputLength;
                }
                if !incoming.diffs.is_empty() {
                    tool.diffs = incoming.diffs;
                }
                if !incoming.locations.is_empty() {
                    tool.locations = incoming.locations;
                    tool.locationDetails = incoming.locationDetails;
                }
                if !incoming.media.is_empty() {
                    tool.media = incoming.media;
                }
                if !incoming.resourceLinks.is_empty() {
                    tool.resourceLinks = incoming.resourceLinks;
                }
                if incoming.startedAt.is_some() {
                    tool.startedAt = incoming.startedAt;
                }
                if incoming.endedAt.is_some() {
                    tool.endedAt = incoming.endedAt;
                }
                return (**tool).clone();
            }
        }
    }
    let msg = ensureAssistantMessage(messages);
    msg.parts.push(AcpMessagePart::Tool {
        tool: Box::new(incoming.clone()),
    });
    incoming
}

/// 追加一段输出，返回追加前的总长；这次整理过（省略了中间部分）时另带整理后的完整工具，前端据此整体替换。
fn appendToolOutput(
    messages: &mut [AcpMessage],
    toolCallId: &str,
    delta: &str,
) -> Option<(u64, Option<AcpToolCall>)> {
    for msg in messages.iter_mut().rev() {
        for part in msg.parts.iter_mut().rev() {
            if let AcpMessagePart::Tool { tool } = part
                && tool.toolCallId == toolCallId
            {
                let buf = tool.output.get_or_insert_default();
                let offset = tool.outputLength.unwrap_or_else(|| utf16Len(buf));
                buf.push_str(delta);
                tool.outputLength = Some(offset + utf16Len(delta));
                return Some((offset, capToolOutput(tool).then(|| (**tool).clone())));
            }
        }
    }
    None
}

async fn loadSkills(conn: &AcpConnection, directory: &str, forceReload: bool) -> Arc<[CodexSkill]> {
    let Ok(resp) = conn
        .request(
            "skills/list",
            json!({ "cwds": [directory], "forceReload": forceReload }),
            Some(rpcTimeout),
        )
        .await
    else {
        return Arc::default();
    };
    resp["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| {
            entry["cwd"]
                .as_str()
                .is_some_and(|cwd| pathsEqual(cwd, directory))
        })
        .map(parseSkills)
        .unwrap_or_default()
        .into()
}

fn buildCodexInputs(
    workspaceDir: &str,
    text: &str,
    attachments: &[AcpPromptAttachment],
) -> Result<(Vec<Value>, Vec<AcpMessageAttachment>), AcpError> {
    let mut blocks = Vec::new();
    let mut display = Vec::new();
    let mut filePrefix = String::new();
    let baseDir = PathBuf::from(workspaceDir);

    for att in attachments {
        match att {
            AcpPromptAttachment::Image {
                data,
                mimeType,
                name,
            } => {
                if data.len() > maxImageAttachmentBase64Bytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "图片附件超过大小上限"));
                }
                let mime = mimeType.trim();
                if !mime.starts_with("image/") {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "不支持的图片类型"));
                }
                let url = format!("data:{mime};base64,{data}");
                blocks.push(json!({ "type": "image", "url": url }));
                display.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: name.clone().unwrap_or_else(|| "图片".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Audio { data, mimeType, name } => {
                let mime = mimeType.trim();
                if data.len() > 16 * 1024 * 1024 {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "音频超过 12 MiB 上限"));
                }
                if !mime.starts_with("audio/") || mime.contains([',', ';']) || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "无效的音频附件"));
                }
                blocks.push(json!({ "type": "audio", "url": format!("data:{mime};base64,{data}") }));
                display.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: name.clone().unwrap_or_else(|| "音频".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Resource { name, mimeType, body, .. } => {
                let crate::acp::api::ResourceBody::Text(content) = body else {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "Codex 文件输入需要可读取的正文"));
                };
                filePrefix.push_str(&attachedMaterial(name, content));
                display.push(AcpMessageAttachment {
                    kind:"file".into(), name:name.clone(), path:None, mimeType:Some(mimeType.clone()),
                });
            }
            AcpPromptAttachment::File { path } => {
                let raw = path.trim();
                if raw.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "文件路径为空"));
                }
                let rel = Path::new(raw);
                let candidate = if rel.is_absolute() {
                    rel.to_path_buf()
                } else {
                    baseDir.join(rel)
                };
                let canonical = coda_core::path::canonicalizePath(&candidate)
                    .map_err(|_| AcpError::notFound("FILE_NOT_FOUND", format!("文件不存在：{raw}")))?;
                if !canonical.starts_with(&baseDir) {
                    return Err(AcpError::bad("PATH_INVALID", "附件路径超出当前工程目录"));
                }
                let meta = std::fs::metadata(&canonical)
                    .map_err(|_| AcpError::notFound("FILE_NOT_FOUND", format!("无法读取文件：{raw}")))?;
                if !meta.is_file() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "只能附加普通文件"));
                }
                if meta.len() > maxFileAttachmentBytes {
                    return Err(AcpError::bad("ATTACHMENT_TOO_LARGE", "文本文件附件超过 512 KiB 上限"));
                }
                let content = std::fs::read_to_string(&canonical).map_err(|_| {
                    AcpError::bad("FILE_READ_FAILED", format!("仅支持读取 UTF-8 文本文件：{raw}"))
                })?;
                let relStr = canonical
                    .strip_prefix(&baseDir)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .into_owned();
                filePrefix.push_str(&attachedFile(&relStr, &content));
                let name = canonical
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(raw)
                    .to_owned();
                display.push(AcpMessageAttachment {
                    kind: "file".to_owned(),
                    name,
                    path: Some(relStr),
                    mimeType: None,
                });
            }
        }
    }

    let combinedText = if filePrefix.is_empty() {
        text.to_owned()
    } else {
        format!("{filePrefix}{text}")
    };
    if !combinedText.trim().is_empty() {
        blocks.insert(0, json!({ "type": "text", "text": combinedText }));
    }
    Ok((blocks, display))
}

pub(crate) fn writeJsonAtomic(harnessDir: &Path, fileName: &str, bytes: &[u8]) -> Result<(), AcpError> {
    std::fs::create_dir_all(harnessDir).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("创建目录失败：{err}"))
    })?;
    let path = harnessDir.join(fileName);
    let tmp = harnessDir.join(format!("{fileName}.{}.tmp", Uuid::new_v4()));
    std::fs::write(&tmp, bytes).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("写入文件失败：{err}"))
    })?;
    std::fs::rename(&tmp, &path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("保存文件失败：{err}"))
    })?;
    Ok(())
}

fn saveSettings(harnessDir: &Path, settings: &AcpSettings) -> Result<(), AcpError> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|err| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", format!("序列化设置失败：{err}"))
    })?;
    writeJsonAtomic(harnessDir, settingsFileName, &bytes)
}

fn loadHiddenSessions(harnessDir: &Path) -> HashSet<String> {
    let path = harnessDir.join(hiddenFileName);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn saveHiddenSessions(harnessDir: &Path, set: &HashSet<String>) -> Result<(), AcpError> {
    let bytes = serde_json::to_vec_pretty(set).map_err(|_| {
        AcpError::unavailable("SETTINGS_WRITE_FAILED", "序列化隐藏会话失败")
    })?;
    writeJsonAtomic(harnessDir, hiddenFileName, &bytes)
}
