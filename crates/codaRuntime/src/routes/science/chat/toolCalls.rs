//! 论文工具包在本回合的执行：先记一条运行中的工具，经审查与授权后执行，统一记回合护栏并脱敏，结果交回内核。
use super::*;
use crate::{approval::ApprovedCall, kernelToolkit::science::TurnTools};
use coda_science::tools::ScienceToolContext;
use rmcp::model::JsonObject;

/// 执行方交给回合记录的内容。与内核事件排在同一条队伍里，页面上的先后才对得上。
pub(super) enum Record {
    Tool(Value),
    Event(Value),
    /// 审查通道失效，整个回合必须终止。
    Stop(String),
}

pub(super) struct Toolbox {
    pub dir: PathBuf,
    pub sessionId: String,
    pub context: ScienceToolContext,
    pub authority: crate::model::ModelAuthority,
    pub local: bool,
    pub memory: Option<ScienceWorkspaceMemory>,
    pub browser: Option<Arc<dyn BrowserBridge>>,
    pub desktop: Arc<crate::desktop::DesktopHost>,
    pub browserModel: Option<crate::builtinTools::BrowserModel>,
    pub browserActions: tokio::sync::Mutex<()>,
    pub asker: Option<Arc<dyn Asker>>,
    pub approval: TurnApproval,
    pub records: mpsc::UnboundedSender<Record>,
    pub cancel: CancellationToken,
}

// 策略拒绝和工具故障交回模型，审查通道失效则必须终止整个回合。
enum Failure {
    Report(String),
    Stop(String),
}

fn textToolResult(outcome: Result<Value, String>) -> anyhow::Result<KernelToolResult> {
    let wire = match outcome {
        Ok(value) => {
            let text = serde_json::to_string(&value)?;
            json!({ "content": [{ "type": "text", "text": text }], "details": value })
        }
        Err(message) => {
            json!({ "content": [{ "type": "text", "text": message }], "isError": true })
        }
    };
    toolResult(wire)
}

fn toolResultText(result: &KernelToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|part| match part {
            KernelContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 排队和等待主人授权期间都可能停用浏览器，每个实际动作之前重新核对。
impl BrowserBridge for Toolbox {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: coda_contracts::HostBrowserInput,
    ) -> coda_host::BoxFuture<'a, Result<Value, coda_contracts::HostFailure>> {
        Box::pin(async move {
            let bridge = self.activeBrowser()?;
            bridge.call(context, input).await
        })
    }
}

impl Toolbox {
    fn activeBrowser(&self) -> Result<&dyn BrowserBridge, coda_contracts::HostFailure> {
        if self.cancel.is_cancelled() {
            return Err(crate::builtinTools::cancelledFailure());
        }
        self.browser.as_deref().filter(|_| {
            self.local && !self.desktop.isMobile()
                && crate::builtinTools::isEnabled(self.desktop.dataDir(), "browser")
        }).ok_or_else(|| crate::builtinTools::forbidden("受控浏览器当前不可用"))
    }

    async fn memory(&self, approved: &ApprovedCall) -> anyhow::Result<KernelToolResult> {
        let Some((store, context, _)) = &self.memory else {
            return textToolResult(Err("当前论文工作区记忆未启用".into()));
        };
        let embedder = store.embedderFor(&self.authority, self.local).await.ok().flatten();
        let result = store
            .execute(context, approved.params().clone(), embedder)
            .await
            .map(|mut value| {
                value
                    .get_mut("details")
                    .map(Value::take)
                    .unwrap_or_default()
            })
            .map_err(|error| error.message);
        if result.is_ok() {
            store.spawnIndexMemories(
                &self.authority,
                self.local,
                context.leaseClient().map(str::to_owned),
            );
        }
        textToolResult(result)
    }

    async fn browser(
        &self,
        callId: &str,
        approved: &ApprovedCall,
        cancel: &CancellationToken,
    ) -> anyhow::Result<KernelToolResult> {
        let _action = self.browserActions.lock().await;
        if let Err(failure) = self.activeBrowser() {
            return hostFailureToResult(&failure);
        }
        // 与 Coda 按工作区、会话隔离。停止或断页时优先取消进行中的操作。
        let context = BrowserContext {
            instanceId: "browser".to_owned(),
            pluginId: "browser".to_owned(),
            callId: callId.to_owned(),
            workspaceId: Some(self.dir.to_string_lossy().into_owned()),
            ownerSessionId: format!("science:{}", self.sessionId),
            isOwner: true,
            restricted: false,
            mobile: false,
        };
        let guard = approved.turnGuard();
        let args = approved.params().as_object().cloned().unwrap_or_default();
        let pending = callKernelBrowser(
            &self.desktop,
            self.browserModel.as_ref(),
            BrowserTurnCall {
                bridge: self,
                context: &context,
                turnGuard: Some(&guard),
                asker: self.asker.as_ref(),
                cancel,
            },
            args,
        );
        tokio::select! {
            biased;
            _ = cancel.cancelled() => textToolResult(Err("浏览器操作已取消".to_owned())),
            res = tokio::time::timeout(crate::browserProtocol::browserTimeout, pending) => match res {
                Ok(Ok(output)) => Ok(output.result),
                Ok(Err(failure)) => hostFailureToResult(&failure),
                Err(_) => textToolResult(Err("浏览器操作超时，请先核实页面状态 (TIMEOUT)".to_owned())),
            },
        }
    }

    async fn execute(&self, call: &ToolCall, cancel: &CancellationToken) -> Result<KernelToolResult, Failure> {
        validateLocalOwnerScienceTool(self.local, &call.name, &call.params)
            .map_err(|message| Failure::Report(message.to_owned()))?;
        let approved = self
            .approval
            .review(call, cancel)
            .await
            .and_then(|()| self.approval.take(call))
            .map_err(|denied| {
                if denied.isToolError() {
                    Failure::Report(denied.to_string())
                } else {
                    Failure::Stop(denied.to_string())
                }
            })?;
        approved
            .checkActive()
            .map_err(|denied| Failure::Stop(denied.to_string()))?;
        let raw = match call.name.as_str() {
            "memory" => self.memory(&approved).await,
            "browser" => self.browser(&call.toolCallId, &approved, cancel).await,
            _ => textToolResult(
                executeScienceTool(
                    &self.context,
                    ToolCatalogMode::ScienceWorkspace,
                    &call.name,
                    approved.params(),
                    cancel,
                )
                .await
                .map_err(|err| err.message),
            ),
        };
        // 所有成功返回的工具结果（含工具自身错误）在这里统一记账和脱敏一次。
        raw.map(|result| approved.finish(result, false))
            .map_err(|e| Failure::Report(e.to_string()))
    }
}

#[async_trait]
impl TurnTools for Toolbox {
    async fn call(&self, name: String, args: JsonObject, outer: &CancellationToken) -> anyhow::Result<KernelToolResult> {
        let call = ToolCall {
            toolCallId: Uuid::new_v4().to_string(),
            name,
            label: None,
            params: Value::Object(args),
            revision: 1,
        };
        // 主人停止、内核放弃调用、会话结束，任何一个都取消进行中的操作。
        let cancel = self.cancel.child_token();
        let _guard = cancel.clone().drop_guard();
        let record = |value: Value| {
            let _ = self.records.send(Record::Tool(value));
        };
        record(json!({
            "id": call.toolCallId, "name": call.name, "status": "running",
            "lane": crate::events::toolTrajectoryLane(&call.name, &call.params),
            "args": redactSecrets(&call.params),
        }));
        let outcome = tokio::select! {
            biased;
            _ = outer.cancelled() => Err(Failure::Report("工具调用已取消".to_owned())),
            outcome = self.execute(&call, &cancel) => outcome,
        };
        let failed = if self.cancel.is_cancelled() || outer.is_cancelled() {
            "interrupted"
        } else {
            "error"
        };
        let finish = |status: &str, result: Value| {
            record(json!({"id": call.toolCallId, "status": status, "result": result}));
        };
        match outcome {
            Ok(result) => {
                if result.is_error == Some(true) {
                    finish(failed, json!({"error": toolResultText(&result)}));
                } else {
                    finish("success", result.details.0.clone());
                }
                Ok(result)
            }
            Err(Failure::Report(message)) => {
                finish(failed, json!({"error": message}));
                bail!(message)
            }
            Err(Failure::Stop(message)) => {
                finish(failed, json!({"error": message}));
                let _ = self.records.send(Record::Stop(message.clone()));
                bail!(message)
            }
        }
    }
}
