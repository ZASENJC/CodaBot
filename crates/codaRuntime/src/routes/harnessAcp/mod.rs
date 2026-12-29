//! Harness 外部 ACP / 本地内核原生路由（`/api/harness/acp/*`，供专用适配器及桌面 Harness 的通用 ACP 程序使用）。
//!
//! 仅在 `localKernel` feature 下编译（Harness 与 Science 共用）；全部路由（含 GET 与事件流）先过 `devicePolicy`
//! （`relayLocalOnly` + `pairedLocalOnly`），再过严格本机守卫 `guard::strictLocal`（`C-5`）。
//! 会话与状态路由接受可选查询参数 `vendor`（缺省 `agy`，非法值 `400 ACP_VENDOR_INVALID`）选中对应供应商的中枢，
//! 事件流也按供应商分开。

#[cfg(feature = "harness")]
mod handover;
mod kernels;
#[cfg(feature = "harness")]
pub(super) use handover::strip;
pub(super) use kernels::Kernels;

use super::{Caller, Control, Fail, Out, guard};
use crate::{
    events::{self, StreamKind},
    turn::TurnError,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
};
use coda_local_kernel::action::KernelAction;
use coda_local_kernel::acp::{
    AcpError, AcpVendorId, KernelHub, generic::validSessionId,
    api::{
        AcpAuthRequest, AcpCloseSessionRequest, AcpCreateSessionRequest, AcpElicitReplyRequest,
        AcpListSessionsRequest, AcpOpenSessionRequest, AcpPermissionReplyRequest, AcpPromptRequest,
        AcpPromptResponse, AcpSetConfigRequest, AcpSetConfigResponse, AcpSettingsUpdateRequest,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::sync::Arc;

const routeBase: &str = "/api/harness/acp";
const maxBodyBytes: usize = 64 * 1024;
/// Prompt 正文上限：允许附带多张 base64 截图或工作区文件引用。
const maxPromptBytes: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Registry,
    Status,
    Usage,
    SettingsUpdate,
    Auth,
    Logout,
    SessionsList,
    SessionsCreate,
    SessionsOpen,
    SessionsClose,
    SessionConfig,
    SessionPrompt,
    SessionCancel,
    SessionPermission,
    SessionElicit,
    SessionFork,
    SessionAction,
    SessionModelsRefresh,
    Events,
}

fn segments(path: &str) -> Option<Vec<&str>> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with(routeBase) {
        return None;
    }
    let rest = trimmed.get(routeBase.len()..)?.strip_prefix('/')?;
    Some(rest.split('/').collect())
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let parts = segments(path)?;
        let lowerParts: Vec<String> = parts.iter().map(|s| s.to_ascii_lowercase()).collect();
        let refs: Vec<&str> = lowerParts.iter().map(String::as_str).collect();
        Some(match (method.as_str(), refs.as_slice()) {
            ("GET", ["registry"]) => Self::Registry,
            ("GET", ["status"]) => Self::Status,
            ("GET", ["usage"]) => Self::Usage,
            ("PATCH", ["settings"]) => Self::SettingsUpdate,
            ("POST", ["auth"]) => Self::Auth,
            ("POST", ["logout"]) => Self::Logout,
            ("POST", ["sessions", "list"]) => Self::SessionsList,
            ("POST", ["sessions", "create"]) => Self::SessionsCreate,
            ("POST", ["sessions", "open"]) => Self::SessionsOpen,
            ("POST", ["sessions", "close"]) => Self::SessionsClose,
            ("POST", ["sessions", id, "config"]) if validSessionId(id) => Self::SessionConfig,
            ("POST", ["sessions", id, "prompt"]) if validSessionId(id) => Self::SessionPrompt,
            ("POST", ["sessions", id, "cancel"]) if validSessionId(id) => Self::SessionCancel,
            ("POST", ["sessions", id, "permission"]) if validSessionId(id) => {
                Self::SessionPermission
            }
            ("POST", ["sessions", id, "elicit"]) if validSessionId(id) => Self::SessionElicit,
            ("POST", ["sessions", id, "action"]) if validSessionId(id) => Self::SessionAction,
            ("POST", ["sessions", id, "fork"]) if validSessionId(id) => Self::SessionFork,
            ("POST", ["sessions", id, "models", "refresh"]) if validSessionId(id) => {
                Self::SessionModelsRefresh
            }
            ("GET", ["events"]) => Self::Events,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        self != Self::Events
    }

    fn bodyLimit(self) -> usize {
        match self {
            Self::SessionPrompt => maxPromptBytes,
            _ => maxBodyBytes,
        }
    }
}

pub(super) fn acpFail(error: AcpError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: error.message,
        code: error.code.map(str::to_owned),
    }
    .into()
}

fn invalidBody() -> Fail {
    Fail {
        error: TurnError::bad("参数错误"),
        data: Some(Box::new(json!(["请求正文不是有效的参数对象"]))),
    }
}

async fn readBody(parts: &Parts, body: Body, limit: usize) -> Result<Vec<u8>, Fail> {
    let tooLarge =
        || -> Fail { TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大").into() };
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|n| n > limit) {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, limit).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let isJson = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        });
    if !isJson {
        return Err(invalidBody());
    }
    Ok(bytes.to_vec())
}

async fn required<T: DeserializeOwned>(op: Op, parts: &Parts, body: Body) -> Result<T, Fail> {
    jsonBody(parts, body, op.bodyLimit()).await
}

pub(super) async fn jsonBody<T: DeserializeOwned>(parts: &Parts, body: Body, limit: usize) -> Result<T, Fail> {
    let bytes = readBody(parts, body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

fn data(value: &impl Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value)
        .map(Out::Data)
        .map_err(|_| super::unavailable())
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

/// 目录里有远端改过、主人还没审阅的可执行配置或 Agent 指令文件时，不把消息交给内核（externalKernelDesign §4.3）。
/// 外部内核的命令不经过 Coda，又会自己读 `AGENTS.md` 一类的文件，只能在发送之前拦下。
pub(super) fn requireReviewed(control: &Control, directory: &str) -> Result<(), Fail> {
    #[cfg(feature = "harness")]
    if control.harnessHubForGate().is_some_and(|hub| hub.hasSyncReviews(directory)) {
        return Err(acpFail(AcpError::conflict(
            "SYNC_REVIEW_REQUIRED",
            "远端改了可执行配置或 Agent 指令文件，请先审阅再发送",
        )));
    }
    #[cfg(not(feature = "harness"))]
    let _ = (control, directory);
    Ok(())
}

/// 同上，按已打开的会话找目录；会话没打开时交给内核自己报错。
pub(super) fn requireSessionReviewed(control: &Control, hub: &KernelHub, sessionId: &str) -> Result<(), Fail> {
    match hub.locate(sessionId) {
        Some((directory, _)) => requireReviewed(control, &directory),
        None => Ok(()),
    }
}

/// 恢复的 Grok 计划可以从答复直接开始执行或修改。复核当前绑定的工程，拒绝时保留待答卡片。
pub(super) fn ownerElicit(
    control: &Control,
    hub: &KernelHub,
    sessionId: &str,
    request: AcpElicitReplyRequest,
) -> Result<(), Fail> {
    if hub.vendorId() == AcpVendorId::Grok && request.action == "accept" {
        requireSessionReviewed(control, hub, sessionId)?;
    }
    hub.replyElicit(sessionId, request).map_err(acpFail)
}

/// 主人发出一条消息：先过镜像审阅，接着旧 Coda 会话聊的补上旧对话，联调会话还要登记这一轮。
#[cfg_attr(not(feature = "harness"), allow(unused_mut, unused_variables))]
pub(super) async fn ownerPrompt(
    control: &Control,
    hub: &KernelHub,
    vendor: AcpVendorId,
    sessionId: &str,
    mut request: AcpPromptRequest,
) -> Result<AcpPromptResponse, Fail> {
    requireSessionReviewed(control, hub, sessionId)?;
    #[cfg(feature = "harness")]
    if let (Some(file), Some((directory, _))) = (request.continueFrom.take(), hub.locate(sessionId)) {
        request.text = handover::attach(control, &directory, &file, &request.text).await?;
    }
    if matches!(vendor, AcpVendorId::Generic | AcpVendorId::Grok) {
        return hub.promptSession(sessionId, request).await.map_err(acpFail);
    }
    #[cfg(feature = "harness")]
    let turn = (vendor != AcpVendorId::Claude).then(|| super::harnessRemote::ownerTurn(control, hub, vendor, sessionId)).flatten();
    let response = hub.promptSession(sessionId, request).await.map_err(acpFail)?;
    #[cfg(feature = "harness")]
    {
        super::harnessSessions::ownerSpoke(control, &super::harnessSessions::kernelKey(vendor, sessionId));
        if let Some(turn) = turn {
            turn.follow();
        }
    }
    Ok(response)
}

/// 保留原始路径中 `sessionId` 的大小写。
fn sessionIdFromParts(parts: &Parts) -> Result<String, Fail> {
    segments(parts.uri.path())
        .and_then(|list| list.get(1).copied())
        .filter(|id| validSessionId(id))
        .map(str::to_owned)
        .ok_or_else(invalidBody)
}

fn queryFlag<'a>(parts: &'a Parts, key: &str) -> Option<&'a str> {
    parts.uri.query()?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then_some(v)
    })
}

/// 专用适配器按枚举分派，通用 ACP 程序按已确认的登记标识分派。
pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocal(caller)?;
    if op == Op::Registry {
        return control.kernels.registry.list(control).map(Out::Data).map_err(acpFail);
    }
    let key = queryFlag(parts, "vendor").unwrap_or("agy");
    let builtin = AcpVendorId::parseHarness(key);
    let harnessOnly = matches!(builtin, Some(AcpVendorId::Grok | AcpVendorId::Claude));
    if harnessOnly {
        super::harnessKernels::requireHarness(control).map_err(acpFail)?;
    }
    #[cfg(feature = "harness")]
    if let Some(id) = builtin
        && matches!(op, Op::SessionPrompt | Op::SessionConfig | Op::SessionCancel | Op::SessionPermission | Op::SessionElicit | Op::SessionFork | Op::SessionAction | Op::SessionModelsRefresh)
        && control.harnessRelay.hasControl(&super::harnessRelay::kernelKey(id, &sessionIdFromParts(parts)?)) {
        return Err(TurnError::busy("手机正在控制此会话，请先收回控制权").into());
    }
    let registered;
    let hub = if let Some(id) = builtin {
        control.kernels.hub(id, &control.data, control.model.as_ref(), &control.toolkits)
    } else {
        // 只有基础 ACP 路由可访问登记项。整个操作持有读租约，防止更新时旧进程重新启动。
        if matches!(op, Op::SettingsUpdate | Op::Usage | Op::Logout | Op::SessionAction | Op::SessionFork | Op::SessionModelsRefresh) {
            return Err(acpFail(AcpError::bad("ACP_VENDOR_INVALID", "该操作需要专用内核")));
        }
        registered = control.kernels.registry.resolve(control, key).await.map_err(acpFail)?;
        &registered
    };
    match op {
        Op::Registry => unreachable!(),
        Op::Status => {
            let probeConnect = queryFlag(parts, "connect") != Some("0");
            data(&hub.status(probeConnect).await)
        }
        Op::Usage => {
            let force = queryFlag(parts, "force") == Some("1");
            data(&hub.usage(force).await.map_err(acpFail)?)
        }
        Op::SettingsUpdate => {
            let patch: AcpSettingsUpdateRequest = required(op, parts, body).await?;
            data(&hub.updateSettings(patch).await.map_err(acpFail)?)
        }
        Op::Auth => {
            let req: AcpAuthRequest = required(op, parts, body).await?;
            data(&hub.authenticate(req).await.map_err(acpFail)?)
        }
        Op::Logout => {
            data(&hub.logout().await.map_err(acpFail)?)
        }
        Op::SessionsList => {
            let req: AcpListSessionsRequest = required(op, parts, body).await?;
            if harnessOnly || builtin.is_none() {
                requireReviewed(control, &req.directory)?;
            }
            data(&hub.listSessions(req).await.map_err(acpFail)?)
        }
        Op::SessionsCreate => {
            #[derive(serde::Deserialize)]
            struct Create {
                #[serde(flatten)]
                request: AcpCreateSessionRequest,
                #[serde(default)]
                codaModels: bool,
            }
            let Create { request: req, codaModels } = required(op, parts, body).await?;
            if harnessOnly || builtin.is_none() {
                requireReviewed(control, &req.directory)?;
            }
            if codaModels {
                let KernelHub::Acp(acp) = hub else { return Err(invalidBody()) };
                return data(&acp.createOnLane(req, true).await.map_err(acpFail)?);
            }
            data(&hub.createDesktopDraft(req).await.map_err(acpFail)?)
        }
        Op::SessionsOpen => {
            let req: AcpOpenSessionRequest = required(op, parts, body).await?;
            if harnessOnly || builtin.is_none() {
                requireReviewed(control, &req.directory)?;
                if !validSessionId(&req.sessionId) {
                    return Err(invalidBody());
                }
            }
            #[cfg(feature = "harness")]
            if let Some(vendor) = builtin
                && req.mode.as_deref() == Some("draft")
                && control.harnessRelay.hasControl(&super::harnessRelay::kernelKey(vendor, req.sessionId.trim()))
            {
                return Err(TurnError::busy("手机正在控制此会话，请先收回控制权").into());
            }
            data(&hub.openSession(req).await.map_err(acpFail)?)
        }
        Op::SessionsClose => {
            let req: AcpCloseSessionRequest = required(op, parts, body).await?;
            #[cfg(feature = "harness")]
            let key = builtin.map(|vendor| {
                control.harnessRelay.reclaim(&super::harnessRelay::kernelKey(vendor, &req.sessionId));
                super::harnessSessions::kernelKey(vendor, &req.sessionId)
            });
            hub.closeSession(req).await.map_err(acpFail)?;
            #[cfg(feature = "harness")]
            if let Some(key) = key {
                super::harnessSessions::forget(control, &key);
            }
            ok()
        }
        Op::SessionConfig => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpSetConfigRequest = required(op, parts, body).await?;
            if harnessOnly {
                requireSessionReviewed(control, hub, &sid)?;
            }
            if req.configId == "codaToolAccess" {
                requireSessionReviewed(control, hub, &sid)?;
                hub.setToolAccess(&sid, &req.value).map_err(acpFail)?;
                let (detail, _) = hub.relayView(&sid).map_err(acpFail)?;
                return data(&AcpSetConfigResponse { configOptions: detail.configOptions });
            }
            data(&hub.setConfigOption(&sid, req).await.map_err(acpFail)?)
        }
        Op::SessionPrompt => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpPromptRequest = required(op, parts, body).await?;
            data(&ownerPrompt(control, hub, hub.vendorId(), &sid, req).await?)
        }
        Op::SessionCancel => {
            let sid = sessionIdFromParts(parts)?;
            #[cfg(feature = "harness")]
            if let Some(vendor) = builtin {
                super::harnessSessions::ownerStopped(control, &super::harnessSessions::kernelKey(vendor, &sid));
            }
            hub.cancelSession(&sid).await.map_err(acpFail)?;
            ok()
        }
        Op::SessionPermission => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpPermissionReplyRequest = required(op, parts, body).await?;
            let result = hub.relayView(&sid).ok().and_then(|(detail, _)| {
                detail.pendingPermissions.iter().find(|card| card.requestId == req.requestId)
                    .map(|card| crate::permissions::nativeResult(req.optionId.as_deref(), &card.options))
            });
            hub.replyPermission(&sid, req).map_err(acpFail)?;
            if let Some(result) = result {
                crate::permissions::record("Harness", "内核工具", result, "内核授权卡");
            }
            ok()
        }
        Op::SessionElicit => {
            let sid = sessionIdFromParts(parts)?;
            let req: AcpElicitReplyRequest = required(op, parts, body).await?;
            ownerElicit(control, hub, &sid, req)?;
            ok()
        }
        Op::SessionAction => {
            let sid = sessionIdFromParts(parts)?;
            let req: KernelAction = required(op, parts, body).await?;
            if harnessOnly || req.startsWork() {
                requireSessionReviewed(control, hub, &sid)?;
            }
            data(&hub.action(&sid, req).await.map_err(acpFail)?)
        }
        Op::SessionFork => {
            let sid = sessionIdFromParts(parts)?;
            data(&hub.forkSession(&sid).await.map_err(acpFail)?)
        }
        Op::SessionModelsRefresh => {
            let sid = sessionIdFromParts(parts)?;
            hub.refreshModels(&sid).map_err(acpFail)?;
            ok()
        }
        Op::Events => {
            let stream = hub.openStream();
            let streamId = stream.streamId;
            let closer = hub.clone();
            let response = events::pipe(StreamKind::Persistent, stream.lines, move || {
                closer.closeStream(&streamId)
            });
            Ok(Out::Raw(response))
        }
    }
}
