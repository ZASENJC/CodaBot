//! Science 单聊路由：`/api/science/chat/{kernel,option,stream,answer,stop}`。
//! 回合由外部内核（Codex、`agy`、`dsh`）执行，与 Harness 共用同一个中枢、设置和登录状态；会话文件只记消息与线程编号。
//! 科研工具、工作区 `memory` 与受控浏览器经论文工具包（`kernelToolkit::science`）交给内核，执行仍在本回合里：
//! 统一接入 `TurnApproval` / `reviewToolCall()` 授权审查，非桌面本机连接拦截 Zotero、本地脚本执行及本机磁盘 PDF 导入，
//! 结果经 `ApprovedCall::finish` 记回合护栏（`browser` 置回合污点、`memory` 记本机内容指纹）并脱敏。
//! 外部内核维护原生权限。Coda 工具完全访问由本机研究者按研讨开启。
//! 手机发起时须是已在电脑上批准的设备，请求由设备签名（externalKernelDesign §7）；完全访问只在电脑上开启。
//! 完整回合历史落盘至 `sci-<sessionId>.json`；换内核时把线程没看过的消息整理后补给它。
#![allow(non_snake_case, non_upper_case_globals)]

mod kernel;
mod toolCalls;
mod trajectory;
use super::{
    deriveSessionTitle, isDesktopLocalOwner, mapScienceError, ndjsonResponse, parseAttachedQuotes,
    parsePinnedRefs, relayIdentityFor, requireAuthorizedWriteLease, requireDirectoryField, requireModelAuthority, resolveAuthorizedDir, sendNdjsonEvent,
    sessions::{
        KernelBinding, KernelThread, StoredScienceSession, appendTurn, loadOrCreateStoredSession, persist,
        validateSessionId,
    },
};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, Asker, ToolCall, TurnApproval, redactSecrets},
    builtinTools::{BrowserTurnCall, callKernelBrowser, hostFailureToResult},
    driver::toolResult,
    kernelToolkit::science::ScienceToolkit,
    kernelTurn::Turn,
    model::BoundModel,
    policy::{PermissionMode, TrustedReviewContext},
    profile::{
        BotChannel, BotSeat, Device, Entry as ProfileEntry, PageBridges, Platform, Profile,
        Workbench,
    },
    routes::{
        Caller, Control, Fail, Out,
        harnessAcp::{acpFail, requireReviewed},
        invalidField, settings::SettingsStore, trimmed,
        unavailable,
    },
    science::{
        PendingApprovalsMap, ScienceRunRegistry,
        modelBridge::AuthorityScienceChatClient,
        toolBridge::{
            ScienceContextParams, buildScienceToolContext, validateLocalOwnerScienceTool,
        },
    },
    tools::RunTarget,
    turn::TurnError,
};
use anyhow::bail;
use async_trait::async_trait;
use axum::http::StatusCode;
use bytes::Bytes;
use coda_contracts::{KernelContent, KernelToolResult};
use coda_host::{BrowserBridge, BrowserContext};
use coda_local_kernel::acp::{
    AcpVendorId, KernelHub,
    api::{AcpPromptRequest, AcpSetConfigRequest},
};
use coda_science::{
    prompts::scienceSystemPromptText,
    roundtable::{PinnedReference, buildPinnedContext},
    tools::{ToolCatalogMode, executeScienceTool},
    workspace::nowIsoUtc,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use kernel::ChatSink;
use toolCalls::{Record, Toolbox};
use trajectory::{Answer, Recorder};
use uuid::Uuid;

/// 交接历史里每条回复最多附带的工具调用摘要条数与单条参数长度。
const historyToolDigestItems: usize = 30;
const historyToolDigestArgChars: usize = 160;
/// 替手机选识别扫描件的模型时，模型目录最多等这么久。
const catalogWait: Duration = Duration::from_secs(5);
/// Science 单聊与圆桌席位查阅共用的审查宿主：主人按设置里的权限模式，非主人强制严格模式。
pub(super) struct ScienceChatApprovalHost {
    pub(super) toolNames: HashSet<String>,
    pub(super) isOwner: bool,
    pub(super) roots: crate::desktop::catalog::Roots,
    pub(super) settings: Arc<SettingsStore>,
    pub(super) workspace: PathBuf,
    /// 本轮是否开了完全访问。没有这个选择的入口（圆桌）为空，按设置里的权限模式。
    pub(super) full: Option<bool>,
    /// 意图复核用的模型。外部内核的回合没有，需要复核的调用直接问研究者。
    pub(super) intent: Option<(AuthorityScienceChatClient, Arc<BoundModel>)>,
}

/// 审查用的入口画像：主人（本机或账号接力）按 Coda 页面独聊，配对设备按受限工作入口。
/// `question` 表示本轮能否向主人弹授权卡。
pub(super) fn scienceProfileEntry(isOwner: bool, isLocal: bool, question: bool) -> ProfileEntry {
    if isOwner {
        ProfileEntry::Bot {
            channel: BotChannel::Page {
                device: if isLocal {
                    Device::Local
                } else {
                    Device::AccountRelay
                },
                localClient: isLocal,
                bridges: PageBridges {
                    question,
                    canvas: false,
                    workbench: false,
                    device: false,
                },
            },
            seat: BotSeat::Solo,
        }
    } else {
        ProfileEntry::Work {
            device: Device::Paired,
            localClient: false,
            child: false,
            bridges: PageBridges::default(),
        }
    }
}

#[async_trait]
impl ApprovalHost for ScienceChatApprovalHost {
    fn approvalSource(&self) -> Option<&'static str> {
        Some("Science")
    }

    fn activeRevision(&self, _target: &RunTarget, name: &str) -> Option<u64> {
        self.toolNames.contains(name).then_some(1)
    }

    async fn reviewContext(&self) -> anyhow::Result<(TrustedReviewContext, crate::permissions::Rules)> {
        let isOwner = self.isOwner;
        let roots = self.roots.clone();
        let workspace = self.workspace.clone();
        let settings = self.settings.clone();
        let full = self.full;
        tokio::task::spawn_blocking(move || {
            let mut ctx = roots.workspaceReview(&workspace)?;
            let settings = settings.read().map_err(|e| anyhow::anyhow!(e.message))?;
            ctx.mode = match (isOwner, full) {
                (false, _) => PermissionMode::Ask,
                (true, Some(true)) => PermissionMode::Full,
                (true, Some(false)) => PermissionMode::Auto,
                (true, None) => settings.get("settings").and_then(|v| v.get("botPermissionMode"))
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or(PermissionMode::Auto),
            };
            Ok((ctx, crate::permissions::Rules::read(settings.get("permissionRules"))?))
        })
        .await?
    }

    fn hasMediaModels(&self) -> bool {
        false
    }

    async fn mediaModels(&self, _cancel: &CancellationToken) -> anyhow::Result<Vec<Value>> {
        bail!("Science 对话不经授权卡查询媒体模型")
    }

    async fn intentModel(
        &self,
        systemPrompt: String,
        prompt: String,
        cancel: &CancellationToken,
    ) -> anyhow::Result<String> {
        let Some((client, bound)) = &self.intent else {
            bail!("外部内核的回合不做模型复核");
        };
        client
            .completeIntentText(bound, &systemPrompt, &prompt, cancel)
            .await
    }
}

struct ScienceChatAsker {
    /// 把授权卡送到页面。论文工具的卡与它的工具记录走同一条队伍，先后才对得上。
    send: Box<dyn Fn(Value) + Send + Sync>,
    pendingApprovals: PendingApprovalsMap,
    taskCancel: CancellationToken,
}

#[async_trait]
impl Asker for ScienceChatAsker {
    async fn ask(
        &self,
        toolCallId: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        if self.taskCancel.is_cancelled() || cancel.is_cancelled() {
            return Err("已取消授权".into());
        }
        let (respTx, respRx) = oneshot::channel();
        {
            let mut map = self.pendingApprovals.lock();
            if self.taskCancel.is_cancelled() || cancel.is_cancelled() {
                return Err("已取消授权".into());
            }
            map.insert(toolCallId.to_owned(), respTx);
        }
        struct PendingGuard {
            map: PendingApprovalsMap,
            key: String,
        }
        impl Drop for PendingGuard {
            fn drop(&mut self) {
                self.map.lock().remove(&self.key);
            }
        }
        let _guard = PendingGuard {
            map: Arc::clone(&self.pendingApprovals),
            key: toolCallId.to_owned(),
        };

        (self.send)(json!({
            "type": "approval",
            "approval": {
                "toolCallId": toolCallId,
                "request": request,
            }
        }));

        tokio::select! {
            biased;
            _ = self.taskCancel.cancelled() => Err("已取消授权".into()),
            _ = cancel.cancelled() => Err("已取消授权".into()),
            res = respRx => match res {
                Ok(val) => Ok(val),
                Err(_) => Err("已取消授权".into()),
            },
        }
    }
}

/// 研讨会话可用的受控浏览器：仅桌面本机主人回合，原生浏览器桥已装配且内置 `browser` 未被停用或卸载（与 Coda 回合同一开关）。
fn scienceBrowser(control: &Control, isLocal: bool) -> Option<Arc<dyn BrowserBridge>> {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    if isLocal
        && !control.desktopHost.isMobile()
        && crate::builtinTools::isEnabled(&control.data, "browser")
    {
        return control
            .browser
            .get()
            .cloned()
            .map(|bridge| bridge as Arc<dyn BrowserBridge>);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = (control, isLocal);
    None
}

/// 科研工具与记忆的执行结果统一成工具结果，交给 `ApprovedCall::finish` 记回合护栏并脱敏（只在那里做一次）。
pub(super) type ScienceWorkspaceMemory = (
    Arc<crate::memory::MemoryStore>,
    crate::memory::MemoryContext,
    String,
);

/// `Ok(None)`：用户关闭了本地记忆；`Err`：记忆库打不开，原因要告诉模型，免得它拿别的文件顶替。
pub(super) fn prepareScienceWorkspaceMemorySync(
    host: &crate::desktop::DesktopHost,
    dir: &std::path::Path,
    leaseClient: Option<&str>,
) -> Result<Option<ScienceWorkspaceMemory>, String> {
    let conf = host.settings().map_err(|e| format!("读取设置失败：{e}"))?;
    let memCfg = crate::memory::parseSettingsConfig(&conf);
    if !memCfg.enabled {
        return Ok(None);
    }
    let store = host.scienceMemoryStore(dir).map_err(|e| e.to_string())?;
    let wsName = crate::routes::settings::readWorkspaceDisplayName(dir);
    let leaseOwned = leaseClient.map(str::to_owned);
    let target =
        crate::memory::ArchiveTarget::scienceWorkspace(dir, &wsName).withLease(leaseOwned.clone());
    let _ = store.reconcileTargetIfPresent(&target);
    let ctx = crate::memory::MemoryContext::forScienceWorkspace(&wsName, dir).withLease(leaseOwned);

    let l0 = store.digestAbstract("__science__").ok().flatten();
    let sItems = store
        .pinnedMemories("science:workspace")
        .unwrap_or_default();
    let mut block = String::new();
    if l0.is_some() || !sItems.is_empty() {
        let mut lines = Vec::new();
        if let Some(abs) = l0 {
            lines.push(format!("课题摘要：{abs}"));
        }
        for item in sItems {
            lines.push(format!("- {item}"));
        }
        block = format!(
            "<science_workspace_memory>\n以下为本论文工作区沉淀的核心假设、研究规范与锁定结论（来自本工作区 .coda/science/memories/MEMORY.md，与其他工作区及个人记忆完全隔离）；研究者本轮提问优先：\n{}\n</science_workspace_memory>",
            lines.join("\n")
        );
    }
    Ok(Some((store, ctx, block)))
}

/// 记忆库打不开时给模型的说明（单聊系统提示与圆桌提问共用）。
pub(super) fn scienceMemoryUnavailableNotice(reason: &str) -> String {
    format!(
        "<science_workspace_memory>\n本论文工作区记忆（.coda/science/memories/）本轮打不开：{reason}\n研究者要读取、整理或沉淀工作区记忆时，先如实说明记忆库暂不可用及原因，建议在右侧「记忆」面板重试；不要拿工作区里的其他文件冒充工作区记忆。\n</science_workspace_memory>"
    )
}

pub(super) fn clipChars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

/// 历史回复的执行附注：调用过的工具只留摘要（名称、截断后的参数与成败），中途停下时附原因，
/// 续聊时模型知道那一轮做过什么、停在哪，不必重做；只调了工具、没写正文的回复也靠它留在历史里。
fn assistantHistoryNote(item: &Value) -> String {
    let clipSafe = |text: &str| {
        let redacted = redactSecrets(&Value::String(text.to_owned()));
        clipChars(
            redacted.as_str().unwrap_or_default(),
            historyToolDigestArgChars,
        )
    };
    let tools = item
        .get("tools")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let skipped = tools.len().saturating_sub(historyToolDigestItems);
    let mut lines: Vec<String> = tools[skipped..]
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name").and_then(Value::as_str)?;
            let args = tool
                .get("args")
                .map(|a| clipChars(&a.to_string(), historyToolDigestArgChars))
                .unwrap_or_default();
            let outcome = match tool.get("status").and_then(Value::as_str) {
                Some("success") => "成功".to_owned(),
                status => {
                    let status = match status {
                        Some("error") => "失败",
                        Some("interrupted") => "已中断",
                        _ => "未完成",
                    };
                    match tool.pointer("/result/error").and_then(Value::as_str) {
                        Some(err) => format!("{status}：{}", clipSafe(err)),
                        None => status.to_owned(),
                    }
                }
            };
            Some(format!("- {name} {args} → {outcome}"))
        })
        .collect();
    if skipped > 0 {
        lines.insert(0, format!("- （更早的 {skipped} 次调用从略）"));
    }
    if !lines.is_empty() {
        lines.insert(0, "这条回复调用过的工具：".to_owned());
    }
    if let Some(err) = item
        .get("error")
        .and_then(Value::as_str)
        .filter(|e| !e.trim().is_empty())
    {
        lines.push(format!("这条回复中途停下：{}", clipSafe(err)));
    }
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "<coda_turn_log>\n（系统按实际执行记录附注，不是回复正文；回复里不要输出这段）\n{}\n</coda_turn_log>",
        lines.join("\n")
    )
}

/// 单模型与圆桌共用会话文件和用户消息格式。持久化时仍使用开轮拿到的租约。
pub(super) struct SessionTurn {
    pub(super) dir: PathBuf,
    pub(super) sessionId: String,
    pub(super) prompt: String,
    pub(super) quotes: Vec<Value>,
    lease: Option<String>,
    pinnedUi: Vec<Value>,
    stored: StoredScienceSession,
}

impl SessionTurn {
    pub(super) async fn load(
        dir: PathBuf,
        sessionId: String,
        lease: Option<String>,
        prompt: String,
        pinnedUi: Vec<Value>,
        quotes: Vec<Value>,
        mode: &'static str,
    ) -> Result<Self, Fail> {
        let title: String = prompt.chars().take(48).collect();
        let (dir, sessionId, stored) = tokio::task::spawn_blocking(move || {
            let stored = loadOrCreateStoredSession(&dir, &sessionId, &title, mode);
            (dir, sessionId, stored)
        })
        .await
        .map_err(|_| unavailable())?;
        Ok(Self {
            dir,
            sessionId,
            lease,
            prompt,
            pinnedUi,
            quotes,
            stored: stored.map_err(mapScienceError)?,
        })
    }

    pub(super) async fn save(
        self,
        createdAt: String,
        reply: Value,
        kernel: Option<KernelBinding>,
    ) -> Result<(), Value> {
        let Self {
            dir,
            lease,
            prompt,
            quotes,
            pinnedUi,
            mut stored,
            ..
        } = self;
        if stored.messages.is_empty()
            && matches!(
                stored.session.title.as_str(),
                "新科研研讨" | "新圆桌研讨" | "科研研讨"
            )
        {
            stored.session.title = deriveSessionTitle(&prompt, &quotes);
        }
        let user = json!({
            "id": format!("u-{}", Uuid::new_v4()),
            "role": "user",
            "content": prompt,
            "pinnedRefs": (!pinnedUi.is_empty()).then_some(pinnedUi),
            "quotes": (!quotes.is_empty()).then_some(quotes),
            "createdAt": createdAt,
        });
        persist(move || appendTurn(&dir, lease.as_deref(), stored, [user, reply], kernel.as_ref())).await
    }

    pub(super) fn registration(
        &self,
        runs: Arc<ScienceRunRegistry>,
        id: Uuid,
        clear: fn(&ScienceRunRegistry, &std::path::Path, &str, Uuid),
    ) -> Registration {
        Registration {
            runs,
            id,
            dir: self.dir.clone(),
            sessionId: self.sessionId.clone(),
            clear,
        }
    }
}

/// 只回收本次登记。圆桌必须在等待事件通道排空前撤销登记，释放注册表持有的发送端。
pub(super) struct Registration {
    runs: Arc<ScienceRunRegistry>,
    id: Uuid,
    dir: PathBuf,
    sessionId: String,
    clear: fn(&ScienceRunRegistry, &std::path::Path, &str, Uuid),
}

impl Drop for Registration {
    fn drop(&mut self) {
        (self.clear)(&self.runs, &self.dir, &self.sessionId, self.id);
    }
}

struct SingleChat {
    session: SessionTurn,
    vendor: AcpVendorId,
    full: bool,
    visionModelId: Option<String>,
    pinned: Vec<PinnedReference>,
    tx: mpsc::UnboundedSender<Bytes>,
    cancel: CancellationToken,
    registration: Registration,
    pending: PendingApprovalsMap,
}

enum Completion {
    Done,
    Cancelled,
    Failed(String, &'static str),
}

/// 一轮单聊的结果。`binding` 为空表示内核没有收下这条提问，本轮不留记录。
struct Outcome {
    completion: Completion,
    answer: Answer,
    binding: Option<KernelBinding>,
    model: Option<String>,
    effort: Option<String>,
}

impl Outcome {
    fn undelivered(completion: Completion) -> Self {
        Self {
            completion,
            answer: Answer::default(),
            binding: None,
            model: None,
            effort: None,
        }
    }
}

impl SingleChat {
    fn asker(&self, send: impl Fn(Value) + Send + Sync + 'static) -> ScienceChatAsker {
        ScienceChatAsker {
            send: Box::new(send),
            pendingApprovals: self.pending.clone(),
            taskCancel: self.cancel.clone(),
        }
    }

    /// 论文工具包在本轮的执行方。工作区上下文建不起来时不提供工具，对话照常进行。
    async fn toolbox(
        &self,
        host: &ChatHost,
        detail: &coda_local_kernel::acp::api::AcpSessionDetail,
        memory: Option<ScienceWorkspaceMemory>,
        records: mpsc::UnboundedSender<Record>,
    ) -> Option<Arc<Toolbox>> {
        let visionModelId = match &self.visionModelId {
            None if !host.local => host.visionModel().await,
            chosen => chosen.clone(),
        };
        let context = host.toolContext(&self.session, visionModelId).await?;
        let queue = records.clone();
        let asker = Arc::new(self.asker(move |event| {
            let _ = queue.send(Record::Event(event));
        })) as Arc<dyn Asker>;
        let model = Arc::new(ScienceChatApprovalHost {
            toolNames: crate::kernelToolkit::science::toolNames(),
            isOwner: true,
            roots: host.roots.clone(),
            settings: host.settings.clone(),
            workspace: self.session.dir.clone(),
            full: Some(self.full),
            intent: None,
        });
        let approval = TurnApproval::new(ApprovalOptions {
            target: RunTarget {
                sessionId: self.session.sessionId.clone(),
                runId: self.registration.id.to_string(),
            },
            host: model,
            policy: host.policy.clone(),
            standing: None,
            question: Some(asker.clone()),
            ownerWords: vec![self.session.prompt.clone()],
            profile: Profile::new(
                Platform::Desktop,
                scienceProfileEntry(true, host.local, true),
                Workbench::Missing,
                memory.is_some(),
            )
            .withScience(host.science),
            initialGuard: Default::default(),
        });
        Some(Arc::new(Toolbox {
            dir: self.session.dir.clone(),
            sessionId: self.session.sessionId.clone(),
            context,
            authority: host.authority.clone(),
            local: host.local,
            memory,
            browser: host.browser.clone(),
            browserActions: tokio::sync::Mutex::new(()),
            desktop: host.desktop.clone(),
            browserModel: detail.configOptions.iter().find(|option| option.isModel())
                .and_then(|option| option.current())
                .and_then(|choice| {
                    use coda_local_kernel::codex::mapper::{codaModelId, registeredCodaModelId};
                    match self.vendor {
                        AcpVendorId::Codex => codaModelId(&choice.value),
                        AcpVendorId::Dsh => registeredCodaModelId(&choice.value, detail.router.as_ref()?),
                        _ => None,
                    }
                })
                .map(crate::builtinTools::BrowserModel::selected),
            asker: Some(asker),
            approval,
            records,
            cancel: self.cancel.child_token(),
        }))
    }

    async fn turn(&self, host: &ChatHost, entryId: &str) -> Outcome {
        let session = &self.session;
        let hub = &host.hub;
        let opened = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Outcome::undelivered(Completion::Cancelled),
            opened = kernel::open(hub, self.vendor, &self.registration.runs, &session.dir, &session.stored) => opened,
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let (message, code) = kernel::failure(error);
                return Outcome::undelivered(Completion::Failed(message, code));
            }
        };
        let sessionId = opened.detail.sessionId.as_str();
        let (running, background) = hub.activity(sessionId);
        if running || background {
            return Outcome::undelivered(Completion::Failed(
                "这个内核会话还有任务在执行，请等它结束或先停止".to_owned(),
                "KERNEL_BUSY",
            ));
        }
        let model = kernel::chosen(&opened.detail, ["model", "model_id"]);
        let effort = kernel::chosen(&opened.detail, ["reasoning_effort", "thought_level"]);
        sendNdjsonEvent(
            &self.tx,
            &json!({"type": "model", "kernel": self.vendor.asStr(), "modelLabel": model, "effortLabel": effort}),
        );

        let memory = host.workspaceMemory(session).await;
        let prompt = kernel::compose(
            session,
            opened.seen.as_deref(),
            &buildPinnedContext(&session.dir, &self.pinned),
            || instructions(&memory),
        );
        let (records, mut queue) = mpsc::unbounded_channel();
        let toolbox = self.toolbox(host, &opened.detail, memory.ok().flatten(), records).await;
        let active = toolbox
            .clone()
            .map(|tools| host.toolkit.begin(kernel::ownerKey(&session.dir, &session.sessionId), tools));
        let tx = self.tx.clone();
        let asker = self.asker(move |event| sendNdjsonEvent(&tx, &event));
        let mut recorder = Recorder::new(self.tx.clone());
        let mut sink = ChatSink {
            recorder: &mut recorder,
            records: &mut queue,
            toolbox: toolbox.as_deref(),
            asker: &asker,
            cancel: &self.cancel,
            vendor: self.vendor,
            delivered: false,
        };
        let turn = Turn {
            hub,
            sessionId,
            cancel: &self.cancel,
            background: true,
        };
        let request = AcpPromptRequest {
            text: prompt,
            ..Default::default()
        };
        let result = turn.run(request, &mut sink).await;
        // 先停用工具再收尾：迟到的调用会被拒绝，已经执行完的补记进这条回复。
        drop(active);
        if let Some(tools) = &toolbox {
            tools.approval.close();
            tools.cancel.cancel();
        }
        while let Ok(record) = sink.records.try_recv() {
            let _ = sink.record(record);
        }
        let delivered = sink.delivered;
        let completion = match result {
            Ok(end) if end.cancelled => Completion::Cancelled,
            Ok(_) => Completion::Done,
            Err(_) if self.cancel.is_cancelled() => Completion::Cancelled,
            Err(error) => Completion::Failed(error.to_string(), "KERNEL_FAILED"),
        };
        let done = matches!(completion, Completion::Done);
        if delivered {
            let owner = kernel::ownerKey(&session.dir, &session.sessionId);
            self.registration.runs.clearDraftThread(owner, self.vendor.asStr());
        }
        Outcome {
            binding: delivered.then(|| KernelBinding {
                kernel: self.vendor.asStr().to_owned(),
                thread: kernel::threadId(hub, sessionId).map(|thread| KernelThread {
                    thread,
                    seen: format!("a-{entryId}"),
                    owner: kernel::ownerKey(&session.dir, &session.sessionId),
                }),
            }),
            answer: recorder.finish(done),
            completion,
            model,
            effort,
        }
    }

    async fn run(self, host: ChatHost) {
        let entryId = Uuid::new_v4().to_string();
        let createdAt = nowIsoUtc();
        sendNdjsonEvent(
            &self.tx,
            &json!({"type":"session","sessionId":self.session.sessionId}),
        );
        sendNdjsonEvent(
            &self.tx,
            &json!({"type":"entry","entryId":entryId,"role":"assistant"}),
        );
        let outcome = self.turn(&host, &entryId).await;
        self.finish(entryId, createdAt, outcome).await;
    }

    async fn finish(self, entryId: String, userCreatedAt: String, outcome: Outcome) {
        let Self {
            session,
            vendor,
            tx,
            registration: _registration,
            ..
        } = self;
        let Outcome {
            completion,
            answer,
            binding,
            model,
            effort,
        } = outcome;
        let cancelled = matches!(completion, Completion::Cancelled);
        let error = match &completion {
            Completion::Failed(message, _) => Some(message),
            _ => None,
        };
        // 内核没收下的提问不留记录，页面据此把原文还给输入框。
        let saved = binding.is_some();
        if saved {
            let mut reply = json!({
                "id":format!("a-{entryId}"),"entryId":entryId,"role":"assistant",
                "thinkingCollapsed":true,"kernel":vendor.asStr(),"modelLabel":model,"effortLabel":effort,
                "quotes":(!session.quotes.is_empty()).then_some(&session.quotes),
                "cancelled":cancelled.then_some(true),"error":error,"createdAt":nowIsoUtc(),
            });
            reply["content"] = Value::String(answer.text);
            reply["thinking"] = Value::from((!answer.thinking.is_empty()).then_some(answer.thinking));
            reply["tools"] = Value::from((!answer.tools.is_empty()).then_some(answer.tools));
            reply["partLayout"] = Value::from((!answer.layout.is_empty()).then_some(answer.layout));
            if let Err(event) = session.save(userCreatedAt, reply, binding).await {
                sendNdjsonEvent(&tx, &event);
                return;
            }
        }
        if let Completion::Failed(message, code) = completion {
            sendNdjsonEvent(&tx, &json!({"type":"error","message":message,"code":code,"saved":saved}));
            return;
        }
        sendNdjsonEvent(
            &tx,
            &json!({"type":"done","cancelled":cancelled,"entryId":entryId,"saved":saved}),
        );
    }
}

/// 新线程第一条消息里的研讨准则。
fn instructions(memory: &Result<Option<ScienceWorkspaceMemory>, String>) -> String {
    let mut prompt = format!(
        "{}\n\n你在科研工作区里和研究者单独研讨：严格以工作区文献、知识卡与搜索结果为准作答。工作区的工具由 MCP 服务 `coda-science` 提供（工具名可能带服务名前缀）：检索公开论文与订阅动态、查询或保存知识卡、导入文献、读取工作区文件与文稿、运行和查看科研绘图快照。\n文稿改动一律用 `scienceManuscript` 的 `proposeEdit` 提交修改建议，由研究者审阅后生效；不要用你自带的编辑或命令工具直接改写文稿、知识卡和 `.coda` 目录。科研绘图一律用 `runScienceFigure`，不要另起脚本出图，否则没有版本与数据留痕。需要浏览网页时优先用 `coda-browser`。\n研究者交代的多步任务在本轮连续做完，不要每完成一步就停下来问是否继续；只有缺少必要信息或需要研究者拍板时才停下提问。",
        scienceSystemPromptText(),
    );
    match memory {
        Ok(Some((_, _, block))) => {
            prompt.push_str("\n\n用 `coda-memory` 的 `memory` 工具检索或记录本论文工作区的重要研究假设、口径规范、关键文献结论与阶段进展（只保存在当前论文工作区，不跨工作区共享）。");
            if !block.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(block);
            }
        }
        Ok(None) => {}
        Err(reason) => {
            prompt.push_str("\n\n");
            prompt.push_str(&scienceMemoryUnavailableNotice(reason));
        }
    }
    prompt
}

// 这里只捕获本轮用到的宿主快照，流式任务不持有 Control。
struct ChatHost {
    authority: crate::model::ModelAuthority,
    policy: Arc<crate::policy::BotPolicy>,
    roots: crate::desktop::catalog::Roots,
    settings: Arc<SettingsStore>,
    science: crate::profile::ScienceState,
    memory: Arc<crate::memory::MemoryStore>,
    desktop: Arc<crate::desktop::DesktopHost>,
    outbound: Arc<coda_science::outbound::ScienceOutbound>,
    browser: Option<Arc<dyn BrowserBridge>>,
    hub: KernelHub,
    toolkit: Arc<ScienceToolkit>,
    local: bool,
    relay: Option<(coda_core::oidc::Tenant, String)>,
}

impl ChatHost {
    fn capture(control: &Control, caller: &Caller, local: bool, vendor: AcpVendorId) -> Result<Self, Fail> {
        Ok(Self {
            authority: requireModelAuthority(control)?.clone(),
            policy: control.botPolicy()?,
            local,
            relay: relayIdentityFor(caller),
            roots: control.reviewRoots(),
            settings: control.settings().clone(),
            science: control.scienceState(),
            memory: control.memory.clone(),
            desktop: control.desktopHost.clone(),
            outbound: control.scienceOutbound()?,
            browser: scienceBrowser(control, local),
            hub: hubFor(control, vendor).clone(),
            toolkit: control.toolkits.science().clone(),
        })
    }

    /// 手机不带识别扫描件用的模型，由电脑选：优先主人的默认模型，它看不了图就取第一个能看图的，不自动选关联账号的。
    async fn visionModel(&self) -> Option<String> {
        let site = self.relay.as_ref().map(|(site, _)| *site);
        // 时限只有几秒，官方模型够用，不等慢的关联站点。
        let models = tokio::time::timeout(catalogWait, self.authority.textCatalog(self.local, site, false, true))
            .await
            .ok()?
            .ok()?
            .models;
        let usable = || {
            models
                .iter()
                .filter(|model| model["customProviderId"].is_null() || model["vision"] == true)
                .filter_map(|model| model["modelId"].as_str())
                .filter(|id| !crate::model::isEmbedding(id))
        };
        let saved = self.desktop.defaultBotModelId().await.ok();
        let preferred = saved.and_then(|id| crate::model::findTextModel(&models, &id)?["modelId"].as_str());
        usable()
            .find(|id| Some(*id) == preferred)
            .or_else(|| usable().find(|id| !coda_core::modelId::isLinked(id)))
            .map(str::to_owned)
    }

    async fn toolContext(
        &self,
        session: &SessionTurn,
        visionModelId: Option<String>,
    ) -> Option<coda_science::tools::ScienceToolContext> {
        buildScienceToolContext(ScienceContextParams {
            dataRoot: self.roots.data.clone(),
            workspace: Some(session.dir.clone()),
            clientId: session.lease.clone(),
            outbound: Some(self.outbound.clone()),
            model: Some(&self.authority),
            memory: Some(&self.memory),
            localOwner: self.local,
            relayIdentity: self.relay.clone(),
            visionModelId,
            resolveDirectory: None,
            openWorkspaceHandler: None,
        })
        .await
        .ok()
    }

    async fn workspaceMemory(
        &self,
        session: &SessionTurn,
    ) -> Result<Option<ScienceWorkspaceMemory>, String> {
        if !self.local && self.relay.is_none() {
            return Ok(None);
        }
        let dir = session.dir.clone();
        let parent = self.desktop.clone();
        let lease = session.lease.clone();
        tokio::task::spawn_blocking(move || {
            prepareScienceWorkspaceMemorySync(&parent, &dir, lease.as_deref())
        })
        .await
        .unwrap_or_else(|_| Err("打开记忆库的任务异常中断".to_owned()))
    }
}

fn hubFor(control: &Control, vendor: AcpVendorId) -> &KernelHub {
    control
        .kernels
        .hub(vendor, &control.data, control.model.as_ref(), &control.toolkits)
}

fn kernelField(input: &Map<String, Value>) -> Result<AcpVendorId, Fail> {
    AcpVendorId::parse(trimmed(input, "kernel", 1, 16)?).ok_or_else(|| invalidField("kernel"))
}

/// 单聊由电脑上的内核执行，只给电脑主人用：本机页面直接通过，手机须是已批准的设备并逐次签名。
pub(super) struct Owner {
    pub(super) input: Map<String, Value>,
    #[cfg(feature = "harness")]
    device: Option<crate::routes::harnessRelay::ScienceClient>,
}

impl Owner {
    pub(super) async fn verify(
        control: &Control,
        caller: &Caller,
        action: &str,
        input: Map<String, Value>,
    ) -> Result<Self, Fail> {
        #[cfg(feature = "harness")]
        {
            if isDesktopLocalOwner(caller) {
                return Ok(Self { input, device: None });
            }
            if relayIdentityFor(caller).is_some() {
                let (device, input) =
                    crate::routes::harnessRelay::ScienceClient::verify(control, caller, action, input).await?;
                return Ok(Self { input, device: Some(device) });
            }
            Err(TurnError::forbidden("单聊由电脑上的内核执行，请在电脑或已批准的手机上使用").into())
        }
        #[cfg(not(feature = "harness"))]
        {
            let _ = (control, action);
            super::requireDesktopLocalOwner(caller, "单聊由电脑上的内核执行，请在电脑上使用")?;
            Ok(Self { input })
        }
    }
}

/// 单聊接口共用的入口核对：主人身份、工作区与占用、会话编号和所选内核。
struct Target {
    dir: PathBuf,
    sessionId: String,
    lease: Option<String>,
    vendor: AcpVendorId,
    /// 完全访问只认本机页面当次请求里的选择。
    full: bool,
}

impl Target {
    fn parse(control: &Control, caller: &Caller, lease: Option<&str>, owner: &Owner) -> Result<Self, Fail> {
        let input = &owner.input;
        let vendor = kernelField(input)?;
        let sessionId = validateSessionId(trimmed(input, "sessionId", 1, 96)?)?;
        let dir = resolveAuthorizedDir(control, caller, requireDirectoryField(input, "directory")?)?;
        let lease = requireAuthorizedWriteLease(&dir, lease)?;
        Ok(Self {
            dir,
            sessionId,
            lease,
            vendor,
            full: input.get("full") == Some(&Value::Bool(true)) && isDesktopLocalOwner(caller),
        })
    }

    /// 打开本会话在所选内核里的线程，不发消息。
    async fn open(&self, control: &Control) -> Result<kernel::Opened, Fail> {
        let (dir, sessionId) = (self.dir.clone(), self.sessionId.clone());
        let stored = tokio::task::spawn_blocking(move || loadOrCreateStoredSession(&dir, &sessionId, "", "single"))
            .await
            .map_err(|_| unavailable())?
            .map_err(mapScienceError)?;
        let hub = hubFor(control, self.vendor);
        kernel::open(hub, self.vendor, &control.scienceRuns, &self.dir, &stored)
            .await
            .map_err(acpFail)
    }

    /// 页面据此显示模型与思考强度，并判断哪些模型现在能用。
    async fn view(&self, control: &Control, opened: &kernel::Opened) -> Value {
        let (running, background) = hubFor(control, self.vendor).activity(&opened.detail.sessionId);
        // 只有 Codex 在没登录自己的账号时也能用（走 Coda 模型），要另外说明自带模型能不能选。
        let signedIn = match self.vendor {
            AcpVendorId::Codex => Some(hubFor(control, self.vendor).status(false).await.capabilities.logout),
            _ => None,
        };
        json!({
            "kernel": self.vendor.asStr(),
            "running": running || background,
            "fresh": opened.seen.is_none(),
            "options": kernel::options(&opened.detail),
            "router": opened.detail.router,
            "signedIn": signedIn,
        })
    }
}

/// 选好内核后先打开线程，页面据此显示模型与思考强度。
pub(super) async fn openKernel(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    owner: Owner,
) -> Result<Value, Fail> {
    let target = Target::parse(control, caller, lease, &owner)?;
    let opened = target.open(control).await?;
    // 登录 Coda 账号或添加供应商之后目录会变：顺手重算，页面再取一次就能看到。没有 Coda 模型的内核不支持，忽略即可。
    let _ = hubFor(control, target.vendor).refreshModels(&opened.detail.sessionId);
    Ok(target.view(control, &opened).await)
}

pub(super) async fn setOption(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    owner: Owner,
) -> Result<Value, Fail> {
    let target = Target::parse(control, caller, lease, &owner)?;
    let configId = trimmed(&owner.input, "optionId", 1, 128)?.to_owned();
    // 空值有意义：`dsh` 用它表示「跟随模型默认」。
    let value = trimmed(&owner.input, "value", 0, 512)?.to_owned();
    let mut opened = target.open(control).await?;
    let option = kernel::options(&opened.detail).iter().find(|o| o.id == configId)
        .ok_or_else(|| invalidField("optionId"))?;
    if option.id == "mode" || option.category.as_deref() == Some("mode") {
        super::requireDesktopLocalOwner(caller, "请在电脑上选择研讨内核权限")?;
        if !option.options.iter().any(|choice| choice.value == value) {
            return Err(invalidField("value"));
        }
    }
    let hub = hubFor(control, target.vendor);
    let request = AcpSetConfigRequest { configId, value, forNewSessions: false };
    let mut updated = hub.setConfigOption(&opened.detail.sessionId, request.clone()).await;
    // Codex 的线程开始后不能在自带模型与 Coda 模型之间切换：换一个新线程，之前的内容随下一条提问补上。
    if updated.as_ref().is_err_and(|error| error.code == Some("CODEX_CHANNEL_LOCKED")) {
        opened = kernel::create(hub, target.vendor, &control.scienceRuns, &target.dir, &target.sessionId)
            .await
            .map_err(acpFail)?;
        updated = hub.setConfigOption(&opened.detail.sessionId, request).await;
    }
    opened.detail.configOptions = updated.map_err(acpFail)?.configOptions;
    Ok(target.view(control, &opened).await)
}

pub(super) async fn stream(
    control: &Arc<Control>,
    caller: &Caller,
    lease: Option<&str>,
    owner: Owner,
) -> Result<Out, Fail> {
    let target = Target::parse(control, caller, lease, &owner)?;
    let input = &owner.input;
    let prompt = trimmed(input, "prompt", 1, 128_000)?.to_owned();
    requireReviewed(control, &target.dir.to_string_lossy())?;
    let local = isDesktopLocalOwner(caller);
    // 识别扫描件的视觉模型仍由 Coda 直接调用，与执行回合的内核无关。
    let visionModelId = input
        .get("visionModelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 256 && (local || !id.starts_with("custom:")))
        .map(str::to_owned);
    let (pinnedUi, pinnedCore) = parsePinnedRefs(input.get("pinnedRefs"));
    let quotes = parseAttachedQuotes(input.get("quotes"));

    let host = ChatHost::capture(control, caller, local, target.vendor)?;
    let session = SessionTurn::load(
        target.dir,
        target.sessionId,
        target.lease,
        prompt,
        pinnedUi,
        quotes,
        "single",
    )
    .await?;
    let cancel = CancellationToken::new();
    let (runUuid, pending) =
        control
            .scienceRuns
            .registerChat(&session.dir, &session.sessionId, cancel.clone());
    let registration = session.registration(
        control.scienceRuns.clone(),
        runUuid,
        ScienceRunRegistry::clearChat,
    );
    let (tx, rx) = mpsc::unbounded_channel();
    let task = SingleChat {
        session,
        vendor: target.vendor,
        full: target.full,
        visionModelId,
        pinned: pinnedCore,
        tx,
        cancel: cancel.clone(),
        registration,
        pending,
    };
    #[cfg(feature = "harness")]
    if let Some(device) = owner.device {
        device.follow(control, cancel.clone());
    }
    tokio::spawn(task.run(host));

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn answer(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    owner: Owner,
) -> Result<Value, Fail> {
    let input = &owner.input;
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let toolCallId = trimmed(input, "toolCallId", 1, 128)?;
    let skipped = input
        .get("skipped")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let answerVal = input.get("answer").cloned().unwrap_or(Value::Null);
    if !skipped
        && !answerVal.as_str().is_some_and(|s| !s.trim().is_empty())
        && !input.get("values").is_some_and(Value::is_object)
    {
        return Err(invalidField("answer"));
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let _ = requireAuthorizedWriteLease(&dir, lease)?;

    let mut payload = json!({
        "answer": answerVal,
        "skipped": skipped,
    });
    if let Some(values) = input.get("values")
        && !values.is_null()
    {
        payload["values"] = values.clone();
    }

    control
        .scienceRuns
        .answerChatApproval(&dir, &sessionId, toolCallId, payload)
        .map_err(|msg| TurnError::new(StatusCode::CONFLICT, msg))?;
    Ok(json!({ "accepted": true }))
}

pub(super) async fn stop(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let stopped = control.scienceRuns.cancelChat(&dir, &sessionId);
    Ok(json!({ "stopped": stopped }))
}
