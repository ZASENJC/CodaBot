//! 外部 ACP（Agent Client Protocol）内核中枢（按专用供应商或通用 ACP 登记项实例化）。
//!
//! 其中 Antigravity 适配严格遵循 `docs/harnessAcpDesign.md` 的六条合规红线（`C-1`～`C-6`）：
//! - 仅调用用户本机未修改的官方 `agy acp` 与公开参数白名单；
//! - `initialize.clientInfo` 如实申报产品名（`Coda Harness`，独立 Science App 为 `Coda for Science`），绝不伪装白名单 IDE；
//! - 凭据零接触、零提取、不入钥匙串，认证完全委派 `agy` 官方流程；
//! - 只作为 Harness 会话、Science 单聊与 Bot 单聊的 Agent 内核，绝不接入 `modelProxy` / `offlineProviders`；
//! - 路由层强绑 `strictLocal` + `relayLocalOnly` + `pairedLocalOnly`，仅本机桌面主人可用；
//! - 默认不传 `--dangerously-skip-permissions`（只在主人开启「完全访问」并确认后附加，`A-D12`），遇权限请求必交前端由主人 Allow / Deny；
//! - Coda 的工具包经 ACP 公开字段 `mcpServers` 注入（`A-D11`，见 `inject`）。

pub mod agy;
mod agyLog;
pub mod api;
pub mod dsh;
pub mod dshHost;
pub mod dshLog;
mod dshRouter;
mod dshView;
pub mod claude;
pub mod grok;
pub mod hub;
pub mod inject;
mod live;
pub mod mapper;
pub mod generic;
pub mod process;
mod prompt;
pub mod protocol;
pub(crate) mod stream;
pub(crate) mod timestamp;
pub mod vendor;

pub use hub::{AcpHub, AcpPulseSnapshot};
pub use inject::{BrowserActivitySink, InjectOptions, InjectedServer, LetterGuard, McpInjector};
pub use stream::AcpEventStream;
pub use vendor::{
    AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, SessionFeatures, VendorFeatures, VendorProbe,
    clientName, setClientName,
};

use crate::{
    action::{KernelAction, KernelActionResult},
    scope::{AccessLevel, Confirm, SessionScope, StepAccess},
};

/// 统一的外部内核中枢枚举：供 `coda-runtime` 路由、停服清理与脉搏汇总透明分派至 `AcpHub`（`agy` / `dsh` / `grok` / 通用 ACP）或 `CodexHub`（`codex`）。
#[derive(Clone)]
pub enum KernelHub {
    Acp(std::sync::Arc<AcpHub>),
    Codex(std::sync::Arc<crate::codex::CodexHub>),
}

impl KernelHub {
    /// 读取已绑定连接的会话，不走重新加载、认证或补建连接的路径。
    pub fn relayView(&self, sessionId: &str) -> Result<(api::AcpSessionDetail, bool), AcpError> {
        match self {
            Self::Acp(h) => h.relayView(sessionId),
            Self::Codex(h) => h.relayView(sessionId),
        }
    }

    /// 已打开会话所在的工程目录与所属产品；没有打开时为空。
    pub fn locate(&self, sessionId: &str) -> Option<(String, SessionScope)> {
        match self {
            Self::Acp(h) => h.locate(sessionId),
            Self::Codex(h) => h.locate(sessionId),
        }
    }

    /// 已打开会话现在的标题；没有打开时为空。
    pub fn title(&self, sessionId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.title(sessionId),
            Self::Codex(h) => h.title(sessionId),
        }
    }

    /// 以后要用哪个编号找回这个会话，和现在一样时为空。Codex 新建的会话在本次启动里用草稿编号，之后只认线程 ID；
    /// `dsh` 与 Grok 的会话在工程换文件夹后会换成新编号。
    pub fn lastingId(&self, sessionId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.carriedTo(sessionId),
            Self::Codex(h) => h.lastingId(sessionId),
        }
    }

    pub fn vendorId(&self) -> AcpVendorId {
        match self {
            Self::Acp(h) => h.vendorId(),
            Self::Codex(_) => AcpVendorId::Codex,
        }
    }

    pub fn movedDirectory(&self, sessionId: &str, directory: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.movedDirectory(sessionId, directory),
            Self::Codex(h) => h.movedDirectory(self.lastingId(sessionId).as_deref().unwrap_or(sessionId), directory),
        }
    }

    /// 工程换了文件夹后，让原目录里闲着的进程放开会话。其他内核在新目录打开时自会从旧进程卸下。
    pub async fn releaseProject(&self, directory: &str) {
        if let Self::Codex(hub) = self {
            hub.releaseProject(directory).await;
        }
    }

    /// 这个内核做得到什么；不探测、不启动内核。
    pub fn features(&self) -> VendorFeatures {
        match self {
            Self::Acp(h) => h.features(),
            Self::Codex(h) => h.features(),
        }
    }

    /// 会话当前是否有进行中的回合、回合之外是否还有后台任务在跑。
    pub fn activity(&self, sessionId: &str) -> (bool, bool) {
        match self {
            Self::Acp(h) => h.activity(sessionId),
            Self::Codex(h) => h.activity(sessionId),
        }
    }

    /// 正在跑的那一轮是什么时候开始的，用来分清是不是同一轮；没有在跑时为空。
    pub fn turnStarted(&self, sessionId: &str) -> Option<i64> {
        match self {
            Self::Acp(h) => h.turnStarted(sessionId),
            Self::Codex(h) => h.turnStarted(sessionId),
        }
    }

    /// 远程工具包在这个会话里的租约键；没有注入时为空。
    pub fn remoteLease(&self, sessionId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.remoteLease(sessionId),
            Self::Codex(h) => h.remoteLease(sessionId),
        }
    }

    /// 会话收到了远端来信：之后的授权卡按读过不可信内容处理，工具包的调用在护栏失效前都要过它。
    /// 返回会话当前的工具授权；没有注入工具包时为空。
    pub fn guardLetter(&self, sessionId: &str, guard: std::sync::Weak<dyn LetterGuard>) -> Option<String> {
        match self {
            Self::Acp(h) => h.guardLetter(sessionId, guard),
            Self::Codex(h) => h.guardLetter(sessionId, guard),
        }
    }

    pub fn toolsFull(&self, sessionId: &str) -> bool {
        match self {
            Self::Acp(h) => h.toolsFull(sessionId),
            Self::Codex(h) => h.toolsFull(sessionId),
        }
    }

    pub fn setToolAccess(&self, sessionId: &str, value: &str) -> Result<(), AcpError> {
        let full = match value {
            "auto" => false,
            "full" => true,
            _ => return Err(AcpError::bad("ACP_CONFIG_FAILED", "未知的 Coda 工具授权")),
        };
        match self {
            Self::Acp(h) => h.setToolAccess(sessionId, full),
            Self::Codex(h) => h.setToolAccess(sessionId, full),
        }
    }

    /// 组合授权属于哪个会话。
    pub fn sessionByGrant(&self, grantId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.sessionByGrant(grantId),
            Self::Codex(h) => h.sessionByGrant(grantId),
        }
    }

    /// 会话读过不可信内容：收到过远端来信，收下过这类会话的消息，或用工具包读过。
    pub fn sessionTainted(&self, sessionId: &str) -> bool {
        match self {
            Self::Acp(h) => h.sessionTainted(sessionId),
            Self::Codex(h) => h.sessionTainted(sessionId),
        }
    }

    /// 把会话和它的工具包授权标记为读过不可信内容，换了授权也保留。
    pub fn taintSession(&self, sessionId: &str) {
        match self {
            Self::Acp(h) => h.taintSession(sessionId),
            Self::Codex(h) => h.taintSession(sessionId),
        }
    }

    /// 会话现在实际生效的权限档位，处理来信或其他会话的消息期间是降低后的那一档。那一轮已经结束、只等恢复时按恢复后的算：
    /// 接着开始的回合不能指望它还没恢复。会话没打开，或用着认不出的自定义权限时为空：作为发起方按逐项确认，作为收件方要先降权。
    pub fn accessLevel(&self, sessionId: &str) -> Option<AccessLevel> {
        match self {
            Self::Acp(h) => h.accessLevel(sessionId),
            Self::Codex(h) => h.accessLevel(sessionId),
        }
    }

    /// 会话正锁着权限处理远端来信或其他会话的消息，或刚处理完、权限还没恢复。
    pub fn held(&self, sessionId: &str) -> bool {
        match self {
            Self::Acp(h) => h.held(sessionId),
            Self::Codex(h) => h.held(sessionId),
        }
    }

    /// 投递远端来信前切到逐项确认并锁定，返回这封来信的凭据，之后用 [`Self::releaseAsk`] 恢复。会话正忙或切不过去就报错。
    pub async fn holdAsk(&self, sessionId: &str) -> Result<uuid::Uuid, AcpError> {
        self.hold(sessionId, Confirm::Letter).await
    }

    /// 处理其他会话的消息前，把会话降到不高于 `level` 的最高一档并锁定，返回凭据，之后用 [`Self::releaseAsk`] 恢复。
    /// 会话正忙时报 `ACP_TURN_RUNNING`；内核不能临时降权、现在降不下来或切不过去时报其他错误，会话保持原样。
    pub async fn holdAt(&self, sessionId: &str, level: AccessLevel) -> Result<uuid::Uuid, AcpError> {
        // 没有比完全访问更高的档位，不用降，也就没有要恢复的。
        if level == AccessLevel::Full {
            return Ok(uuid::Uuid::new_v4());
        }
        if !self.features().sessions.lower {
            let name = self.vendorId().displayName();
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", format!("{name} 不能临时降低权限")));
        }
        self.hold(sessionId, Confirm::Peer(level)).await
    }

    async fn hold(&self, sessionId: &str, confirm: Confirm) -> Result<uuid::Uuid, AcpError> {
        // 只读的子会话换成逐项确认反而是放宽，也就处理不了要逐项确认的消息。
        if self.stepAccess(sessionId) == Some(StepAccess::ReadOnly) {
            return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "这个会话由工作流设为只读"));
        }
        match self {
            Self::Acp(h) => h.hold(sessionId, confirm).await,
            Self::Codex(h) => h.hold(sessionId, confirm).await,
        }
    }

    /// 恢复锁定之前的权限。来信或消息引出的活动还没停下，或没恢复成功时报错，权限保持锁定的那一档，过会儿再调用。
    pub async fn releaseAsk(&self, sessionId: &str, letter: uuid::Uuid) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.releaseAsk(sessionId, letter).await,
            Self::Codex(h) => h.releaseAsk(sessionId, letter).await,
        }
    }

    /// 这个会话是工作流代开的。会话没打开时也认得。
    pub fn isStep(&self, sessionId: &str) -> bool {
        self.stepAccess(sessionId).is_some()
    }

    fn stepAccess(&self, sessionId: &str) -> Option<StepAccess> {
        match self {
            Self::Acp(h) => h.stepAccess(sessionId),
            Self::Codex(h) => h.stepAccess(sessionId),
        }
    }

    /// 最近一轮的失败原因；新回合开始后为空。
    pub fn turnError(&self, sessionId: &str) -> Option<String> {
        match self {
            Self::Acp(h) => h.turnError(sessionId),
            Self::Codex(h) => h.turnError(sessionId),
        }
    }

    pub fn openStream(&self) -> AcpEventStream {
        match self {
            Self::Acp(h) => h.openStream(),
            Self::Codex(h) => h.openStream(),
        }
    }

    /// 只收一个会话的事件；宿主代发回合（Science 单聊、联调来信）用它跟到回合结束。
    pub fn openSessionStream(&self, sessionId: &str) -> AcpEventStream {
        match self {
            Self::Acp(h) => h.openSessionStream(sessionId),
            Self::Codex(h) => h.openSessionStream(sessionId),
        }
    }

    pub fn closeStream(&self, streamId: &str) {
        match self {
            Self::Acp(h) => h.closeStream(streamId),
            Self::Codex(h) => h.closeStream(streamId),
        }
    }

    pub async fn status(&self, probeConnect: bool) -> api::AcpStatusResponse {
        match self {
            Self::Acp(h) => h.status(probeConnect).await,
            Self::Codex(h) => h.status(probeConnect).await,
        }
    }

    pub async fn usage(&self, force: bool) -> Result<crate::quota::AccountQuota, AcpError> {
        match self {
            Self::Acp(h) => h.usage(force).await,
            Self::Codex(h) => h.usage(force).await,
        }
    }

    pub async fn updateSettings(
        &self,
        patch: api::AcpSettingsUpdateRequest,
    ) -> Result<api::AcpStatusResponse, AcpError> {
        match self {
            Self::Acp(h) => h.updateSettings(patch).await,
            Self::Codex(h) => h.updateSettings(patch).await,
        }
    }

    pub async fn authenticate(
        &self,
        req: api::AcpAuthRequest,
    ) -> Result<api::AcpAuthResponse, AcpError> {
        match self {
            Self::Acp(h) => h.authenticate(req).await,
            Self::Codex(h) => h.authenticate(req).await,
        }
    }

    pub async fn logout(&self) -> Result<api::AcpStatusResponse, AcpError> {
        match self {
            Self::Acp(h) => h.logout().await,
            Self::Codex(h) => h.logout().await,
        }
    }

    pub async fn listSessions(
        &self,
        req: api::AcpListSessionsRequest,
    ) -> Result<api::AcpListSessionsResponse, AcpError> {
        match self {
            Self::Acp(h) => h.listSessions(req).await,
            Self::Codex(h) => h.listSessions(req).await,
        }
    }

    pub async fn createSession(
        &self,
        req: api::AcpCreateSessionRequest,
    ) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.createSession(req).await,
            Self::Codex(h) => h.createSession(req, false).await,
        }
    }

    /// 只有电脑端 Harness 主动新建的对话使用电脑上确认的工程权限。
    pub async fn createDesktopDraft(
        &self,
        req: api::AcpCreateSessionRequest,
    ) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Codex(h) => h.createSession(req, true).await,
            Self::Acp(h) => h.createSession(req).await,
        }
    }

    pub async fn openSession(
        &self,
        req: api::AcpOpenSessionRequest,
    ) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.openSession(req).await,
            Self::Codex(h) => h.openSession(req).await,
        }
    }

    pub async fn closeSession(&self, req: api::AcpCloseSessionRequest) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.closeSession(req).await,
            Self::Codex(h) => h.closeSession(req).await,
        }
    }

    pub async fn setConfigOption(
        &self,
        sessionId: &str,
        req: api::AcpSetConfigRequest,
    ) -> Result<api::AcpSetConfigResponse, AcpError> {
        match self {
            Self::Acp(h) => h.setConfigOption(sessionId, req).await,
            Self::Codex(h) => h.setConfigOption(sessionId, req).await,
        }
    }

    pub fn refreshModels(&self, sessionId: &str) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.refreshModels(sessionId),
            Self::Codex(h) => h.refreshModels(sessionId),
        }
    }

    pub async fn promptSession(
        &self,
        sessionId: &str,
        req: api::AcpPromptRequest,
    ) -> Result<api::AcpPromptResponse, AcpError> {
        match self {
            Self::Acp(h) => h.promptSession(sessionId, req).await,
            Self::Codex(h) => h.promptSession(sessionId, req).await,
        }
    }

    pub async fn cancelSession(&self, sessionId: &str) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.cancelSession(sessionId).await,
            Self::Codex(h) => h.cancelSession(sessionId).await,
        }
    }

    pub fn replyPermission(
        &self,
        sessionId: &str,
        req: api::AcpPermissionReplyRequest,
    ) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.replyPermission(sessionId, req),
            Self::Codex(h) => h.replyPermission(sessionId, req),
        }
    }

    pub fn replyElicit(
        &self,
        sessionId: &str,
        req: api::AcpElicitReplyRequest,
    ) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.replyElicit(sessionId, req),
            Self::Codex(h) => h.replyElicit(sessionId, req),
        }
    }

    pub async fn forkSession(&self, sessionId: &str) -> Result<api::AcpSessionDetail, AcpError> {
        match self {
            Self::Acp(h) => h.forkSession(sessionId).await,
            Self::Codex(h) => h.forkSession(sessionId, None).await,
        }
    }

    /// 内核操作（斜杠命令面板、菜单与列表按钮）。内核没有的操作报「不支持」。
    pub async fn action(&self, sessionId: &str, action: KernelAction) -> Result<KernelActionResult, AcpError> {
        match self {
            Self::Acp(h) => h.action(sessionId, action).await,
            Self::Codex(h) => h.action(sessionId, action).await,
        }
    }

    pub async fn releaseIdle(&self) -> Result<(), AcpError> {
        match self {
            Self::Acp(h) => h.releaseIdle().await,
            Self::Codex(h) => h.releaseIdle().await,
        }
    }

    pub async fn reprobe(&self) -> api::AcpStatusResponse {
        match self {
            Self::Acp(h) => h.reprobe().await,
            Self::Codex(h) => h.reprobe().await,
        }
    }

    pub async fn shutdown(&self) {
        match self {
            Self::Acp(h) => h.shutdown().await,
            Self::Codex(h) => h.shutdown().await,
        }
    }

    pub fn pulseSnapshot(&self) -> AcpPulseSnapshot {
        match self {
            Self::Acp(h) => h.pulseSnapshot(),
            Self::Codex(h) => h.pulseSnapshot(),
        }
    }
}

/// ACP 中枢错误，映射到原生路由 `{ code, data: { code }, message }` 信封。
#[derive(Debug, Clone)]
pub struct AcpError {
    pub status: u16,
    pub code: Option<&'static str>,
    pub message: String,
}

impl AcpError {
    /// 旧会话确实续接不了，可以换新会话。连接失败、超时、未登录等过会儿就能恢复的不算，换了会丢掉还能用的会话。
    pub fn sessionGone(&self) -> bool {
        self.status == 404
            || matches!(self.code, Some("ACP_SESSION_INVALID" | "ACP_OPEN_FAILED" | "ACP_SESSION_NOT_FOUND"))
    }

    pub fn bad(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn authRequired(message: impl Into<String>) -> Self {
        Self {
            status: 401,
            code: Some("ACP_AUTH_REQUIRED"),
            message: message.into(),
        }
    }

    /// 当前供应商不支持的操作（如 `dsh` 的额度与认证）。
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: Some("ACP_UNSUPPORTED"),
            message: message.into(),
        }
    }

    pub fn notFound(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 409,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 503,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn badGateway(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 502,
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            status: 504,
            code: Some("ACP_TIMEOUT"),
            message: message.into(),
        }
    }
}
