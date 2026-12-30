//! Harness 受控浏览器工具包（`coda-browser`，仅桌面 + `localKernel` feature）：
//! 复用宿主原生 `NativeBrowserBridge` 与 `browserProtocol` 参数校验/结果规范化，
//! 在本机内核建会话与载入会话时经公开字段 `mcpServers` 注入随会话签发的 stdio MCP 条目（令牌前缀 `coda_brt_`），
//! 会话结束、重装或断连时吊销授权并关闭该会话启动的受控浏览器进程；
//! 网页内容即污点：调用浏览器读取/交互后自动标记该会话污点，使内核后续的本机工具权限卡带 `tainted` 提示。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    browserProtocol::{browserPrompt, browserTool},
    builtinTools::{self, BrowserTurnCall, callKernelBrowser, hostFailure},
    desktop::DesktopHost,
    executors::browser::{BrowserOwner, NativeBrowserBridge},
    mcpServer::{
        CallContext, SourceFuture, ToolSource,
        access::{GrantAdmission, GrantAuthority},
    },
    grantToken::{hashToken, newToken, sameHash},
};
use coda_contracts::{HostBrowserInput, HostBrowserInputAction, HostFailure};
use coda_local_kernel::acp::BrowserActivitySink;
use coda_host::{BoxFuture, BrowserBridge, BrowserContext};
use parking_lot::Mutex;
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult,
        ReadResourceResult,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

/// 作用域授权令牌前缀（`/mcp` 认证按前缀分派给 `BrowserToolkit`，与 `coda_hrt_` / `coda_wst_` 互不重叠）。
pub(crate) const tokenPrefix: &str = "coda_brt_";
/// 交给 stdio 桥的令牌环境变量名。
const tokenEnv: &str = "CODA_BROWSER_TOKEN";
/// ACP 注入的 MCP 服务器名。
const serverName: &str = "coda-browser";
/// 内存态 ACP 授权上限，避免异常重试导致无限增长。空闲时从内核卸下的会话也留着授权，要按打开过的会话数留足。
const maxGrants: usize = 512;

pub(crate) type BrowserModelLookup = Arc<dyn Fn(&str) -> Option<builtinTools::BrowserModel> + Send + Sync>;

pub(crate) type AccessLookup = Arc<dyn Fn(&str) -> bool + Send + Sync>;

struct BrowserGrant {
    #[cfg_attr(not(feature = "harness"), allow(dead_code))]
    toolsFull: AccessLookup,
    guide: &'static str,
    parentGrant: String,
    sessionModel: BrowserModelLookup,
    // 同一授权下多步任务与单步调用顺序执行。人工接管仍直接走宿主。
    actions: tokio::sync::Mutex<()>,
    grantId: String,
    owner: BrowserOwner,
    tokenHash: String,
    revoked: CancellationToken,
    tainted: AtomicBool,
    /// 会话正在处理远端来信时的护栏。
    #[cfg(feature = "harness")]
    letter: crate::kernelToolkit::letter::LetterSlot,
}

impl BrowserGrant {
    fn markTainted(&self) {
        self.tainted.store(true, Ordering::Relaxed);
    }

    fn isTainted(&self) -> bool {
        self.tainted.load(Ordering::Relaxed)
    }
}

pub(crate) struct BrowserToolkit {
    host: Weak<DesktopHost>,
    grants: Mutex<HashMap<String, Arc<BrowserGrant>>>,
    activitySinks: Mutex<Vec<BrowserActivitySink>>,
    me: Weak<BrowserToolkit>,
}

impl BrowserToolkit {
    pub(crate) fn new(host: Weak<DesktopHost>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            grants: Mutex::new(HashMap::new()),
            activitySinks: Mutex::new(Vec::new()),
            me: me.clone(),
        })
    }

    /// 追加浏览器会话活动回调（供 `AcpHub` 在主代理或子代理调用 `coda-browser` 时实时同步浏览器会话 ID）。
    /// agy 与 dsh 各有一个中枢共用本单例，每个中枢的回调只认自己签发的授权，所以要全部保留、逐个通知。
    pub(crate) fn addActivitySink(&self, sink: BrowserActivitySink) {
        self.activitySinks.lock().push(sink);
    }

    fn emitActivity(&self, grantId: &str, browserSessionId: Option<String>) {
        let sinks = self.activitySinks.lock().clone();
        for sink in sinks {
            sink(grantId, browserSessionId.clone());
        }
    }

    fn bridge(&self) -> Option<Arc<NativeBrowserBridge>> {
        self.host.upgrade()?.activeToolkit().ok()?.target.browser()
    }

    /// 新操作检查本机来源、实时开关和执行器。停用后仍要允许撤销旧会话并清理进程。
    pub(crate) fn isAvailable(&self) -> bool {
        self.host.upgrade().is_some_and(|host| {
            !host.isMobile() && builtinTools::isEnabled(host.dataDir(), "browser")
        }) && self.bridge().is_some()
    }

    /// 为本机内核会话签发 `coda-browser` 注入条目：返回 `(grantId, mcpServers 条目)`；浏览器不可用或入口未就绪时为 `None`。
    pub(crate) fn issueAcp(
        &self,
        cwd: &str,
        parentGrant: &str,
        sessionModel: BrowserModelLookup,
        toolsFull: AccessLookup,
        delegation: Option<&'static str>,
    ) -> Option<(String, Value)> {
        if !self.isAvailable() {
            return None;
        }
        let host = self.host.upgrade()?;
        let port = host.activeToolkit().ok()?.target.port()?;
        let entry = crate::mcpServer::StdioEntry::currentExe()?;
        let token = newToken(tokenPrefix)?;
        let grantId = format!("brt_{}", uuid::Uuid::new_v4().simple());
        let workspaceDir = coda_local_kernel::validateCodingDirectory(cwd).ok()?;
        let grant = Arc::new(BrowserGrant {
            guide: builtinTools::browserGuide(&host, delegation),
            parentGrant: parentGrant.to_owned(),
            sessionModel,
            toolsFull,
            actions: tokio::sync::Mutex::new(()),
            grantId: grantId.clone(),
            owner: BrowserOwner {
                workspaceId: Some(workspaceDir.to_str()?.to_owned()),
                ownerSessionId: format!("acp-browser:{grantId}"),
            },
            tokenHash: hashToken(&token),
            revoked: CancellationToken::new(),
            tainted: AtomicBool::new(false),
            #[cfg(feature = "harness")]
            letter: Default::default(),
        });
        {
            let mut map = self.grants.lock();
            if map.len() >= maxGrants {
                return None;
            }
            map.insert(grantId.clone(), grant);
        }
        let mut args = entry.args;
        args.extend([
            "--url".to_owned(),
            format!("http://127.0.0.1:{port}/mcp"),
            "--token-env".to_owned(),
            tokenEnv.to_owned(),
        ]);
        let server = json!({
            "name": serverName,
            "command": entry.command.to_string_lossy(),
            "args": args,
            "env": [{ "name": tokenEnv, "value": token.as_str() }],
        });
        Some((grantId, server))
    }

    pub(crate) fn revokeGrant(&self, grantId: &str) {
        let Some(grant) = self.grants.lock().remove(grantId) else {
            return;
        };
        grant.revoked.cancel();
        self.emitActivity(grantId, None);
        if let Some(bridge) = self.bridge()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let owner = grant.owner.clone();
            handle.spawn(async move {
                bridge.closeOwner(&owner).await;
            });
        }
    }

    #[cfg(feature = "harness")]
    pub(crate) fn tool(&self, grantId: &str) -> Option<rmcp::model::Tool> {
        let guide = self.grants.lock().get(grantId)?.guide;
        Some(browserTool(guide))
    }

    pub(crate) fn grantTainted(&self, grantId: &str) -> bool {
        self.grants
            .lock()
            .get(grantId)
            .is_some_and(|grant| grant.isTainted())
    }

    #[cfg(feature = "harness")]
    pub(crate) fn guardLetter(&self, grantId: &str, guard: Weak<dyn coda_local_kernel::acp::LetterGuard>) {
        if let Some(grant) = self.grants.lock().get(grantId) {
            grant.letter.set(guard);
        }
    }

    /// 停服：吊销全部内存态 ACP 浏览器授权并取消在途调用。
    pub(crate) fn shutdown(&self) {
        let drained: Vec<Arc<BrowserGrant>> = self
            .grants
            .lock()
            .drain()
            .map(|(_, grant)| grant)
            .collect();
        for grant in drained {
            grant.revoked.cancel();
        }
    }

    fn resolveToken(&self, token: &str) -> Option<Arc<BrowserGrant>> {
        if !token.starts_with(tokenPrefix) {
            return None;
        }
        let digest = hashToken(token);
        self.grants
            .lock()
            .values()
            .find(|grant| !grant.revoked.is_cancelled() && sameHash(&grant.tokenHash, &digest))
            .cloned()
    }
}

impl GrantAuthority for BrowserToolkit {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        if !self.isAvailable() {
            return None;
        }
        let grant = self.resolveToken(token)?;
        let toolkit = self.me.upgrade()?;
        Some(GrantAdmission {
            grantId: grant.grantId.clone(),
            revoked: grant.revoked.clone(),
            source: Arc::new(BrowserMcpSource { toolkit, grant }),
        })
    }
}

fn errorResult(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

struct BrowserMcpSource {
    toolkit: Arc<BrowserToolkit>,
    grant: Arc<BrowserGrant>,
}

impl BrowserMcpSource {
    #[cfg(feature = "harness")]
    async fn review(&self, args: &JsonObject) -> Result<(), HostFailure> {
        if !self.grant.letter.review("网页", args, &self.grant.revoked).await {
            return Err(builtinTools::forbidden(crate::kernelToolkit::letter::deniedText));
        }
        Ok(())
    }

    async fn execute(
        &self,
        arguments: JsonObject,
        cancel: &CancellationToken,
    ) -> Result<coda_contracts::KernelToolResult, HostFailure> {
        let task = arguments.get("action").and_then(Value::as_str) == Some("task");
        let model = task.then(|| (self.grant.sessionModel)(&self.grant.parentGrant)).flatten();
        let _turn = self.grant.actions.lock().await;
        let host = self.toolkit.host.upgrade().filter(|_| self.toolkit.isAvailable())
            .ok_or_else(|| builtinTools::forbidden("受控浏览器工具已在设置中禁用或当前不可用"))?;
        let context = BrowserContext {
            instanceId: "browser".to_owned(),
            pluginId: "browser".to_owned(),
            callId: uuid::Uuid::new_v4().to_string(),
            workspaceId: self.grant.owner.workspaceId.clone(),
            ownerSessionId: self.grant.owner.ownerSessionId.clone(),
            isOwner: true,
            restricted: false,
            mobile: false,
        };
        let conf = host.settings().map_err(|_| builtinTools::forbidden("读取浏览器权限失败"))?;
        let required = crate::permissions::Rules::requiresCard(&conf, "browser")
            .map_err(builtinTools::forbidden)?;
        #[cfg(not(feature = "harness"))]
        if required {
            return Err(builtinTools::forbidden("浏览器操作需要主人逐次确认"));
        }
        #[cfg(feature = "harness")]
        {
            if task {
                self.review(&arguments).await?;
            }
            if required || (task && !(self.grant.toolsFull)(&self.grant.parentGrant)) {
                let hub = host.activeToolkit().map_err(|_| builtinTools::forbidden("浏览器授权不可用"))?.target.hub();
                let ask = coda_harness::remote::toolkit::ApprovalAsk {
                    source: "Coda 浏览器".to_owned(),
                    title: "浏览器操作".to_owned(),
                    question: if task { "允许浏览器调用模型连续操作网页吗？" } else { "允许这次浏览器操作吗？" }.to_owned(),
                    options: vec!["允许".to_owned(), "拒绝".to_owned()],
                    toolArgs: crate::approval::redactSecrets(&Value::Object(arguments.clone())),
                };
                let approvals = hub.toolkitApprovals();
                let answer = tokio::select! {
                    _ = cancel.cancelled() => return Err(builtinTools::cancelledFailure()),
                    _ = self.grant.revoked.cancelled() => return Err(builtinTools::cancelledFailure()),
                    answer = approvals.ask(ask) => answer,
                };
                if answer.as_deref().ok() != Some("允许") {
                    return Err(builtinTools::forbidden("浏览器任务未获授权"));
                }
            }
        }
        let call = BrowserTurnCall {
            bridge: self,
            context: &context,
            turnGuard: None,
            asker: None,
            cancel,
        };
        let output = callKernelBrowser(&host, model.as_ref(), call, arguments).await?;
        Ok(crate::approval::redactResult(output.result))
    }
}

/// 主调用和控制器的每一步都在授权内执行。只有宿主实际返回的会话能驱动预览。
impl BrowserBridge for BrowserMcpSource {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            #[cfg(feature = "harness")]
            {
                let mut args: JsonObject = input.args.iter()
                    .map(|(key, value)| (key.clone(), value.0.clone())).collect();
                args.insert("action".into(), json!(input.action));
                if let Some(id) = &input.session {
                    args.insert("browserSessionId".into(), json!(id));
                }
                self.review(&args).await?;
            }
            if self.grant.revoked.is_cancelled() || !self.toolkit.isAvailable() {
                return Err(builtinTools::forbidden("受控浏览器授权已结束或工具已停用"));
            }
            let bridge = self.toolkit.bridge()
                .ok_or_else(|| hostFailure(503, "SERVICE_UNAVAILABLE", "本机受控浏览器尚未就绪"))?;
            if input.action != HostBrowserInputAction::Close {
                self.grant.markTainted();
            }
            let raw = bridge.call(context, input).await?;
            if self.grant.revoked.is_cancelled() {
                return Err(builtinTools::cancelledFailure());
            }
            if extractRawBrowserStatus(&raw).as_deref() == Some("closed") {
                self.toolkit.emitActivity(&self.grant.grantId, None);
            } else if let Some(id) = extractRawBrowserSessionId(&raw) {
                self.toolkit.emitActivity(&self.grant.grantId, Some(id));
            }
            Ok(raw)
        })
    }
}

impl ToolSource for BrowserMcpSource {
    fn instructions(&self) -> Option<String> {
        Some(format!("{}\n\n{browserPrompt}", self.grant.guide))
    }

    fn listTools(&self, _context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            if !self.toolkit.isAvailable() {
                return Ok(ListToolsResult::default());
            }
            Ok(ListToolsResult {
                tools: vec![browserTool(self.grant.guide)],
                ..Default::default()
            })
        })
    }

    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            if name != "browser" {
                return Err(ErrorData::invalid_params(
                    format!("工具不存在或不在本次授权内：{name}"),
                    None,
                ));
            }
            let cancel = self.grant.revoked.child_token();
            let _guard = cancel.clone().drop_guard();
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(errorResult("浏览器操作已取消 (CANCELLED)")),
                _ = context.ended.cancelled() => return Ok(errorResult("浏览器会话已结束 (CANCELLED)")),
                result = tokio::time::timeout(
                    crate::browserProtocol::browserTimeout,
                    self.execute(arguments, &cancel),
                ) => result,
            };
            let output = match result {
                Ok(Ok(result)) => result,
                Ok(Err(failure)) => return Ok(errorResult(format!(
                    "{} ({})", failure.message, failure.code.as_str()
                ))),
                Err(_) => return Ok(errorResult("浏览器操作超时，请先核实页面状态 (TIMEOUT)")),
            };
            let value = serde_json::to_value(output)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            Ok(crate::mcpServer::toMcpCallToolResult(value))
        })
    }

    fn listResources(&self, _context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async move { Ok(ListResourcesResult::default()) })
    }

    fn readResource(
        &self,
        uri: String,
        _context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move {
            Err(ErrorData::resource_not_found(
                format!("资源不存在：{uri}"),
                None,
            ))
        })
    }
}

fn extractRawBrowserSessionId(raw: &Value) -> Option<String> {
    raw.get("details")
        .and_then(|d| d.get("browserSessionId"))
        .or_else(|| raw.get("browserSessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn extractRawBrowserStatus(raw: &Value) -> Option<String> {
    raw.get("details")
        .and_then(|d| d.get("status"))
        .or_else(|| raw.get("status"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}
