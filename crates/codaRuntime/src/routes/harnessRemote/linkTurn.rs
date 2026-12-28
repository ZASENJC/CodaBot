//! 联调会话的回合（externalKernelDesign §4.2、harnessRemoteLinkDesign §9.2）。
//!
//! 来信：页面只给绑定和来信编号，投到哪个会话、原文和权限都由宿主决定。Codex 与 `dsh` 自动投递；
//! `agy` 不做无人值守请求（harnessAcpDesign `C-5`），主人在来信卡片上点过才投。
//! 来信回合按逐项确认执行，授权卡和提问卡由 Harness 页面上的主人回答，这里只等结果、整理回复。
//! 回合结束后内核可能还接着做来信里的事，权限和护栏（[`Watch`]）都保持到它停下来。
//! 主人自己在联调会话里发的消息也在这里登记，联调接管据此随会话延续（`L-D10`）。
use super::{Out, Fail, ok, remoteFail};
use crate::{
    approval::copiedFrom,
    builtinTools::formatExfilQuestion,
    kernelTurn::{Events, Sink, Turn, commandLine},
    routes::{Control, harnessAcp, harnessRelay, unavailable},
    turn::TurnError,
};
use async_trait::async_trait;
use coda_harness::remote::{LinkTurnOutcome, RemoteError, RemoteHub, letterPrefix, toolkit::ApprovalAsk};
use coda_local_kernel::{
    acp::{AcpVendorId, BoxFuture, KernelHub, LetterGuard, api::*, mapper::mcpTarget},
    validateCodingDirectory,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 同一时刻只投一条：切换权限和认领来信之间插进另一次投递，后来的那次会把权限提前恢复。
static delivering: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

/// 执行记录里一条命令或工具最多显示的字数。
const recordChars: usize = 200;
/// 来信引出的后台任务还在跑时，隔这么久再看一次能不能恢复权限。
const settlePoll: Duration = Duration::from_secs(2);
const sendChoice: &str = "允许发送";

/// `POST /sync/bindings/:bindingId/linkDeliver`。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DeliverRequest {
    messageId: String,
    /// 主人在来信卡片上点了投递。
    #[serde(default)]
    confirmed: bool,
}

fn conflict(code: &'static str, message: &str) -> Fail {
    remoteFail(RemoteError::conflict(code, message))
}

/// 联调设置里的会话写法：`acp:<内核>:<会话 ID>`，与左栏和归档表相同。
fn sessionFile(vendor: AcpVendorId, id: &str) -> String {
    format!("acp:{}:{id}", vendor.asStr())
}

fn parseSession(file: &str) -> Option<(AcpVendorId, &str)> {
    let (vendor, id) = file.strip_prefix("acp:")?.split_once(':')?;
    Some((AcpVendorId::parse(vendor)?, id)).filter(|(_, id)| !id.is_empty())
}

/// 投递一条来信。校验、切权限和认领都成功后立即返回，回合在后台跑完再把回复交回中枢。
pub(super) async fn deliver(
    control: &Control,
    remote: &Arc<RemoteHub>,
    bindingId: &str,
    request: DeliverRequest,
) -> Result<Out, Fail> {
    let settings = remote
        .linkStatus(bindingId)
        .filter(|status| status.active)
        .ok_or_else(|| conflict("LINK_MESSAGE_GONE", "联调未开启或已停止，来信无法投递"))?
        .settings;
    let (Some(directory), Some(file)) = (settings.sessionDirectory, settings.sessionFile) else {
        return Err(conflict("LINK_NO_SESSION", "还没有指定联调会话"));
    };
    let Some((vendor, sessionId)) = parseSession(&file).map(|(vendor, id)| (vendor, id.to_owned())) else {
        return Err(conflict("LINK_SESSION_UNSUPPORTED", "旧的 Coda 会话不能再接收来信，请在联调设置里改选会话"));
    };
    if vendor == AcpVendorId::Agy && !request.confirmed {
        return Err(conflict("LINK_OWNER_REQUIRED", "Antigravity 不会自动接收来信，请在来信卡片上点投递"));
    }
    if control.harnessRelay.hasControl(&harnessRelay::kernelKey(vendor, &sessionId)) {
        return Err(TurnError::busy("手机正在控制此会话，请先收回控制权").into());
    }
    harnessAcp::requireReviewed(control, &directory)?;
    let kernel = control
        .kernels
        .hub(vendor, &control.data, control.model.as_ref(), &control.toolkits)
        .clone();
    if kernel.isStep(&sessionId) {
        return Err(conflict("LINK_SESSION_UNSUPPORTED", "这个会话由工作流安排，不接收联调来信，请在联调设置里改选会话"));
    }
    let start = begin(remote.clone(), kernel, sessionId, directory, file, request.messageId);
    // 页面中途断开也要做完：丢在半路，会话会一直锁在「正在接收远端来信」。
    tokio::spawn(start).await.map_err(|_| unavailable())??;
    ok()
}

async fn begin(
    remote: Arc<RemoteHub>,
    kernel: KernelHub,
    sessionId: String,
    directory: String,
    file: String,
    messageId: String,
) -> Result<(), Fail> {
    let _serial = delivering.lock().await;
    if !ensureOpen(&kernel, &directory, &sessionId).await? {
        return Err(conflict("ACP_SESSION_INVALID", "联调会话不属于这个工程，请在联调设置里改选"));
    }
    let hold = kernel.holdAsk(&sessionId).await.map_err(harnessAcp::acpFail)?;
    let runId = kernel.remoteLease(&sessionId).unwrap_or_else(|| Uuid::new_v4().to_string());
    let start = match remote.linkTurnStarted(&runId, &directory, &file, Some(&messageId)) {
        Ok(Some(start)) => start,
        failed => {
            tokio::spawn(async move { settle(&kernel, &sessionId, hold).await });
            return Err(match failed {
                Err(error) => remoteFail(error),
                Ok(_) => conflict("LINK_MESSAGE_GONE", "来信已被投递、删除或不是下一条"),
            });
        }
    };
    let watch = Arc::new(Watch {
        remote: remote.clone(),
        since: kernel.relayView(&sessionId).map_or(0, |(detail, _)| lettersSince(&detail.messages)),
        kernel,
        sessionId,
        host: start.hostId,
    });
    let letter = Letter {
        run: LinkRun { remote, runId, messageId: Some(messageId), done: false },
        grant: watch.attach(),
        watch,
        hold,
    };
    tokio::spawn(letter.run(start.prompt));
    Ok(())
}

/// 等来信引出的活动都停下，再恢复原来的权限。
pub(in crate::routes) async fn settle(kernel: &KernelHub, sessionId: &str, hold: Uuid) {
    while kernel.activity(sessionId) != (false, false) || kernel.releaseAsk(sessionId, hold).await.is_err() {
        tokio::time::sleep(settlePoll).await;
    }
}

/// 会话可能还没打开（刚启动、在别的工程里），先打开；返回它是不是确实属于这个工程。
pub(in crate::routes) async fn ensureOpen(kernel: &KernelHub, directory: &str, sessionId: &str) -> Result<bool, Fail> {
    let root = validateCodingDirectory(directory)
        .map_err(|_| conflict("ACP_SESSION_INVALID", "会话所在的工程目录已不可用"))?;
    if kernel.locate(sessionId).is_none() {
        kernel
            .openSession(AcpOpenSessionRequest {
                directory: directory.to_owned(),
                sessionId: sessionId.to_owned(),
                mode: None,
                scope: Default::default(),
            })
            .await
            .map_err(harnessAcp::acpFail)?;
    }
    let home = kernel.locate(sessionId);
    Ok(home.is_some_and(|(home, scope)| !scope.isScience() && Path::new(&home) == root))
}

/// 已在中枢登记的联调回合。中途出错返回时也要收尾：来信按「没有正常结束」回传，接管交还联调。
struct LinkRun {
    remote: Arc<RemoteHub>,
    runId: String,
    /// 来信编号；主人自己的回合为空。
    messageId: Option<String>,
    done: bool,
}

impl LinkRun {
    fn finish(&mut self, outcome: Option<LinkTurnOutcome>) {
        self.done = true;
        self.remote.linkTurnFinished(&self.runId, self.messageId.as_deref(), outcome);
    }
}

impl Drop for LinkRun {
    fn drop(&mut self) {
        if !self.done {
            self.finish(None);
        }
    }
}

/// 处理来信期间对会话工具包的约束：远程工具只能作用于来信所在的主机，
/// 发往远端、协作空间和网页的内容都与来信读到的本机内容比对，疑似带出去时先问主人。
struct Watch {
    remote: Arc<RemoteHub>,
    kernel: KernelHub,
    sessionId: String,
    host: String,
    /// 会话记录里从这条消息起算来信引出的活动。
    since: usize,
}

/// 连着的几封来信一起算：前一封读到的内容，后一封也能让内核说出来。
fn lettersSince(messages: &[AcpMessage]) -> usize {
    let mut since = messages.len();
    for (at, message) in messages.iter().enumerate().rev().filter(|(_, message)| message.role == "user") {
        if !message.text.starts_with(letterPrefix) {
            break;
        }
        since = at;
    }
    since
}

impl Watch {
    /// 挂到会话当前的工具授权上，返回这份授权。
    fn attach(self: &Arc<Self>) -> Option<String> {
        let guard: Weak<Self> = Arc::downgrade(self);
        self.kernel.guardLetter(&self.sessionId, guard)
    }
}

impl LetterGuard for Watch {
    fn host(&self) -> &str {
        &self.host
    }

    fn localHits(&self, texts: &[&str]) -> Vec<String> {
        let Ok((detail, _)) = self.kernel.relayView(&self.sessionId) else {
            return vec!["会话已关闭，无法核对".to_owned()];
        };
        let parts = detail.messages.get(self.since..).unwrap_or(&detail.messages).iter().flat_map(|message| &message.parts);
        copiedFrom(texts, parts.filter_map(|part| match part {
            AcpMessagePart::Tool { tool } if isLocal(tool) => {
                Some((toolLabel(&tool.name, &tool.title, &tool.args), tool.output.as_deref()?))
            }
            _ => None,
        }))
    }

    fn confirm<'a>(&'a self, target: &'a str, hits: &'a [String], arguments: Value) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let reason = "其中疑似包含刚从本机读到的内容（可能被远端来信诱导外传）。\n疑似来源：";
            let ask = ApprovalAsk {
                source: format!("远端联调 · {}", self.remote.hostAlias(&self.host).await),
                title: "远端联调：外发内容含本机内容".to_owned(),
                question: formatExfilQuestion(target, "这次调用的参数", reason, hits),
                options: vec![sendChoice.to_owned(), "不发送".to_owned()],
                toolArgs: arguments,
            };
            self.remote.toolkitApprovals().ask(ask).await.is_ok_and(|choice| choice == sendChoice)
        })
    }
}

struct Letter {
    run: LinkRun,
    watch: Arc<Watch>,
    /// 护栏挂在这份工具授权上；开始前换了授权就不能继续。
    grant: Option<String>,
    /// 权限锁定的凭据。
    hold: Uuid,
}

impl Letter {
    async fn run(mut self, prompt: String) {
        let watch = self.watch.clone();
        // 主人停止、关闭会话或停服都由内核结束回合，这里没有另外的取消入口。
        let cancel = CancellationToken::new();
        let turn = Turn { hub: &watch.kernel, sessionId: &watch.sessionId, cancel: &cancel, background: false };
        let mut sink = LetterSink { letter: &self, reply: String::new(), broken: false, tools: Vec::new(), cards: HashMap::new(), denied: Vec::new() };
        let prompt = AcpPromptRequest { text: prompt, ..Default::default() };
        let result = turn.run(prompt, &mut sink).await;
        let outcome = sink.outcome(result);
        self.run.finish(Some(outcome));
        settle(&watch.kernel, &watch.sessionId, self.hold).await;
    }
}

/// 收下来信回合的最后一段正文与工具记录。
struct LetterSink<'a> {
    letter: &'a Letter,
    reply: String,
    /// 正文之后又用了工具：再来的正文是新的一段，回复只取最后一段。
    broken: bool,
    tools: Vec<AcpToolCall>,
    cards: HashMap<String, AcpPermissionRequest>,
    denied: Vec<String>,
}

fn clipLine(text: &str) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(recordChars).collect();
    if text.chars().count() > recordChars { format!("{line}…") } else { line }
}

pub(in crate::routes) fn toolLabel(name: &str, title: &str, args: &Value) -> String {
    let text = commandLine(args).unwrap_or_else(|| {
        let title = if title.trim().is_empty() { name } else { title };
        // `dsh` 的标题就是工具名，补上它读的是什么。
        match ["file_path", "path", "url", "pattern"].iter().find_map(|key| args[*key].as_str()) {
            Some(target) if !title.contains(target) => format!("{title} {target}"),
            _ => title.to_owned(),
        }
    });
    clipLine(&text)
}

/// 输出是不是本机内容：Coda 注入的远程、协作空间和浏览器工具，以及网页工具都不算。
/// `dsh` 把工具类别都报成 `other`，网页工具要按名字认。
fn isLocal(tool: &AcpToolCall) -> bool {
    match mcpTarget(&tool.name, &tool.args) {
        Some((server, _)) => !matches!(server, "coda-remote" | "coda-workspace" | "coda-browser"),
        None => tool.kind != "fetch" && !matches!(tool.name.as_str(), "web_fetch" | "web_search"),
    }
}

/// 在本机运行了命令。看轨道，不看 `kind`，理由同上。
fn ranCommand(tool: &AcpToolCall) -> bool {
    isLocal(tool) && tool.lane.as_deref() == Some("execute") && commandLine(&tool.args).is_some()
}

impl LetterSink<'_> {
    fn outcome(self, result: anyhow::Result<crate::kernelTurn::TurnEnd>) -> LinkTurnOutcome {
        let watch = &self.letter.watch;
        if watch.kernel.locate(&watch.sessionId).is_none() {
            // 主人移除了会话，没法再核对回复里有没有本机内容：只告诉对方中断了。
            return LinkTurnOutcome { reply: String::new(), records: Vec::new(), interrupted: true, localHits: Vec::new(), error: None };
        }
        let mut records: Vec<String> = self.denied.iter().map(|label| format!("主人拒绝：{label}")).collect();
        for tool in self.tools.iter().filter(|tool| ranCommand(tool)) {
            let label = toolLabel(&tool.name, &tool.title, &tool.args);
            if !self.denied.contains(&label) {
                let state = match tool.status.as_str() {
                    "completed" => "完成",
                    "failed" => "失败",
                    _ => "未完成",
                };
                records.push(format!("本机命令 `{label}` → {state}"));
            }
        }
        let localHits = watch.localHits(&[&self.reply, &records.join("\n")]);
        let (interrupted, error) = match result {
            Ok(end) => (end.cancelled, None),
            Err(error) => (false, Some(error.to_string())),
        };
        LinkTurnOutcome { reply: self.reply, records, interrupted, localHits, error }
    }
}

#[async_trait]
impl Sink for LetterSink<'_> {
    async fn accepted(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(self.letter.watch.attach() == self.letter.grant, "会话的工具授权刚刚更换，来信没有执行");
        Ok(())
    }

    async fn text(&mut self, delta: String) -> anyhow::Result<()> {
        if std::mem::take(&mut self.broken) {
            self.reply.clear();
        }
        self.reply.push_str(&delta);
        Ok(())
    }

    async fn tool(&mut self, tool: AcpToolCall) -> anyhow::Result<()> {
        self.broken = true;
        match self.tools.iter_mut().find(|known| known.toolCallId == tool.toolCallId) {
            Some(known) => *known = tool,
            None => self.tools.push(tool),
        }
        Ok(())
    }

    /// 卡片由 Harness 页面上的主人回答，这里只记下来等结果。
    async fn permission(&mut self, request: AcpPermissionRequest) -> anyhow::Result<AcpPermissionReplyRequest> {
        self.cards.insert(request.requestId.clone(), request);
        std::future::pending().await
    }

    async fn elicit(&mut self, _: AcpElicitRequest) -> anyhow::Result<AcpElicitReplyRequest> {
        std::future::pending().await
    }

    fn permissionAnswered(&mut self, requestId: &str, optionId: Option<&str>) {
        let Some(card) = self.cards.remove(requestId) else {
            return;
        };
        let rejected = card
            .options
            .iter()
            .any(|option| Some(option.optionId.as_str()) == optionId && option.kind.starts_with("reject"));
        if rejected {
            self.denied.push(toolLabel(&card.toolName, &card.title, &card.args));
        }
    }
}

/// 主人在联调会话里发消息之前调用：清零自动来回计数，联调接管转给这个会话。不是联调会话时返回空。
/// 消息被内核收下后调用 [`OwnerTurn::follow`]，没收下就直接丢弃。
pub(in crate::routes) fn ownerTurn(
    control: &Control,
    kernel: &KernelHub,
    vendor: AcpVendorId,
    sessionId: &str,
) -> Option<OwnerTurn> {
    // 进行中的回合已经登记过；追加的输入不另开一轮。
    if kernel.activity(sessionId).0 {
        return None;
    }
    let remote = control.harnessHubForGate()?;
    let (directory, _) = kernel.locate(sessionId)?;
    let runId = kernel.remoteLease(sessionId).unwrap_or_else(|| Uuid::new_v4().to_string());
    if remote.isLinkTurn(&runId) {
        return None;
    }
    remote.linkTurnStarted(&runId, &directory, &sessionFile(vendor, sessionId), None).ok()?;
    remote.isLinkTurn(&runId).then(|| OwnerTurn {
        run: LinkRun { remote, runId, messageId: None, done: false },
        events: Events::open(kernel, sessionId),
    })
}

/// 联调会话里主人自己的回合。
pub(in crate::routes) struct OwnerTurn {
    run: LinkRun,
    events: Events,
}

impl OwnerTurn {
    /// 跟到回合结束，把接管交还联调。
    pub(in crate::routes) fn follow(self) {
        let Self { mut run, mut events } = self;
        tokio::spawn(async move {
            events.finished().await;
            run.finish(None);
        });
    }
}
