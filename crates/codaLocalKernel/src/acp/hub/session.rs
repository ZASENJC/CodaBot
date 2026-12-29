//! 单个 ACP 会话的状态和事件投影。连接配对、会话锁、广播和收尾计时由 Hub 负责。
use crate::acp::{
    api::{
        AcpConfigOption, AcpContextUsage, AcpGoal, AcpLiveKind, AcpMessage, AcpMessageAttachment, AcpMessagePart, AcpNotice,
        AcpPlanEntry, AcpRetry, AcpSessionSummary, AcpSlashCommand, AcpStreamEvent, AcpTask, AcpTaskStatus,
        AcpTierInfo, AcpToolCall, AcpUsage,
    },
    dshHost::DshConfirm,
    dshRouter::{fullAccessPreset, presetModeOption},
    dshView, grok,
    live::{LiveState, LiveStep},
    mapper::{
        acpToolLane, extractContentText, extractFocusFromTool, extractRichContentPart,
        extractStepsFromTool, isModeOption, isModelOption, parseCommands, parseConfigOptions, parseContextUsage,
        parsePlanUpdate, parseToolCall,
    },
    protocol::AcpConnection,
    timestamp::{extractUpdateTimestamp, nowMs},
};
use crate::{
    parts::{addText, collaborationOption, errorNotice, finishTask, placePart, planOptionId, settleNotices, writeText},
    scope::{AskHold, Confirm, SessionScope},
    titleText,
};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use uuid::Uuid;

/// 同一回合的追加输入共享首条用户消息的 UUID。独立保存，不受历史裁剪与回放替换影响。
struct ActiveTurn {
    modelValue: Option<String>,
    id: Uuid,
    startedAtMs: i64,
    pending: usize,
    /// 提问已有答复、内核还在接着做（`dsh` 的目标下一轮等）：先记下，等它停下再结束回合。
    outcome: Option<TurnEnd>,
}

/// 回合怎么结束的。
#[derive(Clone, Debug)]
pub(super) enum TurnEnd {
    Stopped(String),
    Failed { message: String, code: Option<String> },
}

pub(super) enum Settlement {
    Stale,
    Pending,
    /// 答复齐了，内核还在跑。
    Working,
    Finished(Closing),
}

/// 一个已经结束的回合要告诉页面的事。
pub(super) struct Closing {
    pub(super) end: TurnEnd,
    pub(super) usage: Option<AcpUsage>,
    pub(super) background: bool,
    /// 消息流里跟着变的提示：没做完的过程、失败原因。
    pub(super) notices: Vec<AcpMessagePart>,
}

impl Closing {
    /// 按顺序告诉页面。
    pub(super) fn events(self, sessionId: &str) -> Vec<AcpStreamEvent> {
        let parts = self.notices.into_iter().map(|part| AcpStreamEvent::TurnPart { sessionId: sessionId.to_owned(), part });
        let mut events: Vec<_> = parts.collect();
        events.push(match self.end {
            TurnEnd::Stopped(stopReason) => {
                AcpStreamEvent::TurnDone { sessionId: sessionId.to_owned(), stopReason, usage: self.usage.clone() }
            }
            TurnEnd::Failed { message, code } => AcpStreamEvent::TurnError { sessionId: sessionId.to_owned(), message, code },
        });
        events.push(turnEvent(sessionId.to_owned(), false, Some(self.background), self.usage));
        events
    }
}

/// 插件报来的 `dsh` 运行情况。ACP 只在回答提问时才说得清回合何时结束，内核自己接着做的部分要看这里。
#[derive(Default)]
pub(super) struct DshState {
    /// 内核是否在跑；插件没连上时为空，回合只看 ACP 的答复。
    pub(super) running: Option<bool>,
    /// 最近一次停下来的原因。
    pub(super) end: Option<TurnEnd>,
    /// 是否在计划模式；还没问到、或这个版本没有时为空。
    pub(super) plan: Option<bool>,
    /// 这一回合各次生成累计的用量。
    pub(super) spent: Option<AcpUsage>,
    /// 授权理由，按工具调用编号存放：插件与 ACP 走两条通道，先后不定。
    pub(super) reasons: HashMap<String, String>,
    /// 还没做完的斜线命令所在的回合。
    pub(super) command: Option<Uuid>,
    /// 这个会话里可用的斜线命令名（不含技能）。
    pub(super) commands: HashSet<String>,
}

/// （路由, 会话记着的模型编号）→ 目录里现在的编号。
pub(super) type ModelAlias = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

pub(super) struct SessionState {
    pub(super) sessionId: String,
    pub(super) directory: String,
    /// 属于 Harness 还是 Science，决定注入的工具包、权限与事件去向。
    pub(super) scope: SessionScope,
    pub(super) title: String,
    turn: Option<ActiveTurn>,
    pub(super) replaying: bool,
    /// 该会话是否已在对应工程的 `agy` 进程中创建或载入并保持活跃；该进程断开或重启时清零。
    pub(super) loaded: bool,
    /// 该会话当前绑定的工程专属 `agy acp` 连接；用于精确路由与单工程断线隔离。
    pub(super) conn: Option<Arc<AcpConnection>>,
    pub(super) grokCatalog: Option<Arc<grok::Catalog>>,
    /// 新建时确认的模型或用户最近一次选择，不能被 CLI 自动换模覆盖。
    pub(super) grokModel: Option<String>,
    pub(super) configOptions: Vec<AcpConfigOption>,
    /// 会话模式来自旧版 ACP `modes`（agy 的 `configOptions` 里没有模式项）：切换走 `session/set_mode`。
    pub(super) legacyModes: bool,
    /// 会话模式项是由模型路由插件上报的权限预设合成的（`dsh`）：切换走插件，`dsh` 自己更新配置项时保留它。
    pub(super) presetMode: bool,
    /// 会话自己用着的权限预设，重新载入后按它恢复，不套用之后在别的会话里选的；完全访问不恢复。
    pub(super) preset: Option<String>,
    /// 插件在当前进程里为这个会话生效的逐项确认程度（`dsh`）；重新载入后从头设置。
    pub(super) confirm: DshConfirm,
    /// 正在处理远端来信或其他会话的消息，权限锁在较低的一档。
    pub(super) held: Option<AskHold>,
    /// 新建的 `dsh` 会话还没选过模型、也没发过消息：默认模型不能用时由 `alignModel` 换掉。
    pub(super) modelPending: bool,
    /// 只有 `dsh` 会话才有，见 [`Self::alignModelValue`]。
    pub(super) modelAlias: Option<ModelAlias>,
    pub(super) commands: Vec<AcpSlashCommand>,
    pub(super) tier: Option<AcpTierInfo>,
    pub(super) messages: Vec<AcpMessage>,
    pub(super) usage: Option<AcpUsage>,
    pub(super) contextUsage: Option<AcpContextUsage>,
    pub(super) plan: Vec<AcpPlanEntry>,
    pub(super) focus: Option<String>,
    pub(super) stopReason: Option<String>,
    /// 本会话注入的远程工具包授权（`A-D11`）；会话关闭、重新载入或 agy 断开时吊销。
    pub(super) toolsFull: bool,
    pub(super) toolkitGrant: Option<String>,
    /// 收到过远端来信，或收下过读过不可信内容的会话的消息：之后的授权卡按读过不可信内容处理。
    pub(super) tainted: bool,
    /// 实时收到、还没跑完的非守护命令（`execute` 类工具调用）；回合结束时它们还在跑就是后台任务。
    openCommands: HashSet<String>,
    /// 没有进行中的回合时 agy 仍在输出或发卡片（后台命令跑完后自己醒来接着汇报）；`lastActivity` 后安静满
    /// `autonomousQuiet` 即算说完。
    pub(super) autonomous: bool,
    pub(super) lastActivity: Instant,
    /// 最近一次推给页面的后台运行态：没有进行中的回合，但还有后台命令在跑或 agy 自己在接着输出。
    pub(super) background: bool,
    /// 最近一次被访问、发消息或收到更新的时间，会话太多时先卸下最久没用的。
    pub(super) lastTouched: Instant,
    /// 当前会话经 `coda-browser` 工具包（含子代理调用）打开的受控浏览器会话 ID。
    pub(super) browserSessionId: Option<String>,
    /// `dsh` 正在生成、还没定稿的实时内容与对账状态（`live.rs`）。
    pub(super) live: LiveState,
    /// 子代理与后台任务。
    pub(super) tasks: Vec<AcpTask>,
    pub(super) goal: Option<AcpGoal>,
    /// 模型请求正在重试；有新输出就清掉。
    pub(super) retry: Option<AcpRetry>,
    /// 只有 `dsh` 会话才有。
    pub(super) dsh: Option<DshState>,
}

impl SessionState {
    pub(super) fn new(sessionId: String, directory: String, scope: SessionScope) -> Self {
        let now = Instant::now();
        Self {
            sessionId,
            directory,
            scope,
            title: String::new(),
            turn: None,
            replaying: false,
            loaded: false,
            conn: None,
            grokCatalog: None,
            grokModel: None,
            configOptions: Vec::new(),
            legacyModes: false,
            presetMode: false,
            preset: None,
            confirm: DshConfirm::Off,
            held: None,
            modelPending: false,
            modelAlias: None,
            commands: Vec::new(),
            tier: None,
            messages: Vec::new(),
            usage: None,
            contextUsage: None,
            plan: Vec::new(),
            focus: None,
            stopReason: None,
            toolsFull: false,
            toolkitGrant: None,
            tainted: false,
            openCommands: HashSet::new(),
            autonomous: false,
            lastActivity: now,
            background: false,
            lastTouched: now,
            browserSessionId: None,
            live: LiveState::default(),
            tasks: Vec::new(),
            goal: None,
            retry: None,
            dsh: None,
        }
    }

    /// 由宿主定死的权限；平时为空。
    pub(super) fn fixed(&self) -> Option<Confirm> {
        self.scope.fixed(self.held.as_ref())
    }

    /// 回合或后台活动还没停下，这时不能锁定或恢复权限。
    pub(super) fn working(&self) -> bool {
        self.running() || self.background
    }

    /// 还没处理完的那次锁定。
    pub(super) fn engaged(&self) -> Option<&AskHold> {
        AskHold::engaged(self.held.as_ref(), self.working())
    }

    /// 接着开始的回合会按哪个模式跑：锁定的那一轮已经结束时，算恢复后的。
    pub(super) fn nextMode(&self) -> Option<&str> {
        if let Some(hold) = self.held.as_ref().filter(|_| self.engaged().is_none()) {
            return Some(&hold.previous);
        }
        self.configOptions.iter().find(|option| isModeOption(option)).map(|option| option.currentValue.as_str())
    }

    pub(super) fn boundTo(&self, conn: &Arc<AcpConnection>) -> bool {
        self.conn
            .as_ref()
            .is_some_and(|bound| Arc::ptr_eq(bound, conn))
    }

    pub(super) fn running(&self) -> bool {
        self.turn.is_some()
    }

    /// 重新载入或分叉后要沿用的权限预设；完全访问不沿用。
    pub(super) fn keptPreset(&self) -> Option<String> {
        if !self.presetMode {
            return self.preset.clone();
        }
        let current = self.held.as_ref().map(|hold| hold.previous.clone());
        let mode = || self.configOptions.iter().find(|option| isModeOption(option)).map(|option| option.currentValue.clone());
        current.or_else(mode).filter(|preset| preset != fullAccessPreset)
    }

    /// 没有任何正在进行的事，可以先从内核里卸下。`dsh` 的完全访问与计划模式重新载入后不会恢复，也留着。
    pub(super) fn settled(&self) -> bool {
        let busy = self.running() || self.background || self.autonomous || self.replaying || self.held.is_some() || self.browserSessionId.is_some();
        let working = self.tasks.iter().any(|task| task.status.open()) || self.goal.as_ref().is_some_and(|goal| goal.status == "active");
        let sticky = self.dsh.as_ref().is_some_and(|dsh| {
            let full = self.configOptions.iter().any(|option| isModeOption(option) && option.currentValue == fullAccessPreset);
            full || dsh.plan == Some(true) || dsh.running == Some(true)
        });
        !(busy || working || sticky)
    }

    pub(super) fn startedAtMs(&self) -> Option<i64> {
        self.turn.as_ref().map(|turn| turn.startedAtMs)
    }

    /// 正在进行的回合，以及它还有几条提问没得到答复。
    pub(super) fn turnState(&self) -> Option<(Uuid, usize)> {
        self.turn.as_ref().map(|turn| (turn.id, turn.pending))
    }

    /// 插件连着，运行状态由它报。
    pub(super) fn tracked(&self) -> bool {
        self.dsh.as_ref().is_some_and(|dsh| dsh.running.is_some())
    }

    pub(super) fn turnModel(&self) -> Option<&str> {
        self.turn.as_ref()?.modelValue.as_deref()
    }

    fn openTurn(&mut self, id: Uuid) -> &mut ActiveTurn {
        if self.turn.is_none()
            && let Some(dsh) = self.dsh.as_mut()
        {
            dsh.spent = None;
            dsh.end = None;
        }
        self.stopReason = None;
        self.focus = None;
        self.lastTouched = Instant::now();
        // 未完成的后台命令继续跟踪，回合结束时再决定是否显示为后台运行。
        self.autonomous = false;
        self.background = false;
        let modelValue = if self.turn.is_some() {
            None
        } else if self.grokCatalog.is_some() {
            self.confirmedGrokModel().map(str::to_owned)
        } else {
            self.configOptions.iter().find(|option| option.isModel())
                .and_then(|option| option.current()).map(|choice| choice.value.clone())
        };
        self.turn.get_or_insert_with(|| ActiveTurn {
            modelValue,
            id,
            startedAtMs: i64::try_from(nowMs()).unwrap_or(i64::MAX),
            pending: 0,
            outcome: None,
        })
    }

    /// 提交一次提问。`message` 为空时是斜线命令一类不算主人发言的操作。
    pub(super) fn beginPrompt(&mut self, messageId: Uuid, message: Option<&AcpMessage>) -> Uuid {
        let turn = self.openTurn(messageId);
        turn.pending += 1;
        let id = turn.id;
        self.modelPending = false;
        self.messages.extend(message.cloned());
        id
    }

    /// 内核没等提问自己开始跑。已有回合时并进去，返回是否新开了回合。
    pub(super) fn beginOwn(&mut self) -> bool {
        let fresh = self.turn.is_none();
        if fresh {
            self.openTurn(Uuid::new_v4());
        }
        fresh
    }

    /// 同一连接上关闭、重开同名会话后，旧的成功和失败回执均不能触碰新回合。
    pub(super) fn settlePrompt(&mut self, id: Uuid, end: TurnEnd, usage: Option<&AcpUsage>) -> Settlement {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.id == id && turn.pending > 0) else {
            return Settlement::Stale;
        };
        if let Some(usage) = usage {
            self.usage = Some(usage.clone());
        }
        turn.pending -= 1;
        if turn.pending > 0 {
            return Settlement::Pending;
        }
        if self.dsh.as_ref().is_some_and(|dsh| dsh.running == Some(true)) {
            turn.outcome = Some(end);
            return Settlement::Working;
        }
        // 失败时插件说得更细，带着错误码。
        let told = self.dsh.as_mut().and_then(|dsh| dsh.end.take()).filter(|told| matches!(told, TurnEnd::Failed { .. }));
        let end = told.filter(|_| matches!(end, TurnEnd::Failed { .. })).unwrap_or(end);
        let mut closing = self.closeTurn(end);
        closing.usage = closing.usage.or_else(|| usage.cloned());
        Settlement::Finished(closing)
    }

    /// 内核已经停下、提问也都有了答复，才结束回合；`id` 对不上说明早已换成别的回合。
    pub(super) fn settleIdle(&mut self, id: Uuid) -> Option<Closing> {
        let turn = self.turn.as_ref().filter(|turn| turn.id == id && turn.pending == 0)?;
        let dsh = self.dsh.as_ref();
        if dsh.is_some_and(|dsh| dsh.running == Some(true)) {
            return None;
        }
        let end = dsh.and_then(|dsh| dsh.end.clone()).or_else(|| turn.outcome.clone());
        Some(self.closeTurn(end.unwrap_or_else(|| TurnEnd::Stopped("end_turn".to_owned()))))
    }

    /// 不论提问有没有答复都结束回合（命令中止、插件断开）。
    pub(super) fn closeTurn(&mut self, end: TurnEnd) -> Closing {
        let turn = self.turn.take();
        self.retry = None;
        let spent = self.dsh.as_mut().and_then(|dsh| dsh.spent.take());
        if spent.is_some() {
            self.usage.clone_from(&spent);
        }
        let failed = matches!(&end, TurnEnd::Failed { .. });
        // 正常完成的非守护命令可继续在后台运行，失败或主动取消则撤下。
        let halted = failed || matches!(&end, TurnEnd::Stopped(reason) if reason == "cancelled");
        let recent = self.messages.iter_mut().rev().take(4);
        let mut notices: Vec<_> = recent.flat_map(|msg| settleNotices(&mut msg.parts, !halted)).collect();
        match &end {
            TurnEnd::Stopped(reason) => {
                self.focus = None;
                self.stopReason = Some(reason.clone());
                if let Some(last) = self.messages.last_mut()
                    && last.role == "assistant"
                {
                    last.createdAt = nowMs();
                }
            }
            TurnEnd::Failed { message, .. } => {
                let part = errorNotice(format!("error-{}", turn.map(|turn| turn.id).unwrap_or_default()), message, None);
                placePart(&mut self.messages, part.clone());
                notices.push(part);
            }
        }
        if halted {
            self.clearBackground();
        }
        self.background = self.backgroundNow();
        Closing { end, usage: spent, background: self.background, notices }
    }

    /// 进程已退出：没结束的任务都算停止，重试也不会再有了。
    pub(super) fn dropTasks(&mut self) -> Vec<AcpStreamEvent> {
        if let Some(dsh) = self.dsh.as_mut() {
            *dsh = DshState { plan: dsh.plan, ..DshState::default() };
        }
        let mut events: Vec<_> = self.endRetry().into_iter().collect();
        for task in self.tasks.iter_mut().filter(|task| task.status.open()) {
            finishTask(task, AcpTaskStatus::Stopped, None);
            events.push(AcpStreamEvent::Task { sessionId: self.sessionId.clone(), task: task.clone() });
        }
        events
    }

    pub(super) fn backgroundNow(&self) -> bool {
        !self.running()
            && (!self.openCommands.is_empty() || self.autonomous || self.tasks.iter().any(|task| task.status.open()))
    }

    /// 取消、出错、断开或重新载入后 agy 那边已没有这些后台命令，清掉跟踪。
    pub(super) fn clearBackground(&mut self) {
        self.openCommands.clear();
        self.autonomous = false;
    }

    /// 记下一次输出；没有进行中的回合时算 agy 自己接着输出，返回是否刚开始、需要起收尾计时。
    pub(super) fn noteActivity(&mut self) -> bool {
        self.lastActivity = Instant::now();
        if self.running() || self.autonomous || self.tracked() {
            return false;
        }
        self.autonomous = true;
        true
    }

    /// 守护命令（如开发服务器）本就常驻、回合照常结束，不算后台任务；带唤醒计时（`NotificationTimeoutSeconds`）的
    /// 守护命令说明 agy 打算回来汇报，照样算。
    fn trackCommand(&mut self, tool: &AcpToolCall) {
        if self.tracked() {
            return;
        }
        let open = matches!(tool.status.as_str(), "pending" | "in_progress");
        let command = tool.kind == "execute" || tool.name == "run_command";
        let daemon = tool.args.get("IsDaemon").and_then(Value::as_bool) == Some(true);
        let wakeup = tool
            .args
            .get("NotificationTimeoutSeconds")
            .and_then(Value::as_f64)
            .is_some_and(|secs| secs > 0.0);
        if open && command && (!daemon || wakeup) {
            self.openCommands.insert(tool.toolCallId.clone());
        } else {
            self.openCommands.remove(&tool.toolCallId);
        }
    }

    /// 换上内核给的新配置项。模式来自旧版 `modes` 或权限预设时内核的配置项里没有它，保留合成的那一项。
    pub(super) fn replaceConfigOptions(&mut self, mut options: Vec<AcpConfigOption>) {
        if (self.legacyModes || self.presetMode)
            && !options.iter().any(isModeOption)
            && let Some(mode) = self.configOptions.iter().find(|o| isModeOption(o)).cloned()
        {
            options.push(mode);
        }
        if let Some(active) = self.dsh.as_ref().and_then(|dsh| dsh.plan) {
            options.push(collaborationOption(active.then_some("plan")));
        }
        if let Some(catalog) = &self.grokCatalog {
            catalog.project(&mut options);
            if let Some(model) = options.iter_mut().find(|o| o.isModel())
                && self.grokModel.as_deref() != Some(model.currentValue.as_str())
            {
                model.currentValue.clear();
            }
        }
        self.configOptions = options;
        self.alignModelValue();
    }

    /// 用户在站点换了默认分组后，同一条模型的编号会变。内核照旧记着旧编号，请求由模型桥换算；
    /// 它把目录里没有的当前模型另列一行，这里去掉那一行，选中现在的条目，不当成已下线。
    pub(super) fn alignModelValue(&mut self) {
        let Some(alias) = &self.modelAlias else { return };
        let Some(option) = self.configOptions.iter_mut().find(|option| isModelOption(option)) else { return };
        let parse = |value: &str| serde_json::from_str::<(String, String)>(value).ok();
        let Some((route, saved)) = parse(&option.currentValue) else { return };
        let Some(id) = alias(&route, &saved).filter(|id| *id != saved) else { return };
        let wanted = Some((route, id));
        let Some(value) = option.options.iter().find(|choice| parse(&choice.value) == wanted).map(|choice| choice.value.clone()) else { return };
        option.options.retain(|choice| choice.value != option.currentValue);
        option.currentValue = value;
    }

    /// 计划模式也由插件上报，合成「模式」开关。返回配置项是否有变化。
    pub(super) fn syncPlanMode(&mut self, active: bool) -> bool {
        let Some(dsh) = self.dsh.as_mut() else { return false };
        if dsh.plan.replace(active) == Some(active) {
            return false;
        }
        self.configOptions.retain(|option| option.id != planOptionId);
        self.configOptions.push(collaborationOption(active.then_some("plan")));
        true
    }

    /// 有了新输出，之前的重试提示就过去了。
    pub(super) fn endRetry(&mut self) -> Option<AcpStreamEvent> {
        self.retry.take().map(|_| AcpStreamEvent::Retry {
            sessionId: self.sessionId.clone(),
            retry: AcpRetry::default(),
        })
    }

    /// 按编号改一个工具调用，返回改过的副本。
    pub(super) fn editTool(&mut self, toolCallId: &str, change: impl FnOnce(&mut AcpToolCall, &str)) -> Option<AcpToolCall> {
        let directory = self.directory.as_str();
        let tool = self.messages.iter_mut().rev().flat_map(|msg| msg.parts.iter_mut().rev()).find_map(|part| match part {
            AcpMessagePart::Tool { tool } if tool.toolCallId == toolCallId => Some(tool.as_mut()),
            _ => None,
        })?;
        change(tool, directory);
        Some(tool.clone())
    }

    /// 按插件上报的预设表与本会话当前预设合成（或更新）「权限」模式项；表或当前预设还不知道时不动。返回配置项是否有变化。
    pub(super) fn syncPresetMode(
        &mut self,
        table: Option<&[String]>,
        current: Option<&str>,
    ) -> bool {
        let (Some(table), Some(current)) = (table, current) else {
            return false;
        };
        if table.is_empty() {
            return false;
        }
        let option = presetModeOption(table, current);
        self.presetMode = true;
        match self.configOptions.iter_mut().find(|o| isModeOption(o)) {
            Some(existing) => {
                let same = existing.currentValue == option.currentValue
                    && existing.options.len() == option.options.len()
                    && existing
                        .options
                        .iter()
                        .zip(&option.options)
                        .all(|(a, b)| a.value == b.value);
                if same {
                    return false;
                }
                *existing = option;
            }
            None => self.configOptions.push(option),
        }
        true
    }

    fn ensureAssistantMessage(&mut self, createdAt: u64) -> &mut AcpMessage {
        let needNew = self
            .messages
            .last()
            .is_none_or(|msg| msg.role != "assistant");
        if needNew {
            self.messages.push(AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "assistant".to_owned(),
                text: String::new(),
                parts: Vec::new(),
                attachments: Vec::new(),
                createdAt,
            });
        } else if createdAt > 0
            && let Some(last) = self.messages.last_mut()
            && last.createdAt == 0
        {
            last.createdAt = createdAt;
        }
        self.messages.last_mut().expect("assistant message pushed")
    }

    fn pushUserChunk(&mut self, text: &str, createdAt: u64) {
        let needNew = self.messages.last().is_none_or(|msg| msg.role != "user");
        if needNew {
            self.messages.push(AcpMessage {
                id: Uuid::new_v4().to_string(),
                role: "user".to_owned(),
                text: text.to_owned(),
                parts: Vec::new(),
                attachments: Vec::new(),
                createdAt,
            });
        } else if let Some(last) = self.messages.last_mut() {
            if last.createdAt == 0 && createdAt > 0 {
                last.createdAt = createdAt;
            }
            last.text.push_str(text);
        }
    }

    fn closeTrailingThinking(&mut self, endedAt: u64) {
        if endedAt == 0 {
            return;
        }
        if let Some(msg) = self.messages.last_mut().filter(|m| m.role == "assistant")
            && let Some(AcpMessagePart::Thinking { endedAt: end, .. }) = msg.parts.last_mut()
            && end.is_none()
        {
            *end = Some(endedAt);
        }
    }

    fn pushAssistantText(&mut self, delta: &str, createdAt: u64) {
        self.closeTrailingThinking(createdAt);
        writeText(self.ensureAssistantMessage(createdAt), delta);
    }

    fn pushAssistantThinking(&mut self, delta: &str, createdAt: u64) {
        let msg = self.ensureAssistantMessage(createdAt);
        if let Some(AcpMessagePart::Thinking { text, endedAt, .. }) = msg.parts.last_mut()
            && endedAt.is_none()
        {
            text.push_str(delta);
        } else {
            msg.parts.push(AcpMessagePart::Thinking {
                text: delta.to_owned(),
                startedAt: (createdAt > 0).then_some(createdAt),
                endedAt: None,
            });
        }
    }

    /// 执行实时对账的结果：转正的块单独成段（页面上它本来就是单独的一段），多出的后缀照常并入并下发。
    fn applyLive(&mut self, steps: Vec<LiveStep>, createdAt: u64, out: &mut Vec<AcpStreamEvent>) {
        for step in steps {
            match step {
                LiveStep::Emit(event) => out.push(*event),
                LiveStep::Commit { kind, text } => {
                    if !matches!(kind, AcpLiveKind::Thinking) {
                        self.closeTrailingThinking(createdAt);
                    }
                    let msg = self.ensureAssistantMessage(createdAt);
                    match kind {
                        AcpLiveKind::Thinking => msg.parts.push(AcpMessagePart::Thinking {
                            text,
                            startedAt: (createdAt > 0).then_some(createdAt),
                            endedAt: (createdAt > 0).then_some(createdAt),
                        }),
                        AcpLiveKind::Text => addText(msg, text),
                        AcpLiveKind::Tool => {}
                    }
                }
                LiveStep::Append { kind, text } => match kind {
                    AcpLiveKind::Thinking => {
                        // 刚转正的那段已经记了结束时间，差的后缀仍并进它。
                        match self.messages.last_mut().and_then(|msg| msg.parts.last_mut()) {
                            Some(AcpMessagePart::Thinking { text: shown, .. }) => shown.push_str(&text),
                            _ => self.pushAssistantThinking(&text, createdAt),
                        }
                        out.push(AcpStreamEvent::TurnThinking {
                            sessionId: self.sessionId.clone(),
                            delta: text,
                        });
                    }
                    AcpLiveKind::Text => {
                        self.pushAssistantText(&text, createdAt);
                        out.push(AcpStreamEvent::TurnText {
                            sessionId: self.sessionId.clone(),
                            delta: text,
                        });
                    }
                    AcpLiveKind::Tool => {}
                },
            }
        }
    }

    /// 按工具调用 ID 找会话里已有的工具调用。
    pub(super) fn findTool(&self, toolCallId: &str) -> Option<&AcpToolCall> {
        self.messages
            .iter()
            .rev()
            .flat_map(|msg| msg.parts.iter().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == toolCallId => {
                    Some(tool.as_ref())
                }
                _ => None,
            })
    }

    /// 有回合、后台命令或历史消息就可读。已载入但仍为空则明确跳过，未载入才需要探测。
    pub(super) fn historyReadable(&self) -> Option<bool> {
        if self.running() || self.background || !self.messages.is_empty() {
            Some(true)
        } else if self.loaded || self.replaying {
            Some(false)
        } else {
            None
        }
    }

    pub(super) fn confirmedGrokModel(&self) -> Option<&str> {
        let selected = self.grokModel.as_deref()?;
        let model = self.configOptions.iter().find(|o| o.isModel())?.current()?;
        (model.value == selected).then_some(selected)
    }

    pub(super) fn summary(&self) -> AcpSessionSummary {
        AcpSessionSummary {
            sessionId: self.sessionId.clone(),
            cwd: self.directory.clone(),
            title: self.title.clone(),
            updatedAt: String::new(),
            running: self.running(),
            background: self.background,
        }
    }

    /// 返回本次增量事件及是否需要启动后台安静期计时。回放只写入快照。
    pub(super) fn applyUpdate(
        &mut self,
        kind: &str,
        update: &Map<String, Value>,
    ) -> (Vec<AcpStreamEvent>, bool) {
        let mut events = Vec::new();
        let time = extractUpdateTimestamp(update)
            .unwrap_or_else(|| if self.replaying { 0 } else { nowMs() });
        let mut settle = false;
        match kind {
            "model_auto_switched" => {
                if self.grokCatalog.is_some() {
                    if let Some(model) = self.configOptions.iter_mut().find(|o| o.isModel()) {
                        model.currentValue.clear();
                    }
                } else if let Some(notice) = grok::modelNotice(update) {
                    let part = AcpMessagePart::Notice(notice);
                    placePart(&mut self.messages, part.clone());
                    if !self.replaying {
                        events.push(AcpStreamEvent::TurnPart { sessionId: self.sessionId.clone(), part });
                    }
                }
            }
            "user_message_chunk" if self.replaying => {
                if let Some(content) = update.get("content") {
                    if let Some(text) = extractContentText(content) {
                        self.pushUserChunk(&text, time);
                    } else if content["type"] == "image" {
                        // 与首发投影一致，历史只保留附件信息，不展开原始图片。
                        let mime = content["mimeType"].as_str().filter(|value| {
                            matches!(*value, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
                        });
                        self.pushUserChunk("", time);
                        if let Some(user) = self.messages.last_mut() {
                            user.attachments.push(AcpMessageAttachment {
                                name: "image".to_owned(),
                                kind: "image".to_owned(),
                                path: None,
                                mimeType: mime.map(str::to_owned),
                            });
                        }
                    }
                }
            }
            "agent_message_chunk" | "agent_thought_chunk" => {
                settle = !self.replaying && self.noteActivity();
                events.extend(self.endRetry());
                let thinking = kind == "agent_thought_chunk";
                self.assistantChunk(update, thinking, time, &mut events);
            }
            _ => {
                if !self.replaying
                    && matches!(
                        kind,
                        "tool_call"
                            | "tool_call_update"
                            | "usage_update"
                            | "plan"
                            | "plan_update"
                            | "plan_removed"
                    )
                {
                    let toolId = if kind == "tool_call" {
                        update.get("toolCallId").and_then(Value::as_str)
                    } else {
                        None
                    };
                    events.extend(self.live.boundary(&self.sessionId, toolId));
                }
                if matches!(kind, "tool_call" | "tool_call_update") {
                    events.extend(self.endRetry());
                    if let Some(incoming) = parseToolCall(update) {
                        settle = self.applyTool(incoming, time, &mut events);
                    }
                } else if let Some(event) = self.applyMetadata(kind, update) {
                    events.push(event);
                }
            }
        }
        (events, settle)
    }

    fn assistantChunk(
        &mut self,
        update: &Map<String, Value>,
        thinking: bool,
        time: u64,
        out: &mut Vec<AcpStreamEvent>,
    ) {
        let Some(content) = update.get("content") else {
            return;
        };
        let Some(text) = extractContentText(content).filter(|t| !t.is_empty()) else {
            if !thinking && let Some(part) = extractRichContentPart(content) {
                if !self.replaying {
                    out.push(AcpStreamEvent::TurnPart {
                        sessionId: self.sessionId.clone(),
                        part: part.clone(),
                    });
                }
                self.closeTrailingThinking(time);
                self.ensureAssistantMessage(time).parts.push(part);
            }
            return;
        };
        if !self.replaying {
            let kind = if thinking {
                AcpLiveKind::Thinking
            } else {
                AcpLiveKind::Text
            };
            let id = update.get("messageId").and_then(Value::as_str);
            let (steps, used) = self.live.content(&self.sessionId, kind, &text, id);
            self.applyLive(steps, time, out);
            if used {
                return;
            }
        }
        if thinking {
            self.pushAssistantThinking(&text, time);
            if !self.replaying {
                out.push(AcpStreamEvent::TurnThinking {
                    sessionId: self.sessionId.clone(),
                    delta: text,
                });
            }
        } else {
            self.pushAssistantText(&text, time);
            if !self.replaying {
                out.push(AcpStreamEvent::TurnText {
                    sessionId: self.sessionId.clone(),
                    delta: text,
                });
            }
        }
    }

    fn applyTool(
        &mut self,
        mut incoming: AcpToolCall,
        time: u64,
        out: &mut Vec<AcpStreamEvent>,
    ) -> bool {
        self.closeTrailingThinking(time);
        if self.dsh.is_some() && self.takePlan(&incoming, out) {
            return false;
        }
        let replaying = self.replaying;
        let directory = self.dsh.is_some().then(|| self.directory.clone());
        let tracked = self.tracked();
        let wasOpen = self.openCommands.contains(&incoming.toolCallId);
        let project = |tool: &mut AcpToolCall| {
            if let Some(directory) = &directory {
                dshView::describe(tool, directory);
            }
            if time > 0 {
                tool.startedAt.get_or_insert(time);
                if matches!(tool.status.as_str(), "completed" | "failed") {
                    tool.endedAt.get_or_insert(time);
                }
            }
            (
                // 步骤由插件按写入结果上报；工具参数只是打算，失败时不能当真。
                if tracked { None } else { extractStepsFromTool(tool) },
                extractFocusFromTool(tool),
                // 回放只写入快照，不再复制完整的工具输出、差异与媒体。
                (!replaying).then(|| tool.clone()),
            )
        };
        // 命令可能跨回合完成，结束通知必须并回原工具。没有第二份可能失效的索引。
        let existing = self
            .messages
            .iter_mut()
            .rev()
            .flat_map(|msg| msg.parts.iter_mut().rev())
            .find_map(|part| match part {
                AcpMessagePart::Tool { tool } if tool.toolCallId == incoming.toolCallId => {
                    Some(tool.as_mut())
                }
                _ => None,
            });
        let (plan, focus, report) = if let Some(tool) = existing {
            mergeTool(tool, incoming);
            project(tool)
        } else {
            let result = project(&mut incoming);
            self.ensureAssistantMessage(time)
                .parts
                .push(AcpMessagePart::Tool {
                    tool: Box::new(incoming),
                });
            result
        };
        let mut settle = false;
        if let Some(tool) = report {
            // 停止后迟到的结束更新不重新点亮后台运行态。
            if wasOpen || matches!(tool.status.as_str(), "pending" | "in_progress") {
                settle = self.noteActivity();
            }
            self.trackCommand(&tool);
            out.push(AcpStreamEvent::TurnTool {
                sessionId: self.sessionId.clone(),
                tool,
            });
        }
        if plan.is_some() || focus.is_some() {
            if let Some(plan) = plan.as_ref() {
                self.plan = plan.clone();
            }
            if let Some(focus) = focus.as_ref() {
                self.focus = Some(focus.clone());
            }
            if !replaying {
                out.push(AcpStreamEvent::SessionUpdated {
                    sessionId: self.sessionId.clone(),
                    plan,
                    focus,
                    title: None,
                    configOptions: None,
                    commands: None,
                    running: None,
                    usage: None,
                    contextUsage: None,
                    background: None,
                    router: None,
                    browserSessionId: None,
                });
            }
        }
        settle
    }

    /// `dsh` 用一次工具调用提交计划：换成计划卡片，不另占一行。
    fn takePlan(&mut self, incoming: &AcpToolCall, out: &mut Vec<AcpStreamEvent>) -> bool {
        let shown = self.messages.iter().rev().take(4).flat_map(|msg| &msg.parts).any(
            |part| matches!(part, AcpMessagePart::Plan { id, .. } if *id == incoming.toolCallId),
        );
        let text = incoming.args["plan"].as_str().filter(|text| incoming.name == dshView::planTool && !text.trim().is_empty());
        if let Some(text) = text.filter(|_| !shown) {
            let part = AcpMessagePart::Plan { id: incoming.toolCallId.clone(), text: text.to_owned() };
            placePart(&mut self.messages, part.clone());
            out.push(AcpStreamEvent::TurnPart { sessionId: self.sessionId.clone(), part });
        }
        let said = incoming.output.as_deref().filter(|_| shown).and_then(|output| dshView::planFeedback(&incoming.toolCallId, output));
        if let Some(part) = said {
            placePart(&mut self.messages, part.clone());
            out.push(AcpStreamEvent::TurnPart { sessionId: self.sessionId.clone(), part });
        }
        shown || text.is_some()
    }

    fn applyMetadata(&mut self, kind: &str, update: &Map<String, Value>) -> Option<AcpStreamEvent> {
        let mut title = None;
        let mut configOptions = None;
        let mut commands = None;
        let mut contextUsage = None;
        let mut plan = None;
        match Metadata::parse(kind, update)? {
            Metadata::Plan(items) => {
                self.plan = items;
                if !self.replaying {
                    plan = Some(self.plan.clone());
                }
            }
            Metadata::Usage(value) => {
                self.contextUsage = Some(value);
                if !self.replaying {
                    contextUsage = self.contextUsage.clone();
                }
            }
            Metadata::Title(value) => {
                self.title = value;
                if !self.replaying {
                    title = Some(self.title.clone());
                }
            }
            Metadata::Options(items) => {
                self.replaceConfigOptions(items);
                if !self.replaying {
                    configOptions = Some(self.configOptions.clone());
                }
            }
            Metadata::Mode(id) => {
                self.configOptions
                    .iter_mut()
                    .find(|o| isModeOption(o))?
                    .currentValue = id;
                if !self.replaying {
                    configOptions = Some(self.configOptions.clone());
                }
            }
            Metadata::Commands(items) => {
                self.commands = items;
                if !self.replaying {
                    commands = Some(self.commands.clone());
                }
            }
        }
        (!self.replaying).then(|| AcpStreamEvent::SessionUpdated {
            sessionId: self.sessionId.clone(),
            title,
            configOptions,
            commands,
            contextUsage,
            plan,
            running: None,
            usage: None,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        })
    }
}

/// 增量通知不携带的字段保留原值。
fn mergeTool(tool: &mut AcpToolCall, incoming: AcpToolCall) {
    if !incoming.name.is_empty() {
        tool.name = incoming.name;
    }
    if !incoming.title.is_empty() {
        tool.title = incoming.title;
    }
    if !incoming.kind.is_empty() && incoming.kind != "other" {
        tool.kind = incoming.kind;
    }
    tool.status = incoming.status;
    if incoming.args.as_object().is_some_and(|m| !m.is_empty()) {
        tool.args = incoming.args;
    }
    if incoming.output.is_some() {
        tool.output = incoming.output;
    }
    if !incoming.diffs.is_empty() {
        tool.diffs = incoming.diffs;
    }
    if !incoming.locations.is_empty() {
        tool.locations = incoming.locations;
    }
    if !incoming.locationDetails.is_empty() {
        tool.locationDetails = incoming.locationDetails;
    }
    if !incoming.media.is_empty() {
        tool.media = incoming.media;
    }
    if !incoming.resourceLinks.is_empty() {
        tool.resourceLinks = incoming.resourceLinks;
    }
    if !incoming.terminalIds.is_empty() {
        tool.terminalIds = incoming.terminalIds;
    }
    // 增量可能只带状态或差异，按合并后的完整调用重新归类。
    tool.lane =
        Some(acpToolLane(&tool.kind, &tool.name, &tool.args, !tool.diffs.is_empty()).to_owned());
}

/// 会话创建回执前和正常运行中使用同一份通知解析。未知扩展或缺少字段均忽略。
enum Metadata {
    Options(Vec<AcpConfigOption>),
    Mode(String),
    Commands(Vec<AcpSlashCommand>),
    Usage(AcpContextUsage),
    Plan(Vec<AcpPlanEntry>),
    Title(String),
}

impl Metadata {
    fn parse(kind: &str, update: &Map<String, Value>) -> Option<Self> {
        Some(match kind {
            "config_option_update" => {
                Self::Options(parseConfigOptions(update.get("configOptions")?))
            }
            "current_mode_update" => Self::Mode(update.get("currentModeId")?.as_str()?.to_owned()),
            "available_commands_update" => {
                Self::Commands(parseCommands(update.get("availableCommands")?))
            }
            "usage_update" => Self::Usage(parseContextUsage(update)?),
            "plan" | "plan_update" => Self::Plan(parsePlanUpdate(update)?),
            "plan_removed" => Self::Plan(Vec::new()),
            "session_info_update" => Self::Title(titleText(update.get("title")?.as_str()?).to_owned()),
            _ => return None,
        })
    }
}

pub(super) struct EarlySessionUpdates {
    pub(super) connPtr: usize,
    pub(super) updatedAt: Instant,
    configOptions: Option<Vec<AcpConfigOption>>,
    currentModeId: Option<String>,
    modelNotice: Option<AcpNotice>,
    commands: Option<Vec<AcpSlashCommand>>,
    contextUsage: Option<AcpContextUsage>,
    plan: Option<Vec<AcpPlanEntry>>,
    title: Option<String>,
}

impl EarlySessionUpdates {
    pub(super) fn new(connPtr: usize) -> Self {
        Self {
            connPtr,
            updatedAt: Instant::now(),
            configOptions: None,
            currentModeId: None,
            modelNotice: None,
            commands: None,
            contextUsage: None,
            plan: None,
            title: None,
        }
    }

    pub(super) fn record(&mut self, kind: &str, update: &Map<String, Value>) {
        if kind == "model_auto_switched" {
            self.modelNotice = grok::modelNotice(update);
            return;
        }
        let Some(change) = Metadata::parse(kind, update) else {
            return;
        };
        match change {
            Metadata::Options(options) => {
                if !options.is_empty() {
                    if options.iter().any(isModeOption) {
                        self.currentModeId = None;
                    }
                    self.configOptions = Some(options);
                }
            }
            Metadata::Mode(id) => self.currentModeId = Some(id),
            Metadata::Commands(items) => self.commands = Some(items),
            Metadata::Usage(value) => self.contextUsage = Some(value),
            Metadata::Plan(items) => self.plan = Some(items),
            Metadata::Title(value) => self.title = Some(value),
        }
    }

    pub(super) fn apply(self, state: &mut SessionState) {
        if let Some(options) = self.configOptions
            && !options.is_empty()
        {
            let hasMode = options.iter().any(isModeOption);
            state.replaceConfigOptions(options);
            if hasMode {
                state.legacyModes = false;
            }
        }
        if let Some(modeId) = self.currentModeId
            && let Some(option) = state.configOptions.iter_mut().find(|o| isModeOption(o))
        {
            option.currentValue = modeId;
        }
        if let Some(notice) = self.modelNotice {
            placePart(&mut state.messages, AcpMessagePart::Notice(notice));
        }
        if let Some(commands) = self.commands {
            state.commands = commands;
        }
        if let Some(contextUsage) = self.contextUsage {
            state.contextUsage = Some(contextUsage);
        }
        if let Some(plan) = self.plan {
            state.plan = plan;
        }
        if state.title.is_empty()
            && let Some(title) = self.title
            && !title.is_empty()
        {
            state.title = title;
        }
    }
}

/// 开始与结束都清空上回合焦点。断连的后台状态单独通知，故允许省略。
pub(super) fn turnEvent(
    sessionId: String,
    running: bool,
    background: Option<bool>,
    usage: Option<AcpUsage>,
) -> AcpStreamEvent {
    AcpStreamEvent::SessionUpdated {
        sessionId,
        title: None,
        configOptions: None,
        commands: None,
        running: Some(running),
        usage,
        contextUsage: None,
        plan: None,
        focus: Some(String::new()),
        background,
        router: None,
        browserSessionId: None,
    }
}
