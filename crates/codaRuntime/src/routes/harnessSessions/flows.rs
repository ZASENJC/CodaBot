//! 工作流的状态（harnessSessionToolkitDesign §6）：有哪些步骤、各做到哪、第几轮。全在一把锁里改，随即落盘并通知页面。
//! 派活、检查和叫醒主会话在 `drive.rs`。
use super::{
    book::{Errand, Lasting, Letter, Peer, Reply, excerptOf, now},
    peers::Model,
    post::clip,
};
use crate::privateFile::writeAtomicFile;
use coda_harness::remote::api::workflowRun;
use coda_local_kernel::AccessLevel;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use tokio_util::sync::CancellationToken;

/// 最多留多少个工作流，只丢已经结束的。
const maxFlows: usize = 50;
/// 一个工作流同时最多跑几步。
const maxRunning: usize = 3;
/// 同一步退回这么多次就暂停。
const maxReturns: u32 = 3;
/// 检查没过最多自动退回几次，还不行就交给主会话。
const maxFixes: u32 = 3;
/// 每步的结论留多少字。
const resultChars: usize = 20_000;

const quitReason: &str = "Coda 应用程序退出时中断";
/// 权限降不下来时停下的原因。
pub(super) const raisedReason: &str = "没法临时降低它的权限。点「继续」就按它自己的权限做";
const manualReason: &str = "步骤都做完了，点「继续」让主会话看结论";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum FlowStatus {
    /// 有步骤在跑、在检查或在排队。
    Running,
    /// 等主会话决定下一步。
    Reviewing,
    /// 等主人点「继续」。
    Paused,
    Done,
    Stopped,
}

impl FlowStatus {
    pub fn ended(self) -> bool {
        matches!(self, Self::Done | Self::Stopped)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum StepStatus {
    /// 计划里写明先不开始。
    Later,
    Queued,
    Running,
    Checking,
    /// 做完了，等主会话审核。
    Review,
    Passed,
    Interrupted,
}

impl StepStatus {
    fn busy(self) -> bool {
        matches!(self, Self::Running | Self::Checking)
    }
}

/// 轮到这一步时做什么。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "do", content = "text")]
pub(super) enum Todo {
    Send(String),
    Check,
}

/// 最近一次检查的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Verdict {
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Step {
    pub id: String,
    pub title: String,
    pub status: StepStatus,
    /// 上次没做完的原因，做完一轮才清掉。
    #[serde(default)]
    pub reason: Option<String>,
    /// 执行它的会话。
    pub peer: Peer,
    #[serde(default)]
    pub model: Option<String>,
    /// 模型的来源：用量记在那里。
    #[serde(default)]
    pub source: Option<String>,
    /// 模型的编号，重开子会话时照着选：几个来源可能有同名的模型。
    #[serde(default)]
    pub modelId: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// 由工作流新开的子会话。
    pub own: bool,
    pub readOnly: bool,
    /// 主机与目录。同一处同时只有一个可写步骤。
    pub place: String,
    /// 主人同意接管，或同意按对方自己的权限做时，对方的档位；后来调得更高要重新确认。
    pub cleared: AccessLevel,
    pub task: String,
    pub todo: Todo,
    #[serde(default)]
    pub check: Option<String>,
    /// 检查命令主人在卡片上看过。
    pub checkSeen: bool,
    #[serde(default)]
    pub verdict: Option<Verdict>,
    /// 没过时输出的末尾，或没有运行的原因。
    #[serde(default)]
    pub output: String,
    /// 主会话退回了几次，主人点「继续」后重新数。
    pub returned: u32,
    /// 这一轮里检查没过几次。
    pub checks: u32,
    /// 最近一次结论和改动过的文件。
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub files: Vec<String>,
    pub tokens: u64,
    pub tainted: bool,
    #[serde(default)]
    pub startedAt: Option<u64>,
    #[serde(default)]
    pub endedAt: Option<u64>,
    /// 正在处理的那条消息。
    #[serde(skip)]
    pub letter: Option<String>,
}

impl Step {
    pub fn remote(&self) -> bool {
        self.peer.host.is_some()
    }

    fn settle(&mut self, status: StepStatus, reason: Option<String>) {
        self.status = status;
        self.reason = reason;
        self.letter = None;
        self.endedAt = Some(now());
    }

    /// 要不要独占目录。检查命令可能写文件，只读步骤跑检查时也占。
    fn exclusive(&self) -> bool {
        !self.readOnly || matches!(self.todo, Todo::Check)
    }

    /// 做到一半：等着检查，或正按检查的输出改。
    fn midway(&self) -> bool {
        self.checks > 0 || matches!(self.todo, Todo::Check)
    }

    /// 还没有交回过东西。
    pub fn unused(&self) -> bool {
        self.result.is_empty() && self.tokens == 0
    }

    /// 要发出去的正文。上次没做完的先说明；因为权限没开始的不算。
    pub fn message(&self) -> Option<String> {
        let Todo::Send(text) = &self.todo else { return None };
        Some(match self.reason.as_deref().filter(|reason| *reason != raisedReason) {
            Some(reason) => format!("上次没有做完（{reason}）。先看看做到哪了，再接着做。\n\n{text}"),
            None => text.clone(),
        })
    }

    fn view(&self) -> Value {
        let excerpt = excerptOf(&self.result);
        let mut out = json!({
            "id": self.id,
            "title": self.title,
            "status": self.status,
            "kernel": self.peer.kernel,
            "peer": self.peer,
            "own": self.own,
            "readOnly": self.readOnly,
            "returned": self.returned,
            "checks": self.checks,
            "files": self.files.len(),
            "tokens": self.tokens,
        });
        let options = [
            ("reason", json!(self.reason.as_ref().filter(|_| self.status == StepStatus::Interrupted))),
            ("model", json!(self.model)),
            ("source", json!(self.source)),
            ("effort", json!(self.effort)),
            ("check", json!(self.check)),
            ("checked", json!(self.verdict)),
            ("excerpt", json!((!excerpt.is_empty()).then_some(excerpt))),
            ("startedAt", json!(self.startedAt)),
            ("endedAt", json!(self.endedAt.filter(|_| !self.status.busy()))),
        ];
        options.into_iter().filter(|(_, value)| !value.is_null()).for_each(|(name, value)| out[name] = value);
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Flow {
    pub id: String,
    pub title: String,
    pub main: Peer,
    pub status: FlowStatus,
    #[serde(default)]
    pub reason: Option<String>,
    pub round: u32,
    pub limit: u32,
    /// 主人每次点「继续」多给几轮。
    pub grant: u32,
    /// 主会话开着完全访问，没有确认计划就开始。
    pub full: bool,
    /// 步骤和主会话都不高于这一档：开工作流时主会话可能正被降权处理别人的消息。
    pub cap: AccessLevel,
    /// 主会话降不到 `cap` 时，主人同意过它按这一档看结论。
    pub cleared: AccessLevel,
    /// 主会话的内核每一轮都要主人点一下才能开始：结论齐了先停下，主人点「继续」才交给它。
    pub manual: bool,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub summary: Option<String>,
    pub at: u64,
    #[serde(default)]
    pub endedAt: Option<u64>,
    /// 正等主人确认重新接管远端终端。
    #[serde(skip)]
    pub asking: bool,
    /// 主人刚点过「继续」，结论可以交给主会话了。
    #[serde(skip)]
    pub nudged: bool,
}

/// 接管远端终端时用的名义。
pub(super) fn runName(id: &str) -> String {
    format!("{workflowRun}{id}")
}

impl Flow {
    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    fn stepMut(&mut self, id: &str) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.id == id)
    }

    /// 还有步骤在跑、在检查或在排队。
    fn working(&self) -> bool {
        self.steps.iter().any(|step| step.status.busy() || step.status == StepStatus::Queued)
    }

    /// 还能再开始几步。
    fn room(&self) -> usize {
        maxRunning.saturating_sub(self.steps.iter().filter(|step| step.status.busy()).count())
    }

    fn clear(&mut self, cleared: Cleared) {
        for (step, level) in cleared {
            if let Some(step) = self.stepMut(&step) {
                step.cleared = level;
            }
        }
    }

    fn pause(&mut self, reason: String) {
        (self.status, self.reason) = (FlowStatus::Paused, Some(reason));
    }

    fn end(&mut self, status: FlowStatus, reason: Option<String>) {
        (self.status, self.reason, self.endedAt) = (status, reason, Some(now()));
        for step in &mut self.steps {
            if step.status.busy() || step.status == StepStatus::Queued {
                step.settle(StepStatus::Interrupted, Some("工作流已停止".to_owned()));
            }
            // 结束后页面只看开头，全文在子会话的记录里。
            step.result = excerptOf(&step.result);
            step.output.clear();
            step.task.clear();
            step.todo = Todo::Send(String::new());
        }
    }

    fn keys(&self) -> Vec<String> {
        [&self.main].into_iter().chain(self.steps.iter().map(|step| &step.peer)).map(|peer| peer.key.clone()).collect()
    }

    /// 页面看到的样子，与 `packages/contracts` 的 `SessionFlow` 对应。
    pub fn view(&self) -> Value {
        let mut out = json!({
            "id": self.id,
            "title": self.title,
            "status": self.status,
            "main": self.main,
            "round": self.round,
            "limit": self.limit,
            "full": self.full,
            "steps": self.steps.iter().map(Step::view).collect::<Vec<_>>(),
            "at": self.at,
        });
        let options = [("reason", json!(self.reason)), ("summary", json!(self.summary)), ("endedAt", json!(self.endedAt))];
        options.into_iter().filter(|(_, value)| !value.is_null()).for_each(|(name, value)| out[name] = value);
        out
    }
}

/// 主人刚同意过接管的步骤，以及那时对方的档位。
pub(super) type Cleared = Vec<(String, AccessLevel)>;

/// 主会话对一步的安排。
pub(super) struct Order {
    pub step: String,
    pub message: Option<String>,
}

#[derive(Default)]
struct Inner {
    flows: Vec<Flow>,
    /// 正在进行的检查据此停下。
    tokens: HashMap<String, CancellationToken>,
}

/// 通知页面：哪些会话的工作流有变化；要提醒主人的另外带上。
type Announce = dyn Fn(Vec<String>, Option<&Flow>) + Send + Sync;

pub(super) struct Flows {
    path: PathBuf,
    inner: Mutex<Inner>,
    announce: Box<Announce>,
    lasting: Box<Lasting>,
}

impl Flows {
    pub fn open(
        path: PathBuf,
        announce: impl Fn(Vec<String>, Option<&Flow>) + Send + Sync + 'static,
        lasting: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        let mut flows: Vec<Flow> =
            std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        for flow in flows.iter_mut().filter(|flow| !flow.status.ended()) {
            for step in flow.steps.iter_mut().filter(|step| step.status.busy()) {
                step.settle(StepStatus::Interrupted, Some(quitReason.to_owned()));
            }
            if flow.status != FlowStatus::Paused {
                flow.pause(quitReason.to_owned());
            }
        }
        Self {
            path,
            inner: Mutex::new(Inner { flows, ..Default::default() }),
            announce: Box::new(announce),
            lasting: Box::new(lasting),
        }
    }

    fn save(&self, flows: &[Flow]) {
        let mut flows = flows.to_vec();
        for flow in &mut flows {
            for peer in flow.steps.iter_mut().map(|step| &mut step.peer).chain([&mut flow.main]) {
                if let Some(key) = (self.lasting)(&peer.key) {
                    peer.key = key;
                }
            }
        }
        let written = serde_json::to_vec(&flows).map_err(std::io::Error::other).and_then(|bytes| writeAtomicFile(&self.path, &bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "工作流没有写入磁盘");
        }
    }

    /// 退出前再存一次：Codex 新会话开始以后才有重启后仍找得到的编号。
    pub fn keep(&self) {
        let inner = self.inner.lock();
        if !inner.flows.is_empty() {
            self.save(&inner.flows);
        }
    }

    pub fn get(&self, id: &str) -> Option<Flow> {
        self.inner.lock().flows.iter().find(|flow| flow.id == id).cloned()
    }

    /// 这个目录里还没结束的工作流，包括暂停的。
    pub fn openIn(&self, directory: &str) -> Vec<String> {
        let inner = self.inner.lock();
        inner.flows.iter().filter(|flow| !flow.status.ended() && flow.main.directory == directory).map(|flow| flow.id.clone()).collect()
    }

    fn find(&self, matches: impl Fn(&Flow) -> bool) -> Option<Flow> {
        self.inner.lock().flows.iter().rev().find(|flow| matches(flow)).cloned()
    }

    /// 会话正在主持的工作流。
    pub fn led(&self, key: &str) -> Option<Flow> {
        self.find(|flow| !flow.status.ended() && flow.main.key == key)
    }

    /// 会话正在当步骤的工作流。
    pub fn joined(&self, key: &str) -> Option<Flow> {
        self.find(|flow| !flow.status.ended() && flow.steps.iter().any(|step| step.peer.key == key))
    }

    /// 代开的子会话归哪个主会话，结束以后也算。
    pub fn owner(&self, key: &str) -> Option<Peer> {
        self.find(|flow| flow.steps.iter().any(|step| step.own && step.peer.key == key)).map(|flow| flow.main)
    }

    /// 页面打开一个会话时要显示的工作流：主会话看最近一次；子会话看它所属的；借用来当步骤的只在进行中看。
    pub fn shown(&self, key: &str) -> Option<Flow> {
        self.find(|flow| {
            flow.main.key == key || flow.steps.iter().any(|step| step.peer.key == key && (step.own || !flow.status.ended()))
        })
    }

    /// 还有步骤在排队的工作流，`first` 排在最前。
    pub fn queued(&self, first: &str) -> Vec<String> {
        let inner = self.inner.lock();
        let waits = |flow: &&Flow| flow.status == FlowStatus::Running && flow.steps.iter().any(|step| step.status == StepStatus::Queued);
        let mut ids: Vec<String> = inner.flows.iter().filter(waits).map(|flow| flow.id.clone()).collect();
        ids.sort_by_key(|id| id != first);
        ids
    }

    /// 正在进行的检查据此停下。
    pub fn token(&self, id: &str) -> CancellationToken {
        self.inner.lock().tokens.entry(id.to_owned()).or_default().clone()
    }

    /// 停下正在进行的检查。
    pub fn cutChecks(&self, id: &str) {
        if let Some(token) = self.inner.lock().tokens.remove(id) {
            token.cancel();
        }
    }

    /// 登记并开始。等主人确认期间同一个会话又开了一个时返回假。
    pub fn add(&self, flow: Flow) -> bool {
        let mut inner = self.inner.lock();
        if inner.flows.iter().any(|known| !known.status.ended() && known.main.key == flow.main.key) {
            return false;
        }
        let keys = flow.keys();
        inner.flows.push(flow);
        if inner.flows.len() > maxFlows
            && let Some(at) = inner.flows.iter().position(|flow| flow.status.ended())
        {
            inner.flows.remove(at);
        }
        self.save(&inner.flows);
        (self.announce)(keys, None);
        true
    }

    fn change<T>(&self, id: &str, edit: impl FnOnce(&mut Flow) -> Option<T>) -> Option<T> {
        self.changeIn(&mut self.inner.lock(), id, edit)
    }

    /// 改一个还没结束的工作流。`edit` 返回 `None` 时不算有变化。
    fn changeIn<T>(&self, inner: &mut Inner, id: &str, edit: impl FnOnce(&mut Flow) -> Option<T>) -> Option<T> {
        let flow = inner.flows.iter_mut().find(|flow| flow.id == id && !flow.status.ended())?;
        let result = edit(flow)?;
        let keys = flow.keys();
        self.save(&inner.flows);
        (self.announce)(keys, None);
        Some(result)
    }

    /// 提醒主人看一眼：暂停了、结束了，或主会话没有决定下一步。
    pub fn tell(&self, id: &str) {
        if let Some(flow) = self.get(id) {
            (self.announce)(flow.keys(), Some(&flow));
        }
    }

    /// 占住现在能开始的步骤。`working` 见 [`takenIn`]。
    pub fn claim(&self, id: &str, working: &[Errand]) -> Vec<Step> {
        let mut inner = self.inner.lock();
        let taken = takenIn(&inner.flows, working);
        self.changeIn(&mut inner, id, |flow| claimIn(flow, taken)).unwrap_or_default()
    }

    /// 排队的步骤在等什么。
    pub fn waits(&self, flow: &Flow, step: &Step, working: &[Errand]) -> Option<&'static str> {
        if flow.status != FlowStatus::Running || step.status != StepStatus::Queued {
            return None;
        }
        if step.exclusive() && takenIn(&self.inner.lock().flows, working).contains(&step.place) {
            return Some("等同一个目录里的步骤做完");
        }
        (flow.room() == 0).then_some("同时跑的步骤已经到上限，等前面的做完")
    }

    /// 这一步的消息要发出去了，收件会话可能是刚重开的。工作流这时已经暂停或结束的返回假，不能再发。
    pub fn posting(&self, id: &str, step: &str, letter: &Letter) -> bool {
        self.change(id, |flow| {
            let running = flow.status == FlowStatus::Running;
            let step = flow.stepMut(step).filter(|step| running && step.status == StepStatus::Running)?;
            (step.letter, step.peer) = (Some(letter.id.clone()), letter.to.clone());
            Some(())
        })
        .is_some()
    }

    /// 记下这一步现在用的模型。编号没变就不动：模型目录暂时取不到时，名字和来源反而不全。
    pub fn uses(&self, id: &str, step: &str, now: Model) {
        self.change(id, |flow| {
            let step = flow.stepMut(step).filter(|step| match (&step.modelId, &now.id) {
                (Some(old), Some(new)) => old != new,
                _ => step.model.as_ref() != Some(&now.name),
            })?;
            (step.model, step.source, step.modelId) = (Some(now.name), now.source, now.id);
            Some(())
        });
    }

    /// 还没送达就撤回的一步放回排队。
    pub fn requeue(&self, id: &str, step: &str) {
        self.change(id, |flow| {
            let step = flow.stepMut(step).filter(|step| step.status == StepStatus::Running)?;
            (step.status, step.letter) = (StepStatus::Queued, None);
            Some(())
        });
    }

    /// 没有步骤在跑或排队了：转给主会话决定，或先停下等主人点。没有变化时为空。
    pub fn settle(&self, id: &str) -> Option<Flow> {
        self.change(id, |flow| {
            (flow.status == FlowStatus::Running && !flow.working()).then(|| {
                if flow.manual && !std::mem::take(&mut flow.nudged) {
                    flow.pause(manualReason.to_owned());
                } else {
                    flow.status = FlowStatus::Reviewing;
                }
                flow.clone()
            })
        })
    }

    /// 一步的这一轮做完了，返回工作流是不是因此暂停。
    pub fn conclude(&self, id: &str, step: &str, letter: Option<&str>, reply: &Reply) -> bool {
        let paused = self.change(id, |flow| {
            let step = flow.stepMut(step).filter(|step| step.status == StepStatus::Running && step.letter.as_deref() == letter)?;
            step.tokens += reply.tokens;
            step.tainted |= reply.tainted;
            for file in &reply.files {
                if !step.files.contains(file) {
                    step.files.push(file.clone());
                }
            }
            if !reply.text.trim().is_empty() {
                step.result = clip(reply.text.trim(), resultChars).0;
            }
            // 主人点「继续」就算同意。远端的照旧弹接管卡，不在这里记。
            if let Some(level) = reply.raised.filter(|_| !step.remote()) {
                step.cleared = level;
            }
            if let Some(error) = &reply.error {
                step.settle(StepStatus::Interrupted, Some(error.clone()));
                let reason = format!("「{}」没有做完：{error}", step.title);
                let first = flow.status != FlowStatus::Paused;
                if first {
                    flow.pause(reason);
                }
                return Some(first);
            }
            if step.check.is_some() {
                step.settle(StepStatus::Queued, None);
                step.todo = Todo::Check;
            } else {
                step.settle(StepStatus::Review, None);
            }
            Some(false)
        });
        paused.unwrap_or(false)
    }

    /// 检查跑完了；`verdict` 为空时是被停下的。没过先自动退回给原来的会话改，几次还不行就交给主会话。
    pub fn checked(&self, id: &str, step: &str, verdict: Option<(Verdict, String)>) {
        self.change(id, |flow| {
            let step = flow.stepMut(step).filter(|step| step.status == StepStatus::Checking)?;
            let Some((verdict, output)) = verdict else {
                step.settle(StepStatus::Interrupted, Some("检查被停止了".to_owned()));
                return Some(());
            };
            step.verdict = Some(verdict);
            step.checks += u32::from(verdict == Verdict::Failed);
            if verdict == Verdict::Failed && step.checks <= maxFixes {
                let command = step.check.as_deref().unwrap_or_default();
                step.todo = Todo::Send(format!("检查没有通过，按下面的输出改好，再说明改了什么。\n\n命令：{command}\n\n{output}"));
                step.settle(StepStatus::Queued, None);
            } else {
                step.settle(StepStatus::Review, None);
            }
            step.output = output;
            Some(())
        });
    }

    /// 主会话的安排：没提到的待审步骤算通过。到了轮数上限，或同一步退回太多次时照样记下，但先暂停。
    /// `cleared` 见 [`Self::resume`]。
    pub fn decide(&self, id: &str, orders: Vec<Order>, added: Vec<Step>, cleared: Cleared) -> Result<Flow, String> {
        let mut refused = "这个工作流已经结束".to_owned();
        let arranged = self.change(id, |flow| {
            arrange(flow, orders, added).map_err(|error| refused = error).ok()?;
            flow.clear(cleared);
            Some(flow.clone())
        });
        arranged.ok_or(refused)
    }

    /// 主会话收尾：待审的都算通过，还有步骤没做完时算停止。
    pub fn finish(&self, id: &str, summary: String) -> Option<Flow> {
        self.change(id, |flow| {
            let status = if flow.working() { FlowStatus::Stopped } else { FlowStatus::Done };
            for step in flow.steps.iter_mut().filter(|step| step.status == StepStatus::Review) {
                step.status = StepStatus::Passed;
            }
            flow.summary = Some(summary);
            flow.end(status, None);
            Some(flow.clone())
        })
    }

    /// 暂停，返回有没有因此停下来。正在跑的那一轮由它做完。
    pub fn pause(&self, id: &str, reason: &str) -> bool {
        self.change(id, |flow| (flow.status != FlowStatus::Paused).then(|| flow.pause(reason.to_owned()))).is_some()
    }

    /// 主会话看第 `round` 轮结论的那一轮结束了，返回要不要提醒主人：它收尾了、没有决定下一步，或因为出错暂停。
    pub fn reviewed(&self, id: &str, round: u32, reply: &Reply) -> bool {
        let waiting = |flow: &Flow| flow.status == FlowStatus::Reviewing && flow.round == round;
        let paused = reply.error.as_ref().and_then(|error| {
            self.change(id, |flow| {
                waiting(flow).then(|| {
                    flow.cleared = reply.raised.unwrap_or(flow.cleared);
                    flow.pause(format!("主会话没有做完：{error}"));
                })
            })
        });
        paused.is_some() || self.get(id).is_some_and(|flow| waiting(&flow) || flow.summary.is_some())
    }

    pub fn stop(&self, id: &str, reason: Option<&str>) -> bool {
        self.change(id, |flow| {
            flow.end(FlowStatus::Stopped, reason.map(str::to_owned));
            Some(())
        })
        .is_some()
    }

    /// 主人点了「继续」：先核对能不能接着做。已经在核对时为空。
    pub fn asking(&self, id: &str) -> Option<Flow> {
        self.change(id, |flow| {
            (flow.status == FlowStatus::Paused && !flow.asking).then(|| {
                flow.asking = true;
                flow.clone()
            })
        })
    }

    /// 核对完了。`cleared` 是主人重新同意过的步骤与对方档位；没做完的接着做，到了上限的再给一份轮数。
    /// 没能继续时写明原因，仍然停着。工作流在核对时已经结束的返回假。
    pub fn resume(&self, id: &str, cleared: Result<Cleared, String>) -> bool {
        self.change(id, |flow| {
            flow.asking = false;
            match cleared {
                Ok(cleared) => flow.clear(cleared),
                Err(reason) => {
                    flow.pause(reason);
                    return Some(());
                }
            }
            if flow.round > flow.limit {
                flow.limit += flow.grant;
            }
            for step in &mut flow.steps {
                step.returned = 0;
                if step.status == StepStatus::Interrupted {
                    step.status = StepStatus::Queued;
                }
            }
            (flow.status, flow.reason, flow.nudged) = (FlowStatus::Running, None, !flow.working());
            Some(())
        })
        .is_some()
    }
}

/// 被占住的目录，按所有工作流一起算；`working` 是消息还在处理的步骤，工作流停了、它还没停住时也占着。
fn takenIn(flows: &[Flow], working: &[Errand]) -> HashSet<String> {
    let steps = flows.iter().flat_map(|flow| flow.steps.iter().map(move |step| (flow, step)));
    let holds = |(flow, step): &(&Flow, &Step)| {
        let ends = || working.iter().any(|errand| errand.id == flow.id && errand.step.as_ref() == Some(&step.id));
        step.exclusive() && (step.status.busy() || ends())
    };
    steps.filter(holds).map(|(_, step)| step.place.clone()).collect()
}

fn claimIn(flow: &mut Flow, mut taken: HashSet<String>) -> Option<Vec<Step>> {
    if flow.status != FlowStatus::Running {
        return None;
    }
    let room = flow.room();
    let mut waiting: Vec<&mut Step> = flow.steps.iter_mut().filter(|step| step.status == StepStatus::Queued).collect();
    // 做到一半的先接着做，免得别的步骤插进来改同一个目录。
    waiting.sort_by_key(|step| !step.midway());
    let mut started = Vec::new();
    for step in waiting {
        if started.len() == room {
            break;
        }
        if step.exclusive() && !taken.insert(step.place.clone()) {
            continue;
        }
        step.status = if matches!(step.todo, Todo::Check) { StepStatus::Checking } else { StepStatus::Running };
        step.startedAt = Some(now());
        started.push(step.clone());
    }
    (!started.is_empty()).then_some(started)
}

fn arrange(flow: &mut Flow, orders: Vec<Order>, added: Vec<Step>) -> Result<(), String> {
    if flow.status != FlowStatus::Reviewing {
        return Err("工作流的状态刚刚变了，不带参数调用 workflowNext 看看现在的情况".to_owned());
    }
    // 先全部核对再改，免得改到一半报错。
    for order in &orders {
        let step = flow.step(&order.step).ok_or_else(|| format!("没有这个步骤：{}", order.step))?;
        if order.message.is_none() && step.status != StepStatus::Later {
            return Err(format!("「{}」已经做过，要写明 message", step.title));
        }
    }
    let mut stuck = None;
    for step in &mut flow.steps {
        let Some(order) = orders.iter().find(|order| order.step == step.id) else {
            if step.status == StepStatus::Review {
                step.status = StepStatus::Passed;
            }
            continue;
        };
        // 审完别的步骤再退回来改的也算；只读步骤通过后再跑是重新看一遍，不算。
        let returns = step.status == StepStatus::Review || (step.status == StepStatus::Passed && !step.readOnly);
        step.returned = if returns { step.returned + 1 } else { 0 };
        if step.returned >= maxReturns {
            stuck = Some(format!("「{}」已经退回 {maxReturns} 次", step.title));
        }
        step.todo = Todo::Send(order.message.clone().unwrap_or_else(|| step.task.clone()));
        (step.status, step.checks, step.verdict) = (StepStatus::Queued, 0, None);
    }
    flow.steps.extend(added);
    flow.round += 1;
    flow.status = FlowStatus::Running;
    if flow.round > flow.limit {
        flow.pause(format!("已经到 {} 轮上限", flow.limit));
    } else if let Some(reason) = stuck {
        flow.pause(reason);
    }
    Ok(())
}
