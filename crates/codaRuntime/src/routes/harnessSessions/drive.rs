//! 工作流的推进（harnessSessionToolkitDesign §6）：派活、跑检查、收结论、叫醒主会话，以及暂停、继续和停止。
//! 派活和叫醒都走 `post.rs` 的队列，同一个会话的消息仍然一条一条来。
use super::{
    book::{Body, Errand, Kind, Letter, Peer, Reply, Status},
    flows::{Flow, FlowStatus, Step, StepStatus, Verdict, runName},
    peers::{self, Found, Station, kernelName},
    plan::{self, Drafts},
    post,
    tools::refused,
};
use crate::routes::{Control, harnessAcp};
use coda_local_kernel::AccessLevel;
use std::{path::Path, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// 检查命令最多跑多久。
const checkLimit: Duration = Duration::from_secs(30 * 60);
/// 检查输出只留末尾这么多字节。
const outputBytes: usize = 32 * 1024;
/// 停一步时隔多久看一次，最多看几次。远端终端刚收下消息时还停不下来。
const haltPoll: Duration = Duration::from_secs(1);
const haltTries: usize = 30;
/// 叫醒主会话时，各步结论合计多少字，每步的检查输出多少字。
const digestChars: usize = 24_000;
const outputChars: usize = 3_000;

/// 往前推：都做完了就交给主会话，能开始的步骤开始。别的工作流可能在等同一个目录放开，一起看。
pub(super) fn advance(control: &Arc<Control>, id: &str) {
    let (flows, book) = (&control.sessions().flows, &control.sessions().book);
    match flows.settle(id) {
        Some(flow) if flow.status == FlowStatus::Reviewing => report(control, &flow),
        Some(_) => flows.tell(id),
        None => {}
    }
    for id in flows.queued(id) {
        for step in flows.claim(&id, &book.working()) {
            let (control, id) = (control.clone(), id.clone());
            tokio::spawn(async move {
                match step.status {
                    StepStatus::Checking => check(&control, &id, &step).await,
                    _ => assign(&control, &id, &step).await,
                }
            });
        }
    }
}

/// 放进收件方的队列。放进去的同时工作流可能停了，再核对一次。
fn send(control: &Arc<Control>, id: &str, letter: Letter) {
    post::post(control, letter);
    curb(control, id);
}

/// 把任务发给这一步的会话，权限不高于主会话现在的档位。
async fn assign(control: &Arc<Control>, id: &str, step: &Step) {
    let flows = &control.sessions().flows;
    let Some((flow, text)) = flows.get(id).zip(step.message()) else {
        return;
    };
    let fail = |error: String| concluded(control, id, &step.id, None, &Reply::failed(error));
    let main = match lead(control, &flow).await {
        Ok(main) => main,
        Err(error) => return fail(format!("主会话用不了：{error}")),
    };
    let (to, drafts) = match seat(control, &main, &flow, step).await {
        Ok(seat) => seat,
        Err(error) => return fail(error),
    };
    let level = main.levelNow().unwrap_or(AccessLevel::Ask).min(flow.cap);
    let body = Body { text, level, cleared: step.cleared, back: level, tainted: main.tainted(), ..Default::default() };
    let mut letter = Letter::new(Kind::Task, Some(main.peer), to, body);
    letter.about = Some(id.to_owned());
    letter.flow = Some(Errand { id: id.to_owned(), step: Some(step.id.clone()), round: flow.round });
    if flows.posting(id, &step.id, &letter) {
        drafts.into_iter().for_each(Drafts::keep);
        send(control, id, letter);
    } else {
        flows.requeue(id, &step.id);
    }
}

/// 执行这一步的会话。还没交回过东西的子会话打不开了就照原样再开一个（没开始过的 Codex 会话只在内存里，应用重启后就没了）；
/// 交回过的不重开，免得丢了上下文还接着派。
async fn seat(control: &Arc<Control>, main: &Found, flow: &Flow, step: &Step) -> Result<(Peer, Option<Drafts>), String> {
    let opened = match peers::find(control, &step.peer.key, &step.peer.directory).await {
        // 子会话名单坏了时，它会按普通会话打开：只读的改得了文件，也用得上主人自己的工具。
        Ok(found) => found.open().await.and_then(|()| {
            if step.own && !found.step() { Err("没能认出这是工作流的子会话，不能接着用".to_owned()) } else { Ok(found.model()) }
        }),
        Err(error) => Err(error),
    };
    match opened {
        Ok(model) => {
            // 主人可能在里面换过模型，`dsh` 也会换掉用不了的默认模型。
            if let Some(model) = model {
                control.sessions().flows.uses(&flow.id, &step.id, model);
            }
            Ok((step.peer.clone(), None))
        }
        Err(_) if step.own && step.unused() => {
            plan::reopen(control, main, flow, step).await.map(|(peer, drafts)| (peer, Some(drafts)))
        }
        Err(error) => Err(error),
    }
}

/// 主会话。没打开时先打开，才看得到它现在的权限。
pub(super) async fn lead(control: &Control, flow: &Flow) -> Result<Found, String> {
    let main = peers::find(control, &flow.main.key, &flow.main.directory).await?;
    main.open().await?;
    Ok(main)
}

/// 叫醒主会话，交上这一轮的结论。
fn report(control: &Arc<Control>, flow: &Flow) {
    let tainted = flow.steps.iter().any(|step| step.tainted);
    let body = Body { text: digest(flow), level: flow.cap, cleared: flow.cleared, back: flow.cap, tainted, ..Default::default() };
    let mut letter = Letter::new(Kind::Report, None, flow.main.clone(), body);
    letter.about = Some(flow.id.clone());
    letter.flow = Some(Errand { id: flow.id.clone(), step: None, round: flow.round });
    send(control, &flow.id, letter);
}

/// 一条工作流的消息处理完了。
pub(super) fn settled(control: &Arc<Control>, letter: &Letter, errand: &Errand, reply: &Reply) {
    let flows = &control.sessions().flows;
    match &errand.step {
        Some(step) => concluded(control, &errand.id, step, Some(&letter.id), reply),
        None if flows.reviewed(&errand.id, errand.round, reply) => flows.tell(&errand.id),
        None => {}
    }
}

fn concluded(control: &Arc<Control>, id: &str, step: &str, letter: Option<&str>, reply: &Reply) {
    let flows = &control.sessions().flows;
    if flows.conclude(id, step, letter, reply) {
        curb(control, id);
        flows.tell(id);
    }
    advance(control, id);
}

fn stepName(step: &Step) -> String {
    let parts = [Some(step.id.as_str()), Some(kernelName(&step.peer.kernel)), step.model.as_deref(), step.source.as_deref()];
    format!("{}（{}）", step.title, parts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
}

/// 主会话看到的结论：等审核的各步写全，其余只写状态。
fn digest(flow: &Flow) -> String {
    let (ready, rest): (Vec<&Step>, Vec<&Step>) = flow.steps.iter().partition(|step| step.status == StepStatus::Review);
    let share = digestChars / ready.len().max(1);
    let mut parts = vec![format!("「{}」第 {} 轮，上限 {} 轮。", flow.title, flow.round, flow.limit)];
    for step in ready {
        let (text, cut) = post::clip(&step.result, share);
        let mut lines = vec![format!("## {}", stepName(step))];
        if let Some(verdict) = step.verdict {
            lines.push(match verdict {
                Verdict::Passed => "检查通过。".to_owned(),
                Verdict::Failed => format!("检查没有通过，已经自动退回过 {} 次。输出的末尾：\n{}", step.checks - 1, tail(&step.output, outputChars)),
                Verdict::Skipped => format!("检查没有运行：{}", step.output),
            });
        }
        lines.push(if text.is_empty() { "（没有文字结论）".to_owned() } else { text });
        if cut {
            lines.push(format!("（后面省略，用 sessionRead 看全文：{}）", step.peer.key));
        }
        lines.extend(post::fileList(&step.files));
        parts.push(lines.join("\n\n"));
    }
    if !rest.is_empty() {
        let line = |step: &&Step| format!("- {}：{}", stepName(step), if step.status == StepStatus::Later { "还没开始" } else { "已通过" });
        parts.push(format!("其他步骤：\n{}", rest.iter().map(line).collect::<Vec<_>>().join("\n")));
    }
    parts.join("\n\n")
}

fn tail(text: &str, max: usize) -> &str {
    match text.char_indices().rev().nth(max.saturating_sub(1)) {
        Some((at, _)) => &text[at..],
        None => text,
    }
}

// ---- 检查 ----

async fn check(control: &Arc<Control>, id: &str, step: &Step) {
    let links = control.sessions();
    // 先拿停止信号再看状态：刚占住这一步就被停下时，两者必有其一。
    let stopped = links.flows.token(id);
    let (Some(flow), Some(command)) = (links.flows.get(id), &step.check) else {
        return;
    };
    let verdict = if flow.status == FlowStatus::Running {
        tokio::select! {
            biased;
            _ = links.closed.cancelled() => return,
            _ = stopped.cancelled() => None,
            verdict = examine(control, &flow, step, command) => Some(verdict),
        }
    } else {
        None
    };
    links.flows.checked(id, &step.id, verdict);
    advance(control, id);
}

/// 在这一步所在的机器上跑检查命令，返回结果与要留下的文字。丢弃返回的 future 即停下命令。
async fn examine(control: &Arc<Control>, flow: &Flow, step: &Step, command: &str) -> (Verdict, String) {
    let skipped = |reason: String| (Verdict::Skipped, reason);
    if !step.checkSeen
        && let Err(reason) = plan::confirmCheck(control, flow, step, command).await
    {
        return skipped(reason);
    }
    let ended = if step.remote() {
        remoteCheck(control, step, command).await
    } else if harnessAcp::requireReviewed(control, &step.peer.directory).is_err() {
        return skipped("所在工程有还没审阅的远端改动".to_owned());
    } else {
        localCheck(&step.peer.directory, command).await
    };
    match ended {
        Ok((Some(0), output)) => (Verdict::Passed, output),
        Ok((Some(code), output)) => (Verdict::Failed, format!("{output}\n（退出码 {code}）")),
        Ok((None, output)) => (Verdict::Failed, format!("{output}\n（{} 分钟内没有跑完，已停止）", checkLimit.as_secs() / 60)),
        Err(error) => skipped(error),
    }
}

/// 退出码与输出的末尾；超时的没有退出码。
type Ended = Result<(Option<i32>, String), String>;

async fn remoteCheck(control: &Control, step: &Step, command: &str) -> Ended {
    let found = peers::find(control, &step.peer.key, &step.peer.directory).await?;
    let Station::Terminal { hub, terminal: Some(terminal), .. } = &found.station else {
        return Err(peers::closedTerminal.to_owned());
    };
    hub.runCheck(&terminal.terminalId, command, checkLimit, outputBytes).await.map_err(|error| error.message)
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
async fn localCheck(directory: &str, command: &str) -> Ended {
    use crate::shell::{StreamEnd, reserveStream, runStream};
    let slot = reserveStream()?;
    let stopped = CancellationToken::new();
    let _guard = stopped.clone().drop_guard();
    let (directory, command) = (directory.to_owned(), command.to_owned());
    let work = move || {
        let _slot = slot;
        let mut output = Vec::new();
        let mut keep = |data: &[u8]| {
            output.extend_from_slice(data);
            // 攒到两倍再裁，免得每来一段就搬一次。
            if output.len() > 2 * outputBytes {
                output.drain(..output.len() - outputBytes);
            }
        };
        let end = runStream(&command, Path::new(&directory), Some(checkLimit.as_secs()), &mut keep, &|| stopped.is_cancelled());
        let end = end.map_err(|error| error.to_string())?;
        let from = output.len().saturating_sub(outputBytes);
        let text = String::from_utf8_lossy(&output[from..]).trim().to_owned();
        Ok((if let StreamEnd::Exited(code) = end { Some(code) } else { None }, text))
    };
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
async fn localCheck(_: &str, _: &str) -> Ended {
    Err("这个平台不支持执行本机命令".to_owned())
}

// ---- 暂停、继续与停止 ----

/// 按工作流现在的状态处理派出去的消息：暂停时撤回还没送达的，结束时连正在跑的一起停下，再交还终端。
fn curb(control: &Arc<Control>, id: &str) {
    let links = control.sessions();
    let status = links.flows.get(id).map(|flow| flow.status);
    if matches!(status, Some(FlowStatus::Running | FlowStatus::Reviewing)) {
        return;
    }
    for step in links.book.recall(id) {
        links.flows.requeue(id, &step);
    }
    if status != Some(FlowStatus::Paused) {
        let (control, id) = (control.clone(), id.to_owned());
        tokio::spawn(async move {
            halt(&control, &id).await;
            control.harnessHub().releaseRun(&runName(&id));
            // 放开的目录别的工作流可能在等。
            advance(&control, &id);
        });
    }
}

/// 停下正在跑的步骤和检查。
async fn halt(control: &Arc<Control>, id: &str) {
    let links = control.sessions();
    links.flows.cutChecks(id);
    let running = links.book.errands(id);
    futures_util::future::join_all(running.iter().map(|letter| quell(control, letter, runName(id)))).await;
}

/// 停下由这条消息引起的一轮。
async fn quell(control: &Control, letter: &Letter, run: String) {
    let book = &control.sessions().book;
    for _ in 0..haltTries {
        if book.get(&letter.id).is_none_or(|now| now.status != Status::Running) {
            return;
        }
        if let Ok(found) = peers::find(control, &letter.to.key, &letter.to.directory).await
            && (Found { run: Some(run.clone()), ..found }).stop().await == Ok(true)
        {
            return;
        }
        tokio::time::sleep(haltPoll).await;
    }
}

/// 暂停：正在跑的那一轮由它做完，之后不再往下派，也不叫醒主会话。
pub(super) fn pause(control: &Arc<Control>, id: &str, reason: &str) -> bool {
    let paused = control.sessions().flows.pause(id, reason);
    if paused {
        curb(control, id);
    }
    paused
}

/// 主人停止了主会话：正在跑的步骤一起停，工作流停在这里。
pub(super) fn mainStopped(control: &Arc<Control>, id: &str) {
    pause(control, id, "主会话已停止");
    let (control, id) = (control.clone(), id.to_owned());
    tokio::spawn(async move { halt(&control, &id).await });
}

pub(super) fn stop(control: &Arc<Control>, id: &str, reason: Option<&str>) -> bool {
    let stopped = control.sessions().flows.stop(id, reason);
    if stopped {
        curb(control, id);
    }
    stopped
}

/// 主会话收尾，等它这一轮向主人汇报完再提醒（见 [`settled`]）。
pub(super) fn finish(control: &Arc<Control>, id: &str, summary: String) -> Option<Flow> {
    let flow = control.sessions().flows.finish(id, summary)?;
    curb(control, id);
    Some(flow)
}

/// 主人点「继续」。远端终端不在手里，或对方的权限调高过，先重新确认接管。
pub(super) fn resume(control: &Arc<Control>, id: &str) -> bool {
    let Some(flow) = control.sessions().flows.asking(id) else {
        return false;
    };
    let control = control.clone();
    tokio::spawn(async move {
        let links = control.sessions();
        let steps: Vec<&Step> = flow.steps.iter().filter(|step| step.status != StepStatus::Passed).collect();
        let stopped = links.flows.token(&flow.id);
        let mut taken = Vec::new();
        let cleared = tokio::select! {
            biased;
            _ = links.closed.cancelled() => return,
            _ = stopped.cancelled() => Err("主会话已停止".to_owned()),
            cleared = plan::takeover(&control, &flow, &steps, &mut taken) => cleared,
        };
        let declined = |reason: String| if reason == refused { "你没有同意接管远端终端".to_owned() } else { reason };
        if !links.flows.resume(&flow.id, cleared.map_err(declined)) {
            // 确认的时候工作流已经停止，刚接管的终端要还回去。
            control.harnessHub().releaseRun(&runName(&flow.id));
        }
        advance(&control, &flow.id);
    });
    true
}
