//! 工作流的两个工具（harnessSessionToolkitDesign §6）：核对计划、开好子会话、弹授权卡，再交给 `drive.rs` 推进。
use super::{
    book::{Peer, now},
    drive,
    flows::{Cleared, Flow, FlowStatus, Order, Step, StepStatus, Todo, runName},
    peers::{self, Found, Model, Station, closedTerminal, kernelName},
    post,
    tools::{Want, consent, describe, levelName, levelOf, other, parse, refuse, refused},
};
use crate::{harnessAccess::secretHits, routes::Control};
use coda_harness::remote::toolkit::ApprovalAsk;
use coda_local_kernel::{
    AccessLevel, SessionScope, StepAccess,
    acp::{
        AcpVendorId, KernelHub,
        api::{AcpCloseSessionRequest, AcpConfigChoice, AcpConfigOption, AcpCreateSessionRequest, AcpSetConfigRequest},
    },
    action::KernelAction,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

/// 一个工作流最多几步；轮数默认多少，最多写多少（§6.4）。
const maxSteps: usize = 20;
const defaultRounds: u32 = 10;
const mostRounds: u32 = 20;
/// 选错模型或强度时，最多列出这么多字的可选项。
const namesChars: usize = 2_000;
/// 选模型或强度时最多看几次、隔多久看一次。
const optionLooks: usize = 10;
const optionPoll: Duration = Duration::from_millis(500);

const begin: &str = "开始";
const takeOver: &str = "允许接管";
const allow: &str = "允许";
const checkNote: &str = "检查命令由 Coda 应用程序直接运行，不在内核的沙箱里。";

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StepInput {
    id: String,
    title: String,
    task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default)]
    readOnly: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<String>,
    #[serde(default)]
    later: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartInput {
    title: String,
    steps: Vec<StepInput>,
    rounds: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendInput {
    step: String,
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NextInput {
    #[serde(default)]
    send: Vec<SendInput>,
    #[serde(default)]
    add: Vec<StepInput>,
    finish: Option<String>,
}

/// 已经开好的子会话和接管的终端。计划没有开始就关掉、交还，调用中途被放弃时也一样。
pub(super) struct Drafts {
    control: Arc<Control>,
    run: String,
    children: Vec<(KernelHub, String)>,
    terminals: Vec<String>,
}

impl Drafts {
    fn new(control: &Arc<Control>, flow: &Flow) -> Self {
        Self { control: control.clone(), run: runName(&flow.id), children: Vec::new(), terminals: Vec::new() }
    }

    pub fn keep(mut self) {
        self.children.clear();
        self.terminals.clear();
    }
}

impl Drop for Drafts {
    fn drop(&mut self) {
        let (children, terminals) = (std::mem::take(&mut self.children), std::mem::take(&mut self.terminals));
        if children.is_empty() && terminals.is_empty() {
            return;
        }
        let (control, run) = (self.control.clone(), std::mem::take(&mut self.run));
        tokio::spawn(async move {
            for (hub, sessionId) in children {
                let _ = hub.closeSession(AcpCloseSessionRequest { sessionId }).await;
            }
            for terminal in terminals {
                let _ = control.harnessHub().releaseControl(&terminal, &run).await;
            }
        });
    }
}

// ---- workflowStart ----

pub(super) async fn start(control: &Arc<Control>, me: &Found, input: Map<String, Value>) -> Result<Value, String> {
    let StartInput { title, steps, rounds } = parse(input)?;
    let links = control.sessions();
    if links.flows.joined(&me.peer.key).is_some() {
        return Err("这个会话正在当别的工作流的步骤，不能再开工作流".to_owned());
    }
    if links.flows.led(&me.peer.key).is_some() {
        return Err("这个会话还有没结束的工作流，先用 workflowNext 的 finish 结束它".to_owned());
    }
    if steps.iter().all(|step| step.later) {
        return Err("至少要有一步马上开始".to_owned());
    }
    let limit = rounds.unwrap_or(defaultRounds).clamp(1, mostRounds);
    let mut flow = Flow {
        id: newId(),
        title: post::plain(&title, '」'),
        main: me.peer.clone(),
        status: FlowStatus::Running,
        reason: None,
        round: 1,
        limit,
        grant: limit,
        full: levelOf(me) == AccessLevel::Full,
        cap: links.book.held(&me.peer.key).unwrap_or(AccessLevel::Full),
        cleared: AccessLevel::Ask,
        manual: !me.autoStart(),
        steps: Vec::new(),
        summary: None,
        at: now(),
        endedAt: None,
        asking: false,
        nudged: false,
    };
    let mut drafts = Drafts::new(control, &flow);
    flow.steps = prepare(control, me, &flow, steps, &mut drafts).await?;
    let id = flow.id.clone();
    if !links.flows.add(flow) {
        return Err("这个会话还有没结束的工作流".to_owned());
    }
    drafts.keep();
    drive::advance(control, &id);
    outcome(control, &id, "计划已经开始。结束这一轮，各步都做完后会带着结论叫醒你；不要反复查询。")
}

fn newId() -> String {
    let mut id = uuid::Uuid::new_v4().simple().to_string();
    id.truncate(12);
    id
}

fn outcome(control: &Control, id: &str, note: &str) -> Result<Value, String> {
    let flow = control.sessions().flows.get(id).ok_or("工作流已经不在了")?;
    let steps = flow.steps.iter().map(|step| {
        json!({ "id": step.id, "status": step.status, "session": step.peer.key, "model": step.model, "source": step.source })
    });
    let mut out = json!({
        "flowId": flow.id,
        "status": flow.status,
        "round": flow.round,
        "limit": flow.limit,
        "steps": steps.collect::<Vec<_>>(),
        "note": note,
    });
    if let Some(reason) = &flow.reason {
        out["reason"] = json!(reason);
    }
    Ok(out)
}

/// 核对新的步骤，开好子会话，再请主人确认。返回时已经都得到允许。
async fn prepare(control: &Arc<Control>, me: &Found, flow: &Flow, inputs: Vec<StepInput>, drafts: &mut Drafts) -> Result<Vec<Step>, String> {
    if flow.steps.len() + inputs.len() > maxSteps {
        return Err(format!("一个工作流最多 {maxSteps} 步"));
    }
    let plan = json!(inputs);
    let mut steps: Vec<Step> = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut known = flow.steps.iter().chain(&steps);
        if known.clone().any(|step| step.id == input.id) {
            return Err(format!("步骤编号重复：{}", input.id));
        }
        if known.any(|step| input.session.as_deref() == Some(step.peer.key.as_str())) {
            return Err(format!("「{}」用的会话已经是另一步了，用 workflowNext 的 send 接着安排它", input.title));
        }
        let step = make(control, me, flow, input, drafts).await?;
        steps.push(step);
    }
    if !steps.is_empty() && levelOf(me) != AccessLevel::Full {
        confirmPlan(control, me, flow, &steps, plan).await?;
        steps.iter_mut().for_each(|step| step.checkSeen = true);
    }
    let cleared = takeover(control, flow, &steps.iter().collect::<Vec<_>>(), &mut drafts.terminals).await?;
    for step in &mut steps {
        if let Some((_, level)) = cleared.iter().find(|(id, _)| *id == step.id) {
            (step.cleared, step.checkSeen) = (*level, true);
        }
    }
    Ok(steps)
}

async fn make(control: &Arc<Control>, me: &Found, flow: &Flow, input: StepInput, drafts: &mut Drafts) -> Result<Step, String> {
    let title = post::plain(&input.title, '」');
    let fail = |error: String| format!("「{title}」：{error}");
    let member = match &input.session {
        Some(key) => borrow(control, me, &input, key).await,
        None => create(control, me, flow, &input, &title, drafts).await,
    };
    let Member { found, model, effort } = member.map_err(fail)?;
    let (model, source, modelId) = model.map(|model| (Some(model.name), model.source, model.id)).unwrap_or_default();
    Ok(Step {
        id: input.id,
        title,
        status: if input.later { StepStatus::Later } else { StepStatus::Queued },
        reason: None,
        model,
        source,
        modelId,
        effort,
        own: input.session.is_none(),
        readOnly: input.readOnly,
        place: found.place(),
        cleared: AccessLevel::Ask,
        todo: Todo::Send(input.task.clone()),
        task: input.task,
        check: input.check.map(|command| command.trim().to_owned()).filter(|command| !command.is_empty()),
        checkSeen: false,
        verdict: None,
        output: String::new(),
        returned: 0,
        checks: 0,
        result: String::new(),
        files: Vec::new(),
        tokens: 0,
        tainted: false,
        startedAt: None,
        endedAt: None,
        letter: None,
        peer: found.peer,
    })
}

/// 执行一步的会话。
struct Member {
    found: Found,
    model: Option<Model>,
    effort: Option<String>,
}

/// 用一个已有会话。
async fn borrow(control: &Control, me: &Found, input: &StepInput, key: &str) -> Result<Member, String> {
    if [&input.kernel, &input.model, &input.source, &input.effort].into_iter().any(Option::is_some) {
        return Err("用已有会话时不能再写 kernel、model、source、effort".to_owned());
    }
    if input.readOnly {
        return Err("只读步骤要新开子会话，不能用已有会话".to_owned());
    }
    let found = other(control, me, key).await?;
    if found.closed() {
        return Err(closedTerminal.to_owned());
    }
    if !found.autoStart() {
        return Err("这个会话每条消息都要主人点一下才开始，当不了步骤".to_owned());
    }
    let flows = &control.sessions().flows;
    if flows.led(key).is_some() || flows.joined(key).is_some() {
        return Err("这个会话正在另一个工作流里".to_owned());
    }
    found.open().await?;
    Ok(Member { model: found.model(), effort: None, found })
}

/// 新开一个子会话，设好模型、思考强度和权限。
async fn create(control: &Control, me: &Found, flow: &Flow, input: &StepInput, title: &str, drafts: &mut Drafts) -> Result<Member, String> {
    let kernel = input.kernel.as_deref().unwrap_or(&me.peer.kernel);
    let vendor = peers::vendorNamed(kernel).ok_or_else(|| format!("没有这个内核：{kernel}，用 sessionList 的 kernels 查"))?;
    let (hub, name) = (peers::kernelHub(control, vendor), vendor.displayName());
    let features = hub.features().sessions;
    if !features.autoStart {
        return Err(format!("{name} 每一轮都要主人点一下才开始，当不了步骤"));
    }
    if input.readOnly && !features.readOnly {
        return Err(format!("{name} 没有只读沙箱，做不了只读步骤"));
    }
    // 模型常把不用的选填项写成空的。
    let source = input.source.as_deref().map(str::trim).filter(|source| !source.is_empty());
    if source.is_some() && input.model.is_none() {
        return Err("写了 source 还要写 model".to_owned());
    }
    if !hub.status(false).await.available {
        return Err(format!("这台电脑上用不了 {name}"));
    }
    let access = if input.readOnly { StepAccess::ReadOnly } else { StepAccess::Write };
    let request = AcpCreateSessionRequest { directory: me.peer.directory.clone(), scope: SessionScope::step(access) };
    let detail = hub.createSession(request).await.map_err(|error| error.message)?;
    let id = detail.sessionId;
    drafts.children.push((hub.clone(), id.clone()));
    let mut options = detail.configOptions;
    // 能选的强度跟着模型变，先选模型。
    let wishes = [
        (AcpConfigOption::isModel as Picks, &input.model, source),
        (AcpConfigOption::isEffort, &input.effort, None),
    ];
    for (picks, wanted, source) in wishes {
        if let Some(wanted) = wanted {
            options = choose(hub, &id, options, picks, wanted, source).await?;
        }
    }
    let model = peers::modelOf(vendor, &options);
    let effort = options.iter().find(|option| option.isEffort() && !option.currentValue.is_empty()).map(AcpConfigOption::currentName);
    if !input.readOnly {
        let level = levelOf(me).min(flow.cap);
        hub.setAccess(&id, level, me.mode(vendor).as_deref()).await.map_err(|error| error.message)?;
    }
    // 起不了名字不影响使用。
    let _ = hub.action(&id, KernelAction::Rename { name: title.to_owned() }).await;
    let found = peers::child(hub, vendor, &id, title, &me.peer);
    Ok(Member { found, model, effort })
}

/// 给一步重新开一个和原来一样的子会话。
pub(super) async fn reopen(control: &Arc<Control>, main: &Found, flow: &Flow, step: &Step) -> Result<(Peer, Drafts), String> {
    let mut drafts = Drafts::new(control, flow);
    let input = StepInput {
        kernel: Some(step.peer.kernel.clone()),
        model: step.modelId.clone(),
        effort: step.effort.clone(),
        readOnly: step.readOnly,
        ..Default::default()
    };
    let member = create(control, main, flow, &input, &step.title, &mut drafts).await?;
    Ok((member.found.peer, drafts))
}

type Picks = fn(&AcpConfigOption) -> bool;

/// 几个都叫这个名字时怎么写明。来源也一样的只能写编号。
fn several(vendor: AcpVendorId, wanted: &str, named: &[&AcpConfigChoice]) -> String {
    let sources: Vec<String> = peers::bySource(vendor, named.iter().copied()).into_iter().filter_map(|(source, _)| source).collect();
    if sources.len() == named.len() {
        return format!("「{wanted}」有几个来源：{}。用 source 写明用哪个", sources.join("、"));
    }
    let lines = named.iter().map(|choice| format!("{} {}", peers::sourceOf(vendor, choice).unwrap_or_default(), choice.value));
    format!("有几个都叫「{wanted}」，把 model 写成编号：{}", lines.collect::<Vec<_>>().join("、"))
}

/// 没有这个来源或模型时列出可以用的。来源写对了只列它的，否则每个来源都列到，免得长的把别的挤掉。
fn absent(vendor: AcpVendorId, choices: &[AcpConfigChoice], wanted: &str, source: Option<&str>) -> String {
    let mut groups = peers::bySource(vendor, choices);
    let head = match source {
        Some(source) if groups.iter().all(|(own, _)| own.as_deref() != Some(source)) => {
            format!("没有「{source}」这个来源，名字要一字不差，也可能是暂时取不到。它是主人指定的就先告诉主人，不要换别家。现在有")
        }
        _ => {
            groups.retain(|(own, _)| source.is_none() || own.as_deref() == source);
            format!("没有「{wanted}」，可以用")
        }
    };
    let share = namesChars / groups.len().max(1);
    let lines = groups.into_iter().map(|(own, names)| {
        let own = own.map(|own| format!("{own}：")).unwrap_or_default();
        let (names, cut) = post::clip(&names.join("、"), share);
        format!("{own}{names}{}", if cut { "……" } else { "" })
    });
    format!("{head}：{}", lines.collect::<Vec<_>>().join("；"))
}

/// 按编号或显示名选一项，返回选过之后的全部选项。`dsh` 的模型列表可能比会话晚到，选不到时等一等再看。
/// 几个来源都有这个模型、又没写明用哪个时报错，不替主会话选：选错了用量会记到别处。
/// 已经选中的也照样选一次，`dsh` 才不会再替它换默认模型。
async fn choose(
    hub: &KernelHub,
    id: &str,
    mut options: Vec<AcpConfigOption>,
    picks: Picks,
    wanted: &str,
    source: Option<&str>,
) -> Result<Vec<AcpConfigOption>, String> {
    let (vendor, wanted) = (hub.vendorId(), wanted.trim());
    let mut looks = optionLooks;
    let request = loop {
        let option = options.iter().find(|option| picks(option));
        let choices = option.map(|option| option.options.as_slice()).unwrap_or_default();
        let named: Vec<&AcpConfigChoice> = choices
            .iter()
            .filter(|choice| choice.name.eq_ignore_ascii_case(wanted))
            .filter(|choice| source.is_none() || peers::sourceOf(vendor, choice).as_deref() == source)
            .collect();
        let byId = |same: fn(&str, &str) -> bool| choices.iter().find(|choice| same(&choice.value, wanted));
        let exact = option.and_then(|option| option.choice(wanted)).or_else(|| byId(str::eq_ignore_ascii_case));
        if exact.is_none() && named.len() > 1 {
            return Err(several(vendor, wanted, &named));
        }
        if let Some((option, found)) = option.zip(exact.or(named.first().copied())) {
            break AcpSetConfigRequest { configId: option.id.clone(), value: found.value.clone(), forNewSessions: false };
        }
        looks -= 1;
        if looks == 0 {
            return Err(absent(vendor, choices, wanted, source));
        }
        tokio::time::sleep(optionPoll).await;
        if let Ok((detail, _)) = hub.relayView(id) {
            options = detail.configOptions;
        }
    };
    hub.setConfigOption(id, request).await.map(|done| done.configOptions).map_err(|error| error.message)
}

// ---- 授权卡 ----

async fn ask(control: &Control, main: &Peer, title: &str, question: String, yes: &str, toolArgs: Value) -> Result<(), String> {
    let ask = ApprovalAsk {
        source: format!("会话 · {}", post::titleOf(main)),
        title: title.to_owned(),
        question,
        options: vec![yes.to_owned(), refuse.to_owned()],
        toolArgs,
    };
    let choice = control.harnessHub().toolkitApprovals().ask(ask).await.map_err(|error| error.message)?;
    if choice == yes { Ok(()) } else { Err(refused.to_owned()) }
}

async fn confirmPlan(control: &Control, me: &Found, flow: &Flow, steps: &[Step], plan: Value) -> Result<(), String> {
    let mut lines: Vec<String> = steps.iter().enumerate().map(|(at, step)| {
        let who = if step.own {
            let parts = [Some(kernelName(&step.peer.kernel)), step.model.as_deref(), step.source.as_deref()];
            parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
        } else {
            describe(&step.peer)
        };
        let rights = if step.readOnly { "只读" } else { "可写" };
        let check = step.check.as_ref().map(|command| format!("\n检查命令：{command}")).unwrap_or_default();
        format!("{}. {}：{who}，{rights}{check}", at + 1, step.title)
    }).collect();
    if steps.iter().any(|step| step.check.is_some()) {
        lines.push(checkNote.to_owned());
    }
    // 工作流已经有步骤时，这是中途加的。
    let (title, head) = if flow.steps.is_empty() {
        ("开始工作流", format!("「{}」，最多 {} 轮。", flow.title, flow.limit))
    } else {
        ("给工作流加步骤", format!("「{}」要加 {} 步。", flow.title, steps.len()))
    };
    ask(control, &me.peer, title, format!("{head}\n\n{}", lines.join("\n\n")), begin, plan).await
}

/// 步骤用到的远端终端：不在手里，或对方权限比上次同意时高的，逐个问主人。主人可能正用着它，完全访问也要问。
/// 返回同意过的步骤与对方档位；新接管的终端记进 `taken`。
pub(super) async fn takeover(
    control: &Control,
    flow: &Flow,
    steps: &[&Step],
    taken: &mut Vec<String>,
) -> Result<Cleared, String> {
    let (hub, run) = (control.harnessHub(), runName(&flow.id));
    let mut cleared = Vec::new();
    for step in steps.iter().filter(|step| step.remote()) {
        let found = peers::find(control, &step.peer.key, &step.peer.directory).await?;
        let Station::Terminal { terminal: Some(terminal), .. } = &found.station else {
            return Err(format!("「{}」：{closedTerminal}", step.title));
        };
        let theirs = found.level().await;
        let (level, held) = (theirs.unwrap_or(AccessLevel::Full), hub.holdsControl(&terminal.terminalId, &run));
        if held && level <= step.cleared {
            continue;
        }
        let mut question = format!(
            "让工作流「{}」用{}做「{}」，结束时交还？对方权限：{}。你在终端里按任意键就能收回。",
            flow.title,
            describe(&step.peer),
            step.title,
            levelName(theirs)
        );
        if let Some(command) = &step.check {
            question.push_str(&format!("\n\n检查命令：{command}\n{checkNote}"));
        }
        // 开头会写上主会话的标题，一起查。
        let secrets = secretHits([step.task.as_str(), flow.main.title.as_str()]);
        if !secrets.is_empty() {
            question.push_str(&format!("\n\n任务内容{}，会发到这台主机。", secrets.join("、")));
        }
        ask(control, &flow.main, "接管远端终端", question, takeOver, json!(step.task)).await?;
        hub.takeover(&terminal.terminalId, &run, &flow.title).await.map_err(|error| error.message)?;
        if !held {
            taken.push(terminal.terminalId.clone());
        }
        cleared.push((step.id.clone(), level));
    }
    Ok(cleared)
}

/// 主人没在卡片上看过的检查命令，主会话已经不是完全访问时先问。
pub(super) async fn confirmCheck(control: &Control, flow: &Flow, step: &Step, command: &str) -> Result<(), String> {
    if drive::lead(control, flow).await.is_ok_and(|main| levelOf(&main) == AccessLevel::Full) {
        return Ok(());
    }
    let place = step.peer.host.as_deref().unwrap_or("这台电脑");
    let question = format!("工作流「{}」做完「{}」后要在{place}上运行：\n\n{command}\n\n{checkNote}", flow.title, step.title);
    ask(control, &flow.main, "运行检查命令", question, allow, json!(command)).await.map_err(|_| "主人没有同意".to_owned())
}

// ---- workflowNext ----

pub(super) async fn next(control: &Arc<Control>, me: &Found, input: Map<String, Value>) -> Result<Value, String> {
    let NextInput { send, add, finish } = parse(input)?;
    let links = control.sessions();
    let key = &me.peer.key;
    let Some(flow) = links.flows.led(key) else {
        let halted = links.flows.shown(key).is_some_and(|flow| flow.main.key == *key && flow.summary.is_none());
        let note = if halted { "主人停止了这个工作流。不要自己再开一个，先问主人想怎么做" } else { "没有进行中的工作流，用 workflowStart 开始" };
        return Err(note.to_owned());
    };
    if let Some(summary) = finish {
        if !send.is_empty() || !add.is_empty() {
            return Err("finish 不能和 send、add 一起用".to_owned());
        }
        drive::finish(control, &flow.id, summary).ok_or("工作流已经结束")?;
        return outcome(control, &flow.id, "工作流已经结束，向主人汇报结果");
    }
    // 什么都没给就是查进度。
    let asks = send.is_empty() && add.is_empty();
    let waits = match flow.status {
        FlowStatus::Paused => {
            let reason = flow.reason.as_deref().unwrap_or_default();
            Some(format!("工作流已暂停：{reason}。等主人在输入框上方点「继续」，或者用 finish 结束"))
        }
        FlowStatus::Running => Some("还有步骤在跑，都做完后会叫醒你。要提前结束就用 finish".to_owned()),
        _ if links.book.reporting(&flow.id) => Some("这一轮的结论还没交给你，结束这一轮就会收到".to_owned()),
        _ => asks.then(|| "等你安排：用 send 或 add 接着做，全部完成时用 finish 结束".to_owned()),
    };
    if let Some(note) = waits {
        return if asks { outcome(control, &flow.id, &note) } else { Err(note) };
    }
    let (stopped, mut drafts) = (links.flows.token(&flow.id), Drafts::new(control, &flow));
    let settled = async {
        let chosen: Vec<&Step> = flow.steps.iter().filter(|step| send.iter().any(|order| order.step == step.id)).collect();
        for step in chosen.iter().filter(|step| step.remote()) {
            let target = peers::find(control, &step.peer.key, &step.peer.directory).await?;
            let text = send.iter().find(|order| order.step == step.id).and_then(|order| order.message.as_deref());
            consent(control, me, &target, target.level().await, Want::Task(text.unwrap_or(&step.task))).await?;
        }
        let cleared = takeover(control, &flow, &chosen, &mut drafts.terminals).await?;
        Ok::<_, String>((cleared, prepare(control, me, &flow, add, &mut drafts).await?))
    };
    // 等主人点头时工作流可能停了：撤下卡片，刚接管的交还。
    let (cleared, added) = tokio::select! {
        biased;
        _ = stopped.cancelled() => return Err("工作流已经停止".to_owned()),
        settled = settled => settled?,
    };
    let orders = send.into_iter().map(|order| Order { step: order.step, message: order.message }).collect();
    let flow = links.flows.decide(&flow.id, orders, added, cleared)?;
    drafts.keep();
    if flow.status == FlowStatus::Paused {
        links.flows.tell(&flow.id);
        return outcome(control, &flow.id, "工作流先停在这里，等主人在输入框上方点「继续」后照这次的安排接着做。告诉主人原因并结束这一轮");
    }
    drive::advance(control, &flow.id);
    outcome(control, &flow.id, "已经安排。结束这一轮，各步都做完后会叫醒你")
}
