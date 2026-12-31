import UIKit

/// 本机内核会话的操作、目标、计划与任务，`dsh` 和 Codex 用同一套。能做什么由电脑随会话给出的 `actions` 决定。
/// 自己敲命令、装插件、改信任、登录服务、放行被拦下的操作、回退与永久删除只在电脑上做：列表里带着这些按钮也不显示。
@MainActor
final class KernelDesk {
    fileprivate struct Choice {
        let title: String
        let symbol: String
        var danger = false
        let run: () -> Void
    }

    static let planOption = "collaborationMode"
    private static let known: Set<String> = ["review", "compact", "plan", "goal", "setGoal", "changeGoal", "clearGoal",
                                             "turns", "branch", "jobs", "jobOutput", "stopJob"]
    private static let goalNames = ["active": "进行中", "paused": "已暂停", "blocked": "受阻", "complete": "已完成",
                                    "usageLimited": "达到用量上限", "budgetLimited": "达到目标预算"]

    let control: SessionControl
    let kernel: HarnessKernel
    private weak var page: ConversationPage?
    private var actions: Set<String> = []
    /// 旧版电脑不说明支持什么，只有 Codex 的几样操作，走旧动作。
    private var legacy = true
    private var goal: Record = [:]
    private var planning = false
    private(set) var tasks: [Record] = []
    /// 回合进行中也能直接发消息，不必排队。
    private(set) var steering = false
    private(set) var fork = true
    /// 任务变化后通知打开着的任务页。
    fileprivate var refreshed: (() -> Void)?
    /// 打开分出的新会话。
    var open: ((String) -> Void)?
    var rename: (() -> Void)?

    init(_ control: SessionControl, _ kernel: HarnessKernel, page: ConversationPage) {
        self.control = control
        self.kernel = kernel
        self.page = page
    }

    func can(_ action: String) -> Bool { actions.contains(action) }

    /// 收下会话的最新状态；返回真表示可用的操作变了，命令候选要重取。
    func update(_ view: Record) -> Bool {
        let given = view["actions"] as? [String]
        let next = given.map { Set($0) }
            ?? (kernel == .codex ? ["review", "compact", "goal", "setGoal", "changeGoal", "clearGoal", "rename"] : [])
        let plan = view.rows("configOptions").contains { $0.text("id") == Self.planOption && $0.text("currentValue") == "plan" }
        let canFork = view["fork"] as? Bool ?? true
        let changed = next != actions || plan != planning || steering != view.flag("steering") || fork != canFork
        fork = canFork
        legacy = given == nil
        actions = next
        planning = plan
        steering = view.flag("steering")
        // 旧版电脑的目标只在问过之后才知道。
        if !legacy { goal = view.object("goal") }
        let rows = view.rows("tasks")
        if !(rows as NSArray).isEqual(to: tasks) {
            tasks = rows
            refreshed?()
        }
        return changed
    }

    // MARK: 执行与结果

    /// 只是看一眼的列表与输出，不必从电脑手里接过控制。
    private static let glances: Set<String> = ["goal", "turns", "jobs", "jobOutput"]

    /// 主人的操作需要控制权，与发消息相同。
    @discardableResult
    func send(_ body: Record) async throws -> Record {
        if !legacy, Self.glances.contains(body.text("action")) { return try await control.relay.call(control.scope, .kernel, body) }
        return try await control.send(legacy ? .codex : .kernel, body)
    }

    /// 执行一项操作并显示结果。审查、压缩这类会开一轮的，进度随会话显示。`then` 在留在原页面时调用，用来刷新列表。
    func run(_ body: Record, from source: UIViewController? = nil, then: (() -> Void)? = nil) {
        guard let host = source ?? page else { return }
        host.performTask { [weak self, weak host] in
            guard let self else { return }
            let reply = try await send(body)
            if reply.text("sessionId").isEmpty { then?() }
            guard let host, host.viewIfLoaded?.window != nil else { return }
            show(reply, of: body, from: host)
        }
    }

    private func show(_ reply: Record, of body: Record, from host: UIViewController) {
        let action = body.text("action")
        if let id = reply.text("sessionId").nilIfEmpty {
            if host === page { open?(id) } else { host.dismiss(animated: true) { [weak self] in self?.open?(id) } }
        } else if let output = reply["output"] as? String {
            show(TextPage("输出", text: output.nilIfEmpty ?? "没有输出", code: true), from: host)
        } else if action == "goal" || (legacy && action.lowercased().contains("goal")) {
            goal = reply.object("goal")
            if goal.isEmpty, action != "goal" { tell("目标已清除", from: host) } else { showGoal(from: host) }
        } else if let note = reply.text("note").nilIfEmpty {
            tell(note, from: host)
        } else { TouchFeedback.play(.success, from: host) }
    }

    private func tell(_ text: String, from host: UIViewController) {
        let alert = UIAlertController(title: text, message: nil, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "好", style: .cancel))
        host.present(alert, animated: true)
    }

    /// 从对话页打开的盖在上面，对话继续更新；已经在弹出的页面里就往里走一层。
    private func show(_ next: UIViewController, from host: UIViewController) {
        if host === page { host.sheet(next) } else { host.push(next) }
    }

    fileprivate func offer(_ title: String, _ message: String, _ choices: [Choice], cancel: String = "取消", from host: UIViewController) {
        let alert = UIAlertController(title: title, message: message.nilIfEmpty, preferredStyle: .alert)
        for choice in choices {
            alert.addAction(dialogAction(title: choice.title, style: choice.danger ? .destructive : .default) { _ in choice.run() })
        }
        alert.addAction(dialogAction(title: cancel, style: .cancel))
        host.present(alert, animated: true)
    }

    private func menu(_ choices: [Choice]) -> [UIMenuElement] {
        choices.map { choice in
            touchAction(choice.danger ? .stop : .tap, title: choice.title, image: icon(choice.symbol),
                        attributes: choice.danger ? .destructive : []) { _ in choice.run() }
        }
    }

    // MARK: 「⋯」与 `/` 候选

    /// 「⋯」里的内核操作。审查和压缩自己开一轮，回合进行中不列。
    func menu(busy: Bool) -> [UIMenuElement] {
        var items: [UIMenuElement] = []
        if can("review"), !busy { items.append(UIMenu(title: "代码审查", image: icon("checklist"), children: menu(reviews))) }
        if can("compact"), !busy {
            items.append(touchAction(title: "压缩上下文", image: icon("arrow.down.right.and.arrow.up.left")) { [weak self] _ in
                self?.run(["action": "compact"])
            })
        }
        if can("setGoal") {
            let action = touchAction(title: "会话目标", image: icon("target")) { [weak self] _ in self?.openGoal() }
            action.subtitle = legacy ? nil : Self.goalNames[goal.text("status")]
            items.append(action)
        }
        if can("jobs") || !tasks.isEmpty {
            items.append(touchAction(title: "子代理与后台任务", image: icon("person.2")) { [weak self] _ in self?.openTasks() })
        }
        return items
    }

    /// 打 `/` 时列在前面的操作，选中即执行。
    func commands() -> [HarnessInput.Command] {
        var items: [HarnessInput.Command] = []
        func add(_ name: String, _ detail: String, _ run: @escaping (KernelDesk) -> Void) {
            items.append(.init(insert: "/" + name, title: "/" + name, detail: detail) { [weak self] in
                if let self { run(self) }
            })
        }
        if can("compact") { add("compact", "压缩上下文") { $0.begin { $0.run(["action": "compact"]) } } }
        if can("review") {
            add("review", "代码审查") { desk in
                desk.begin { desk in if let page = desk.page { desk.offer("代码审查", "", desk.reviews, from: page) } }
            }
        }
        if can("plan") {
            let on = planning
            add("plan", on ? "退出计划模式" : "先出计划，同意后再动手") { $0.begin { $0.run(["action": "plan", "active": !on]) } }
        }
        if can("setGoal") { add("goal", "会话目标") { $0.openGoal() } }
        if can("jobs") { add("jobs", "子代理与后台任务") { $0.openTasks() } }
        if can("turns"), can("branch") { add("fork", "从某一轮分出新对话") { $0.openTurns() } }
        if can("rename") { add("rename", "重命名") { $0.rename?() } }
        return items
    }

    /// 要等这一轮结束才能做的操作。
    private func begin(_ work: (KernelDesk) -> Void) {
        guard page?.busy == true else { work(self); return }
        page?.showError(ServiceError("请等这一轮结束"))
    }

    private var reviews: [Choice] {
        func start(_ target: Record) { run(["action": "review", "target": target]) }
        func ask(_ title: String, _ hint: String, _ target: @escaping (String) -> Record) {
            page?.ask(title, placeholder: hint, button: "开始审查") { start(target($0)) }
        }
        return [
            Choice(title: "未提交的变更", symbol: "pencil.and.list.clipboard") { start(["type": "uncommittedChanges"]) },
            Choice(title: "与分支对比…", symbol: "arrow.triangle.branch") { ask("与分支对比", "分支名，如 main") { ["type": "baseBranch", "branch": $0] } },
            Choice(title: "指定提交…", symbol: "number") { ask("审查提交", "提交 SHA") { ["type": "commit", "sha": $0] } },
            Choice(title: "自定义说明…", symbol: "text.bubble") { ask("自定义审查", "审查要求") { ["type": "custom", "instructions": $0] } }
        ]
    }

    /// 选一轮分出新对话。
    func openTurns() {
        page?.sheet(KernelListPage("从某一轮分叉", desk: self, body: ["action": "turns"], empty: "还没有完成的回合"), medium: true)
    }

    fileprivate func allows(_ body: Record) -> Bool {
        let action = body.text("action")
        return Self.known.contains(action) && can(action)
    }

    // MARK: 会话目标

    private static func compact(_ value: Int) -> String { value.formatted(.number.notation(.compactName)) }

    /// `dsh` 按轮数、Codex 按 Token 计，有上限时一起写。
    private var progress: String {
        let rounds = goal.number("rounds"), limit = goal.number("maxRounds")
        if limit > 0 { return "\(rounds)/\(limit) 轮" }
        if rounds > 0 { return "第 \(rounds) 轮" }
        let used = goal.number("tokensUsed"), budget = goal.number("tokenBudget")
        if budget > 0 { return "\(Self.compact(used))/\(Self.compact(budget)) Token" }
        return used > 0 ? Self.compact(used) + " Token" : ""
    }

    private func openGoal() {
        guard let page else { return }
        if legacy { run(["action": "goal"]) } else { showGoal(from: page) }
    }

    private func goalChoices(from host: UIViewController) -> [Choice] {
        let status = goal.text("status")
        var items: [Choice] = []
        func change(_ title: String, _ symbol: String, _ next: String) {
            items.append(Choice(title: title, symbol: symbol) { [weak self, weak host] in
                self?.run(["action": "changeGoal", "status": next], from: host)
            })
        }
        if can("changeGoal"), status == "active" { change("暂停", "pause", "paused") }
        if can("changeGoal"), !["active", "complete"].contains(status) { change("继续", "play", "active") }
        if can("setGoal") {
            items.append(Choice(title: status == "complete" ? "设定新目标…" : "修改…", symbol: "pencil") { [weak self, weak host] in
                if let self, let host { editGoal(from: host) }
            })
        }
        // `dsh` 的目标由内核自己判断完成。
        if can("changeGoal"), kernel == .codex, status != "complete" { change("标为完成", "checkmark", "complete") }
        if can("clearGoal") {
            items.append(Choice(title: "清除目标", symbol: "xmark", danger: true) { [weak self, weak host] in
                self?.run(["action": "clearGoal"], from: host)
            })
        }
        return items
    }

    private func showGoal(from host: UIViewController) {
        guard !goal.isEmpty else { editGoal(from: host); return }
        let seconds = goal.number("timeUsedSeconds")
        let state = [Self.goalNames[goal.text("status")] ?? "", progress, seconds > 0 ? "用时 " + Self.span(seconds) : ""]
        let text = [goal.text("objective"), state.filter { !$0.isEmpty }.joined(separator: " · "), goal.text("reason")]
        offer("会话目标", text.filter { !$0.isEmpty }.joined(separator: "\n\n"), goalChoices(from: host), cancel: "好", from: host)
    }

    private func editGoal(from host: UIViewController) {
        let fresh = goal.isEmpty || goal.text("status") == "complete"
        let limit = goal.number(kernel == .codex ? "tokenBudget" : "maxRounds")
        let alert = UIAlertController(title: fresh ? "设定目标" : "修改目标", message: nil, preferredStyle: .alert)
        alert.addTextField { [goal] field in
            field.text = fresh ? "" : goal.text("objective")
            field.placeholder = "要做到什么"
        }
        if !legacy {
            alert.addTextField { [kernel] field in
                field.text = fresh || limit == 0 ? "" : String(limit)
                field.placeholder = kernel == .codex ? "最多用多少 Token（可不填）" : "最多跑几轮（可不填）"
                field.keyboardType = .numberPad
            }
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: fresh ? "开始" : "保存", style: .default) { [weak self, weak alert, weak host] _ in
            guard let self, let fields = alert?.textFields, let objective = fields.first?.text?.trimmed.nilIfEmpty else { return }
            var body: Record = ["action": "setGoal", "objective": objective]
            if fields.count > 1, let budget = fields[1].text.flatMap({ Int($0.trimmed) }) { body["budget"] = budget }
            run(body, from: host)
        })
        host.present(alert, animated: true)
    }

    // MARK: 计划

    /// 等主人决定的计划。`dsh` 停下来等答复；Codex 交出计划就结束这一轮，之后仍在计划模式。返回决定卡和它前面的行数。
    func planCard(_ lines: [Line], _ questions: [Record]) -> (card: Line, at: Int)? {
        let title = "计划写好了"
        var card: Record = ["plan": true, "title": title, "question": title]
        if let ask = questions.first(where: { !$0.text("planId").isEmpty }) {
            // 子代理的计划不在这个对话里，不能认到别的计划后面。
            let own = ask.text("agent").isEmpty
            let found = lines.lastIndex { $0.plan == ask.text("planId") } ?? (own ? lines.lastIndex { $0.plan != nil } : nil)
            card["agent"] = ask["agent"]
            card["requestId"] = ask["requestId"]
            card["callId"] = ask["requestId"]
            if found == nil { card["question"] = ask.text("message", title) }
            return (.prompt(card), (found ?? lines.count - 1) + 1)
        }
        guard planning, page?.busy == false, let last = lines.lastIndex(where: { $0.role != "notice" }), lines[last].plan != nil else { return nil }
        card["callId"] = "plan:" + lines[last].id
        return (.prompt(card), last + 1)
    }

    /// Codex 没有「同意」这个动作：换回默认模式再说一句，和电脑上相同。
    func decide(_ card: Record, approve: Bool, feedback: String) async throws {
        if let id = card.text("requestId").nilIfEmpty {
            var content: Record = ["decision": approve ? "approve" : "revise"]
            content["feedback"] = feedback.nilIfEmpty
            try await control.send(.elicit, ["requestId": id, "action": "accept", "content": content])
            return
        }
        guard approve else {
            try await control.send(.prompt, ["text": feedback.nilIfEmpty ?? "继续完善这份计划。"])
            return
        }
        try await control.send(.config, ["configId": Self.planOption, "value": "default"])
        do { try await control.send(.prompt, ["text": "按计划执行。"]) } catch {
            // 没发出去就回到计划模式，卡片还在，可以再点。
            _ = try? await control.send(.config, ["configId": Self.planOption, "value": "plan"])
            throw error
        }
    }

    // MARK: 子代理与后台任务

    fileprivate static func live(_ task: Record) -> Bool { ["running", "waiting"].contains(task.text("status")) }
    fileprivate static func isAgent(_ task: Record) -> Bool { task.text("kind") == "agent" }

    fileprivate static func name(_ task: Record) -> String {
        task.text("title", task.text("name", isAgent(task) ? "子代理" : "后台任务"))
    }

    fileprivate static func symbol(_ task: Record) -> String {
        switch task.text("status") {
        case "waiting": "exclamationmark.bubble"
        case "failed": "exclamationmark.triangle"
        case "completed": "checkmark.circle"
        case "stopped": "stop.circle"
        default: isAgent(task) ? "person.2" : "terminal"
        }
    }

    fileprivate static func note(_ task: Record) -> String {
        let state = ["waiting": "等你处理", "completed": "已完成", "failed": "失败", "stopped": "已停止"][task.text("status")] ?? ""
        let doing = live(task) ? task.text("activity") : isAgent(task) || task.text("status") == "failed" ? task.text("result") : ""
        let head = doing.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
        let line = String((live(task) ? head : MessageMarkdown.preview(head)).prefix(120))
        let steps = task.number("toolUses")
        let start = task.number("startedAt"), end = task.number("endedAt")
        let seconds = start == 0 ? 0 : ((end > 0 ? end : Int(Date().timeIntervalSince1970 * 1000)) - start) / 1000
        return [state, line, steps > 0 ? "\(steps) 步" : "", seconds > 0 ? span(seconds) : ""].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private static func span(_ seconds: Int) -> String {
        if seconds < 60 { return "\(seconds) 秒" }
        return seconds < 3600 ? "\(seconds / 60) 分钟" : "\(seconds / 3600) 小时 \(seconds / 60 % 60) 分钟"
    }

    /// `sure`：从菜单里点停止要再确认一次；选项弹窗本身就是确认。
    fileprivate func choices(_ task: Record, sure: Bool, from host: UIViewController) -> [Choice] {
        let id = task.text("id"), name = Self.name(task)
        var items: [Choice] = []
        func add(_ title: String, _ symbol: String, danger: Bool = false, _ run: @escaping (KernelDesk, UIViewController) -> Void) {
            items.append(Choice(title: title, symbol: symbol, danger: danger) { [weak self, weak host] in
                if let self, let host { run(self, host) }
            })
        }
        if Self.isAgent(task) {
            if can("agentMessages") { add("查看过程", "text.bubble") { $0.openAgent(task, from: $1) } }
            if let result = task.text("result").nilIfEmpty, !Self.live(task) {
                add("查看结果", "doc.text") { $0.show(TextPage(name, text: result), from: $1) }
            }
        } else if can("jobOutput") || !task.text("toolCallId").isEmpty {
            add("查看输出", "terminal") { $0.openOutput(task, from: $1) }
        }
        if Self.live(task), can("stopJob") {
            add("停止", "stop.circle", danger: true) { desk, host in
                let stop = { desk.run(["action": "stopJob", "id": id], from: host) }
                if sure { host.confirm("停止「\(name)」？", button: "停止", destructive: true, action: stop) } else { stop() }
            }
        }
        return items
    }

    private func openAgent(_ task: Record, from host: UIViewController) {
        let id = task.text("id")
        show(SubagentPage(control.relay, control.scope, agent: id, title: Self.name(task), avatar: kernel.logoName) { [weak self] in
            self?.tasks.contains { $0.text("id") == id && Self.live($0) } == true
        }, from: host)
    }

    /// `dsh` 由内核给出全部输出；Codex 的后台命令输出就在启动它的那一步里。
    private func openOutput(_ task: Record, from host: UIViewController) {
        let read: () async throws -> String = { [weak self] in
            guard let self else { return "" }
            if can("jobOutput") { return try await send(["action": "jobOutput", "id": task.text("id")]).text("output") }
            return try await control.relay.call(control.scope, .detail, ["id": task.text("toolCallId")]).text("result")
        }
        host.performTask { [weak self, weak host] in
            let text = try await read()
            guard let self, let host, host.viewIfLoaded?.window != nil else { return }
            show(OutputPage(Self.name(task), text: text, read: read), from: host)
        }
    }

    private func openTasks() {
        guard let page else { return }
        // 会话里没带任务时问内核要：重新打开的会话可能还有没登记的后台命令。
        if tasks.isEmpty {
            page.sheet(KernelListPage("子代理与后台任务", desk: self, body: ["action": "jobs"], empty: "没有子代理或后台任务"), medium: true)
        } else { page.sheet(TasksPage(self), medium: true) }
    }

    /// 追加后没送到的话，长按提示放回输入框再发。
    func unsentActions(_ line: Line) -> [UIMenuElement] {
        guard let id = line.calls.first?.text("id"), line.notice == "warning", id.hasPrefix("unsent-"), page?.canWrite == true else { return [] }
        return [touchAction(title: "放回输入框", image: icon("arrow.uturn.backward")) { [weak self] _ in
            self?.page?.performTask { [weak self] in
                guard let self, let text = try await control.relay.call(control.scope, .detail, ["id": id]).text("result").nilIfEmpty,
                      let page else { return }
                // 电脑只给到两万字，更长的中间会被省略，不能当原文再发。
                guard text.count <= 20_000 else { throw ServiceError("内容太长，请在电脑上重新发送") }
                page.field.text = [page.field.text ?? "", text].filter { !$0.isEmpty }.joined(separator: "\n")
                page.textViewDidChange(page.field)
                page.field.becomeFirstResponder()
            }
        }]
    }

    /// 消息里启动子代理的那一步，长按可以看它的过程。
    func agentActions(_ line: Line) -> [UIMenuElement] {
        guard can("agentMessages") else { return [] }
        return (line.steps.isEmpty ? [line] : line.steps).flatMap(\.calls).compactMap { call in
            let id = call.text("id")
            guard !id.isEmpty, let task = tasks.first(where: { Self.isAgent($0) && $0.text("toolCallId") == id }) else { return nil }
            return touchAction(title: "查看「\(Self.name(task))」", image: icon("person.2")) { [weak self] _ in
                if let self, let page { openAgent(task, from: page) }
            }
        }
    }

    // MARK: 输入框上方

    func dock() -> [HarnessInput.DockRow] { [planRow(), goalRow(), taskRow()].compactMap { $0 } }

    /// 计划模式开着时一直看得到，点开可以退出。
    private func planRow() -> HarnessInput.DockRow? {
        guard planning, can("plan") else { return nil }
        return .init(symbol: "list.bullet.clipboard", title: "计划模式 · 先出计划，同意后再动手", menu: [
            touchAction(title: "退出计划模式", image: icon("xmark")) { [weak self] _ in
                self?.begin { $0.run(["action": "plan", "active": false]) }
            }
        ])
    }

    private func goalRow() -> HarnessInput.DockRow? {
        let status = goal.text("status")
        guard let page, !legacy, !goal.isEmpty, status != "complete" else { return nil }
        let head = "目标" + (status == "active" ? progress.nilIfEmpty.map { " " + $0 } ?? "" : Self.goalNames[status] ?? "")
        let whole = UIAction(title: goal.text("objective"), subtitle: goal.text("reason", progress).nilIfEmpty, attributes: .disabled) { _ in }
        return .init(symbol: status == "active" ? "target" : "pause.circle", title: head + " · " + goal.text("objective"),
                     menu: [whole] + menu(goalChoices(from: page)))
    }

    private func taskRow() -> HarnessInput.DockRow? {
        let open = tasks.filter(Self.live)
        guard let page, !open.isEmpty else { return nil }
        let agents = open.filter(Self.isAgent).count, jobs = open.count - agents
        var parts: [String] = []
        if agents > 0 { parts.append("子代理 \(agents)") }
        if jobs > 0 { parts.append("后台任务 \(jobs)") }
        if open.count == 1 { parts.append(open[0].text("activity", Self.name(open[0]))) }
        var items: [UIMenuElement] = open.map { task in
            let title = Self.name(task), note = Self.note(task).nilIfEmpty, image = icon(Self.symbol(task))
            let steps = menu(choices(task, sure: true, from: page))
            return steps.isEmpty ? UIAction(title: title, subtitle: note, image: image, attributes: .disabled) { _ in }
                : UIMenu(title: title, subtitle: note, image: image, children: steps)
        }
        items.append(UIMenu(options: .displayInline, children: [
            touchAction(title: "全部", image: icon("list.bullet")) { [weak self] _ in self?.openTasks() }
        ]))
        let waiting = open.contains { $0.text("status") == "waiting" }
        return .init(symbol: waiting ? "exclamationmark.bubble" : agents > 0 ? "person.2" : "terminal",
                     title: parts.joined(separator: " · "), menu: items)
    }

    // MARK: 授权与提问卡

    /// 授权卡的文字：标题说要做什么，正文依次是核对提醒、理由和对象。工具与参数的内部名称不显示，完整参数另开一页看。
    static func permission(_ request: Record, in directory: String) -> Record {
        let args = request.object("args"), name = request.text("toolName")
        var key = "", subject = ""
        // 各内核的参数写法不同。
        for field in ["command", "CommandLine", "cmd", "script", "path", "Path", "file_path", "filePath", "AbsolutePath", "TargetFile",
                      "DirectoryPath", "url", "Url", "host", "grantRoot"] {
            let text = args.text(field, (args[field] as? [String])?.joined(separator: " ") ?? "")
            if !text.isEmpty { key = field; subject = text; break }
        }
        var title = request.text("title")
        // `dsh` 的标题是完整路径，参数里可能是相对路径。
        let bare = !subject.isEmpty && (title == subject || title.hasSuffix("/" + subject) || title.hasSuffix("\\" + subject))
        if title.isEmpty || bare || title == name {
            title = ["execute": "运行命令", "edit": "修改文件", "read": "读取文件", "delete": "删除文件", "move": "移动文件",
                     "fetch": "访问网络", "search": "搜索"][request.text("kind")] ?? (name.isEmpty ? "需要授权" : toolTitle(["name": name]))
        }
        var card = request
        card["callId"] = request["requestId"]
        card["permission"] = true
        card["title"] = title
        let warning = request.flag("tainted") ? "这个会话读过远端内容，请核对后再允许。" : ""
        // 在会话目录里运行不必写，换了目录才写明。
        let place = args.text("cwd", args.text("Cwd")), moved = !place.isEmpty && place != directory
        // 卡片上没写全的参数，另开一页看。认不出对象时把开头写在卡上，不能只剩一句理由。
        var facts = ""
        if args.contains(where: { ![key, "cwd", "Cwd"].contains($0.key) }),
           let data = try? JSONSerialization.data(withJSONObject: args, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) {
            let whole = String(decoding: data, as: UTF8.self)
            card["whole"] = whole
            if key.isEmpty { facts = whole.count > 600 ? whole.prefix(600) + "…" : whole }
        }
        let lines = [warning, request.text("reason"), title.contains(subject) ? "" : subject, facts, moved ? "运行目录：" + place : ""]
            .filter { !$0.isEmpty }
        card["question"] = lines.isEmpty ? title : lines.joined(separator: "\n\n")
        return card
    }

    /// 提问卡直接写出问题，不写「有几个问题」。
    static func question(_ request: Record) -> Record {
        var card = request
        card["callId"] = request["requestId"]
        let titles = ElicitField.parse(request.object("schema")).map(\.title)
        if !titles.isEmpty { card["question"] = titles.prefix(3).joined(separator: "\n") + (titles.count > 3 ? "\n共 \(titles.count) 个问题" : "") }
        return card
    }
}

/// 内核给出的一览：行、角标、按钮与确认都照电脑给的显示，手机不能做的按钮不出现。
private final class KernelListPage: ListPage {
    private let desk: KernelDesk
    private let body: Record
    private var rows: [Record] = []
    private var cursor = ""
    private var loading = false

    init(_ title: String, desk: KernelDesk, body: Record, empty: String) {
        self.desk = desk
        self.body = body
        super.init(title, empty: empty)
        source = { [weak self] in
            let reply = try await desk.send(body)
            guard let self else { return [] }
            rows = reply.rows("items")
            cursor = reply.text("nextCursor")
            return build()
        }
    }
    required init?(coder: NSCoder) { nil }

    private func build() -> [Section] {
        var items = rows.enumerated().map { index, row in
            Item(row.text("name"), Self.note(row), id: row.text("id", String(index)), action: buttons(row).isEmpty ? nil : { [weak self] in self?.pick(row) })
        }
        if !cursor.isEmpty {
            items.append(Item("加载更多", symbol: "arrow.down.circle", id: "more", accessory: UITableViewCell.AccessoryType.none) { [weak self] in self?.more() })
        }
        return [Section("", items)]
    }

    private static func note(_ row: Record) -> String {
        let time = row.number("at")
        let when = time == 0 ? "" : RelativeDateTimeFormatter().localizedString(for: Date(timeIntervalSince1970: Double(time) / 1000), relativeTo: Date())
        return [row.text("badge"), row.text("detail"), when].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func buttons(_ row: Record) -> [Record] { row.rows("buttons").filter { desk.allows($0.object("action")) } }

    private func more() {
        guard !loading else { return }
        loading = true
        performTask { [weak self] in
            guard let self else { return }
            defer { loading = false }
            let reply = try await desk.send(body.merging(["cursor": cursor]) { _, new in new })
            rows += reply.rows("items")
            cursor = reply.text("nextCursor")
            sections = build()
        }
    }

    private func pick(_ row: Record) {
        desk.offer(row.text("name"), Self.note(row), buttons(row).map { button in
            KernelDesk.Choice(title: button.text("label"), symbol: "", danger: button.flag("danger")) { [weak self] in self?.press(button) }
        }, from: self)
    }

    private func press(_ button: Record) {
        let danger = button.flag("danger"), label = button.text("label")
        let run = { [weak self] in
            guard let self else { return }
            desk.run(button.object("action"), from: self) { [weak self] in self?.reload() }
        }
        guard let warning = button.text("confirm").nilIfEmpty else { run(); return }
        confirm(label + "？", warning, button: label, destructive: danger, action: run)
    }

    /// 角标按电脑给的语气上色。
    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        guard rows.indices.contains(indexPath.row), let badge = rows[indexPath.row].text("badge").nilIfEmpty,
              var config = cell.contentConfiguration as? UIListContentConfiguration,
              let text = config.secondaryText, text.hasPrefix(badge) else { return cell }
        let tone = rows[indexPath.row].text("tone")
        let colored = NSMutableAttributedString(string: text, attributes: [
            .font: config.secondaryTextProperties.font, .foregroundColor: UIColor.secondaryLabel
        ])
        let color: UIColor = tone == "danger" ? .systemRed : tone == "active" ? .onBrandContainer : .secondaryLabel
        colored.addAttribute(.foregroundColor, value: color, range: NSRange(location: 0, length: (badge as NSString).length))
        config.secondaryAttributedText = colored
        cell.contentConfiguration = config
        return cell
    }
}

/// 子代理与后台任务，随电脑推来的变化更新。只是看不会接管会话。
private final class TasksPage: ListPage {
    private let desk: KernelDesk

    init(_ desk: KernelDesk) {
        self.desk = desk
        super.init("子代理与后台任务")
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        desk.refreshed = { [weak self] in self?.build() }
        build()
    }

    private func build() {
        func item(_ task: Record) -> Item {
            Item(KernelDesk.name(task), KernelDesk.note(task), symbol: KernelDesk.symbol(task), id: task.text("id")) { [weak self] in self?.pick(task) }
        }
        let open = desk.tasks.filter(KernelDesk.live), ended = desk.tasks.filter { !KernelDesk.live($0) }
        sections = [Section("进行中", open.map(item)), Section("已结束", ended.reversed().map(item))].filter { !$0.items.isEmpty }
    }

    private func pick(_ task: Record) {
        let choices = desk.choices(task, sure: false, from: self)
        guard let first = choices.first else { return }
        if choices.count == 1, !first.danger { first.run() }
        else { desk.offer(KernelDesk.name(task), KernelDesk.note(task), choices, from: self) }
    }
}

/// 后台任务的输出，打开时停在末尾。
private final class OutputPage: TextPage {
    private let read: () async throws -> String
    private var shown = false

    init(_ title: String, text: String, read: @escaping () async throws -> String) {
        self.read = read
        super.init(title, text: Self.filled(text), code: true)
        navigationItem.rightBarButtonItem = buttonItem("arrow.clockwise", "刷新") { [weak self] in self?.refresh() }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if !shown { shown = true; toEnd() }
    }

    private static func filled(_ text: String) -> String { text.isEmpty ? "还没有输出" : text }

    private func refresh() {
        performTask { [weak self] in
            guard let self else { return }
            editor.text = Self.filled(try await read())
            toEnd()
        }
    }

    private func toEnd() {
        let length = (editor.text as NSString).length
        if length > 0 { editor.scrollRangeToVisible(NSRange(location: length - 1, length: 1)) }
    }
}
