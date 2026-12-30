//! 外部内核的一个回合（仅 `localKernel` feature）：只订阅这个会话的事件，投递提示后一直收到结束。
//! Bot 单聊、Science 单聊与联调来信共用。正文和工具怎么显示、授权和提问怎么回答，都由调用方决定。
#![allow(non_snake_case, non_upper_case_globals)]

pub(crate) mod history;
pub(crate) mod questions;

use anyhow::{Context, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use bytes::Bytes;
use coda_local_kernel::acp::{AcpError, KernelHub, api::*};
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// 这么久没有任何事件时，核对一次内核是否还在执行本回合。
const idleLimit: Duration = Duration::from_secs(600);
/// 主人停止后最多再等这么久，让内核把已完成的部分交回来。
const stopGrace: Duration = Duration::from_secs(10);

#[async_trait]
pub(crate) trait Sink: Send {
    /// 内核已收下本轮提示。
    async fn accepted(&mut self) -> Result<()> {
        Ok(())
    }
    async fn text(&mut self, delta: String) -> Result<()>;
    async fn thinking(&mut self, _delta: String) -> Result<()> {
        Ok(())
    }
    /// 内核还没定稿的思考或正文（`dsh` 边生成边给）。显示了就返回真，之后由 `settle` 给出结果；
    /// 返回假时等定稿再整段走 `text` / `thinking`。
    fn draft(&mut self, _block: u64, _thinking: bool, _delta: &str) -> bool {
        false
    }
    /// 显示过的草稿有了结果：`kept` 为真时原样转正，否则撤回。
    fn settle(&mut self, _block: u64, _kept: bool) {}
    async fn tool(&mut self, tool: AcpToolCall) -> Result<()>;
    async fn permission(&mut self, request: AcpPermissionRequest) -> Result<AcpPermissionReplyRequest>;
    async fn elicit(&mut self, request: AcpElicitRequest) -> Result<AcpElicitReplyRequest>;
    /// 授权卡在别处有了结果：主人在 Harness 页面上答了，或内核撤回了它（没有选项）。
    fn permissionAnswered(&mut self, _requestId: &str, _optionId: Option<&str>) {}
    /// 内核事件都处理完时才轮到的工作，例如写入 Coda 自己执行的工具记录。会被随时打断，等待期间不能改状态。
    async fn idle(&mut self) -> Result<()> {
        std::future::pending().await
    }
}

pub(crate) struct Turn<'a> {
    pub hub: &'a KernelHub,
    pub sessionId: &'a str,
    pub cancel: &'a CancellationToken,
    /// 回合结束后内核仍有后台任务在跑时继续收，直到它们也结束。
    pub background: bool,
}

#[derive(Default)]
pub(crate) struct TurnEnd {
    pub usage: Option<AcpUsage>,
    pub cancelled: bool,
}

pub(crate) fn external(error: AcpError) -> anyhow::Error {
    anyhow!(error.message)
}

/// 单个会话的事件流，用完即退订。发送前就要打开，避免漏掉很快结束的回合。
pub(crate) struct Events {
    hub: KernelHub,
    streamId: String,
    lines: mpsc::Receiver<Bytes>,
    /// 等主人答卡期间先收下的后续事件。
    queued: VecDeque<Value>,
}

impl Drop for Events {
    fn drop(&mut self) {
        self.hub.closeStream(&self.streamId);
    }
}

/// 还没定稿的一段。定稿与它一致时中枢只说转正、不再重发正文，所以没显示出去的要自己留着。
struct Draft {
    block: u64,
    thinking: bool,
    /// 调用方已经显示，这里不留内容。
    shown: bool,
    text: String,
}

#[derive(Default)]
struct Drafts(Vec<Draft>, PlanText);

/// 计划按正文给出。中枢每次都给到目前为止的全文，这里只把新增的部分交出去。
#[derive(Default)]
struct PlanText {
    id: String,
    sent: String,
}

impl PlanText {
    fn added(&mut self, part: &Value) -> Option<String> {
        let (id, text) = (part["id"].as_str()?, part["text"].as_str()?);
        let fresh = self.id != id;
        if fresh {
            *self = Self { id: id.to_owned(), sent: String::new() };
        }
        let rest = text.strip_prefix(self.sent.as_str()).filter(|rest| !rest.is_empty())?;
        let delta = if fresh { format!("\n\n{rest}") } else { rest.to_owned() };
        text.clone_into(&mut self.sent);
        Some(delta)
    }
}

impl Drafts {
    fn add(&mut self, event: &Value, sink: &mut dyn Sink) {
        let thinking = event["kind"] == "thinking";
        let Some(block) = event["block"].as_u64().filter(|_| thinking || event["kind"] == "text") else {
            return;
        };
        let delta = event["delta"].as_str().unwrap_or_default();
        let shown = sink.draft(block, thinking, delta);
        let index = self.0.iter().position(|draft| draft.block == block).unwrap_or_else(|| {
            self.0.push(Draft { block, thinking, shown, text: String::new() });
            self.0.len() - 1
        });
        if !shown {
            self.0[index].text.push_str(delta);
        }
    }

    async fn commit(&mut self, event: &Value, sink: &mut dyn Sink) -> Result<()> {
        let block = event["block"].as_u64();
        match self.0.iter().position(|draft| Some(draft.block) == block) {
            Some(index) => accept(self.0.remove(index), sink).await,
            None => Ok(()),
        }
    }

    fn withdraw(&mut self, sink: &mut dyn Sink) {
        for draft in self.0.drain(..).filter(|draft| draft.shown) {
            sink.settle(draft.block, false);
        }
    }

    /// 主人停止时已经生成的部分留下来。
    async fn keep(&mut self, sink: &mut dyn Sink) -> Result<()> {
        for draft in std::mem::take(&mut self.0) {
            accept(draft, sink).await?;
        }
        Ok(())
    }
}

async fn accept(draft: Draft, sink: &mut dyn Sink) -> Result<()> {
    match draft {
        Draft { shown: true, block, .. } => {
            sink.settle(block, true);
            Ok(())
        }
        Draft { thinking: true, text, .. } => sink.thinking(text).await,
        Draft { text, .. } => sink.text(text).await,
    }
}

/// 这张卡已经不用再等：在别处答了、被撤回，或回合先结束了。
fn withdrawn(event: &Value, requestId: &str) -> bool {
    match event["type"].as_str().unwrap_or_default() {
        "acp.permission.resolved" | "acp.elicit.resolved" => event["requestId"] == requestId,
        "acp.turn.done" | "acp.turn.error" => true,
        _ => false,
    }
}

impl Events {
    pub(crate) fn open(hub: &KernelHub, sessionId: &str) -> Self {
        let stream = hub.openSessionStream(sessionId);
        Self {
            hub: hub.clone(),
            streamId: stream.streamId,
            lines: stream.lines,
            queued: VecDeque::new(),
        }
    }

    /// 跟到这一轮结束，不答卡、不看内容。事件流断开时返回空。可以随时放弃再重新等。
    #[cfg(feature = "harness")]
    pub(crate) async fn finished(&mut self) -> Option<TurnEnd> {
        while let Ok(event) = self.next().await {
            if matches!(event["type"].as_str(), Some("acp.turn.done" | "acp.turn.error")) {
                return Some(ended(&event));
            }
        }
        None
    }

    async fn receive(&mut self) -> Result<Value> {
        let line = self.lines.recv().await.context("外部内核连接已关闭")?;
        Ok(serde_json::from_slice(&line)?)
    }

    async fn next(&mut self) -> Result<Value> {
        match self.queued.pop_front() {
            Some(event) => Ok(event),
            None => self.receive().await,
        }
    }

    /// 等主人答卡。内核撤回这张卡、回合先结束或主人停止时返回 `None`。
    async fn waitFor<T>(
        &mut self,
        requestId: &str,
        cancel: &CancellationToken,
        reply: impl Future<Output = Result<T>>,
    ) -> Result<Option<T>> {
        // 等上一张卡的时候，这一张可能已经有结果了。
        if self.queued.iter().any(|event| withdrawn(event, requestId)) {
            return Ok(None);
        }
        tokio::pin!(reply);
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(None),
                reply = &mut reply => return reply.map(Some),
                event = self.receive() => {
                    let event = event?;
                    let over = withdrawn(&event, requestId);
                    self.queued.push_back(event);
                    if over {
                        return Ok(None);
                    }
                }
            }
        }
    }
}

impl Turn<'_> {
    fn busy(&self) -> bool {
        let (running, background) = self.hub.activity(self.sessionId);
        running || background
    }

    pub async fn run(&self, prompt: AcpPromptRequest, sink: &mut dyn Sink) -> Result<TurnEnd> {
        let mut occupied = false;
        let result = self.drive(prompt, sink, &mut occupied).await;
        // 调用方处理事件失败时，内核不知情还在继续，不能留它在后台改文件。被别人的一轮占着没接下时，不去停那一轮。
        if result.is_err() && !occupied && self.busy() {
            let _ = self.hub.cancelSession(self.sessionId).await;
        }
        result
    }

    /// 会话正在跑别人的一轮、没有接下时，`occupied` 置真。
    async fn drive(&self, prompt: AcpPromptRequest, sink: &mut dyn Sink, occupied: &mut bool) -> Result<TurnEnd> {
        // 准备期间就停止了：不必再把提问交给内核。
        if self.cancel.is_cancelled() {
            return Ok(TurnEnd { cancelled: true, ..Default::default() });
        }
        let mut events = Events::open(self.hub, self.sessionId);
        // 只开新回合：主人刚好先发了一条时报错，不把这一轮的内容并进主人的回合。
        let prompt = AcpPromptRequest { exclusive: true, ..prompt };
        let accepted = self.hub.promptSession(self.sessionId, prompt).await;
        *occupied = accepted.as_ref().is_err_and(|error| error.code == Some("ACP_TURN_RUNNING"));
        let accepted = accepted.map_err(external)?;
        ensure!(accepted.accepted && !accepted.steered, "外部内核未接收新回合");
        sink.accepted().await?;
        let mut drafts = Drafts::default();
        // 回合已结束，只剩后台任务时的结果。
        let mut settled: Option<TurnEnd> = None;
        loop {
            let event = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => break,
                event = tokio::time::timeout(idleLimit, events.next()) => match event {
                    Ok(event) => event?,
                    // 长命令可以很久没有输出，内核仍说在跑就接着等。
                    Err(_) if self.busy() => continue,
                    Err(_) => bail!("外部内核响应超时"),
                },
                done = sink.idle() => {
                    done?;
                    continue;
                }
            };
            match event["type"].as_str().unwrap_or_default() {
                "acp.turn.done" => {
                    let end = ended(&event);
                    if end.cancelled || !self.background || !self.hub.activity(self.sessionId).1 {
                        return Ok(end);
                    }
                    settled = Some(end);
                }
                "acp.permission.requested" => {
                    let request: AcpPermissionRequest = serde_json::from_value(event["permission"].clone())?;
                    let id = request.requestId.clone();
                    let options = request.options.clone();
                    let reply = events.waitFor(&id, self.cancel, sink.permission(request)).await?;
                    if let Some(reply) = reply {
                        let result = crate::permissions::nativeResult(reply.optionId.as_deref(), &options);
                        self.hub.replyPermission(self.sessionId, reply).map_err(external)?;
                        crate::permissions::record("外部内核", "原生工具", result, "内核授权卡");
                    }
                }
                "acp.elicit.requested" => {
                    let request: AcpElicitRequest = serde_json::from_value(event["elicit"].clone())?;
                    let id = request.requestId.clone();
                    let reply = events.waitFor(&id, self.cancel, sink.elicit(request)).await?;
                    if let Some(reply) = reply {
                        self.hub.replyElicit(self.sessionId, reply).map_err(external)?;
                    }
                }
                _ if settled.is_some() && backgroundDone(&event) => {
                    return Ok(settled.unwrap_or_default());
                }
                _ => forward(event, sink, &mut drafts).await?,
            }
        }
        // 停止也要等内核交回最后的结果，否则下一轮会撞上还没退出的旧回合。
        let _ = self.hub.cancelSession(self.sessionId).await;
        let last = tokio::time::timeout(stopGrace, drain(&mut events, settled.is_some(), sink, &mut drafts)).await;
        // Codex 停下回合后，转到后台的命令还在跑。这种调用方没有地方让主人单独停它们，再停一次把它们也收掉。
        if self.background {
            let _ = self.hub.cancelSession(self.sessionId).await;
        }
        drafts.keep(sink).await?;
        let mut end = match last {
            Ok(Ok(Some(end))) => end,
            _ => settled.unwrap_or_default(),
        };
        end.cancelled = true;
        Ok(end)
    }
}

async fn drain(
    events: &mut Events,
    settled: bool,
    sink: &mut dyn Sink,
    drafts: &mut Drafts,
) -> Result<Option<TurnEnd>> {
    // 停止时中枢会撤回没定稿的部分。主人看到的要留下，内核随后又给出内容时才真的撤回。
    let mut stale = false;
    loop {
        let event = events.next().await?;
        match event["type"].as_str().unwrap_or_default() {
            "acp.turn.done" => return Ok(Some(ended(&event))),
            "acp.live.drop" => {
                stale = true;
                continue;
            }
            "acp.turn.text" | "acp.turn.thinking" | "acp.live.delta" if stale => {
                drafts.withdraw(sink);
                stale = false;
            }
            _ if settled && backgroundDone(&event) => return Ok(None),
            _ => {}
        }
        forward(event, sink, drafts).await?;
    }
}

/// 后台任务都停了。它们的结果又把会话叫醒时不算，要等那一轮也结束。
fn backgroundDone(event: &Value) -> bool {
    event["type"] == "acp.session.updated" && event["background"] == false && event["running"] != true
}

fn ended(event: &Value) -> TurnEnd {
    TurnEnd {
        usage: serde_json::from_value(event["usage"].clone()).ok(),
        cancelled: event["stopReason"] == "cancelled",
    }
}

/// 不需要答复的事件。回合失败以错误返回，正文增量与工具状态交给调用方。
async fn forward(event: Value, sink: &mut dyn Sink, drafts: &mut Drafts) -> Result<()> {
    let delta = || event["delta"].as_str().unwrap_or_default().to_owned();
    match event["type"].as_str().unwrap_or_default() {
        "acp.turn.text" => sink.text(delta()).await,
        "acp.turn.thinking" => sink.thinking(delta()).await,
        "acp.live.delta" => {
            drafts.add(&event, sink);
            Ok(())
        }
        "acp.live.commit" => drafts.commit(&event, sink).await,
        "acp.live.drop" => {
            drafts.withdraw(sink);
            Ok(())
        }
        "acp.turn.part" if event["part"]["type"] == "plan" => match drafts.1.added(&event["part"]) {
            Some(delta) => sink.text(delta).await,
            None => Ok(()),
        },
        "acp.turn.tool" => sink.tool(serde_json::from_value(event["tool"].clone())?).await,
        "acp.permission.resolved" => {
            sink.permissionAnswered(event["requestId"].as_str().unwrap_or_default(), event["optionId"].as_str());
            Ok(())
        }
        "acp.turn.error" => bail!("{}", event["message"].as_str().unwrap_or("外部内核执行失败")),
        _ => Ok(()),
    }
}

/// 命令类工具的命令行；各内核的参数名不同。
pub(crate) fn commandLine(args: &Value) -> Option<String> {
    match &args["command"] {
        Value::String(line) => Some(line.clone()),
        Value::Array(parts) => Some(parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => args["CommandLine"].as_str().or(args["cmd"].as_str()).map(str::to_owned),
    }
}

/// 保留协议选项与回执 ID 的一一对应。签名 Bot 接力只允许在手机上处理单次选项。
pub(crate) struct NativePermission<'a> {
    request: &'a AcpPermissionRequest,
    choices: Vec<(String, &'a AcpPermissionOption)>,
}

impl<'a> NativePermission<'a> {
    pub fn new(request: &'a AcpPermissionRequest, once: bool) -> Self {
        let mut choices = Vec::new();
        for (index, option) in request.options.iter().enumerate() {
            let label = if once {
                match option.kind.as_str() {
                    "allow_once" => "允许一次".to_owned(),
                    "reject_once" => "拒绝".to_owned(),
                    _ => continue,
                }
            } else {
                let name = option.name.trim();
                if name.is_empty() || request.options.iter().filter(|o| o.name.trim() == name).count() > 1 {
                    format!("{} · {}", name, index + 1)
                } else {
                    name.to_owned()
                }
            };
            choices.push((label, option));
        }
        Self { request, choices }
    }

    pub fn labels(&self) -> Vec<&str> {
        self.choices.iter().map(|(label, _)| label.as_str()).collect()
    }

    pub fn answer(&self, answer: &Value) -> (AcpPermissionReplyRequest, bool) {
        let mut matches = self.choices.iter().filter(|(name, _)| {
            answer["skipped"] != true && answer["answer"].as_str() == Some(name.as_str())
        });
        let option = matches.next().filter(|_| matches.next().is_none()).map(|(_, option)| *option);
        let allowed = option.is_some_and(|o| o.kind.starts_with("allow"));
        (AcpPermissionReplyRequest {
            requestId: self.request.requestId.clone(),
            cancelled: Some(option.is_none()),
            optionId: option.map(|o| o.optionId.clone()),
        }, allowed)
    }
}
