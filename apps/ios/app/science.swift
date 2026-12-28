import UIKit
import PDFKit

final class SciencePage: ListPage {
    let api: API
    private var opening = false
    init(_ api: API) {
        self.api = api
        super.init("Science", empty: "请先在电脑上打开论文工程")
        source = { [weak self] in
            let projects = try await api.json(.scienceProjects).rows("items")
            return [Section("论文工程", projects.map { project in
                let summary = "\(project.number("literatureCount")) 篇文献 · \(project.number("knowledgeCount")) 张知识卡"
                return Item(project.text("title", project.text("name")), project.flag("missing") ? "目录已失效" : summary, symbol: "books.vertical") { [weak self] in
                    self?.open(project)
                }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func open(_ project: Record, force: Bool = false) {
        guard !opening, !project.flag("missing") else { return }
        opening = true
        performTask { [self] in
            defer { opening = false }
            let lease = try ProjectLease(api: api, directory: project.text("directory"))
            do { try await lease.claim(force: force) }
            catch let e as ServiceError where e.status == 409 && !force {
                confirm("接管论文工程？", "\(e.message)。另一端将失去编辑权。", button: "接管") { [weak self] in
                    self?.open(project, force: true)
                }
                return
            }
            _ = try await lease.api.json(.scienceProjectsOpen, ["directory": lease.directory])
            push(PaperProject(lease, title: project.text("title", project.text("name"))))
        }
    }
}

@MainActor
private final class ProjectLease {
    let api: API
    let directory: String
    private let input: Record
    private var heartbeat: Task<Void, Never>?
    private var held = false
    private var lastSuccess = ContinuousClock.now
    /// 单聊用的设备授权，和 Harness 接力是同一份批准；同一工程的各段讨论共用。
    private(set) var relay: HarnessRelay?
    var lost: ((Error) -> Void)?

    init(api: API, directory: String) throws {
        let id = UUID().uuidString.lowercased()
        self.api = try api.scoped(id)
        self.directory = directory
        self.input = try ClientLease(directory: directory, clientId: id).fields()
    }

    func claim(force: Bool) async throws {
        var body = input
        body["force"] = force
        _ = try await api.json(.workspacesLeaseClaim, body)
        held = true
        lastSuccess = .now
        heartbeat = Task { [weak self, api, input] in
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(30))
                    _ = try await api.json(.workspacesLeaseHeartbeat, input)
                    self?.lastSuccess = .now
                } catch is CancellationError { return }
                catch {
                    guard let self else { return }
                    if (error as? ServiceError)?.status == 409 || lastSuccess.duration(to: .now) >= .seconds(90) {
                        held = false
                        lost?(error)
                        return
                    }
                }
            }
        }
    }

    func require() throws {
        guard held, lastSuccess.duration(to: .now) < .seconds(90) else {
            throw ServiceError("工程占用已失效，请重新打开")
        }
    }

    /// 取得设备授权。电脑还没批准时给出校验码并每 3 秒问一次，校验码快过期就停下。
    func pair(waiting: (String) -> Void) async throws -> HarnessRelay {
        if let relay { return relay }
        let started = ContinuousClock.now
        while true {
            let result = try await RelayTicket.pair(api)
            if result.status == "ready", let ticket = result.ticket?.nilIfEmpty {
                let granted = HarnessRelay(api: api, ticket: ticket)
                relay = granted
                return granted
            }
            guard result.status == "pending", let code = result.code?.nilIfEmpty else { throw ServiceError("请重新申请可信设备授权") }
            guard started.duration(to: .now) < .seconds(175) else { throw ServiceError("校验码已过期，请重试") }
            waiting(code)
            try await Task.sleep(for: .seconds(3))
        }
    }

    /// 授权已失效：下次重新申请。
    func unpair() { relay = nil }

    deinit {
        heartbeat?.cancel()
        if held {
            Task { [api, input] in _ = try? await api.json(.workspacesLeaseRelease, input) }
        }
    }
}

private final class PaperProject: ListPage {
    let lease: ProjectLease
    var papers: [Record] = []
    var pinned: Set<String> = []
    var query: [String: String] { ["directory": lease.directory] }

    init(_ lease: ProjectLease, title: String) {
        self.lease = lease
        super.init(title)
        lease.lost = { [weak self] error in
            guard let self else { return }
            let nav = navigationController
            nav?.popToRootViewController(animated: true)
            nav?.topViewController?.showError(error, feedback: false)
        }
        source = { [weak self] in
            guard let self else { return [] }
            let tree = try await lease.api.json(.scienceWorkspaceTree, query: query)
            let sessions = try await lease.api.json(.scienceSessions, query: query).rows("items")
            papers = tree.rows("literature")
            let actions = [
                Item("新建问答", symbol: "bubble.left.and.text.bubble.right") { [weak self] in self?.create(round: false) },
                Item("发起圆桌", "2–4 个模型", symbol: "person.3") { [weak self] in self?.create(round: true) },
                Item("引用文献", "已选 \(pinned.count) 篇", symbol: "pin") { [weak self] in self?.references() }
            ]
            return [
                Section("讨论", actions),
                Section("历史讨论", sessions.filter { !$0.flag("archived") }.map { session in
                    Item(session.text("title", "讨论"), symbol: session.text("mode") == "roundtable" ? "person.3" : "bubble.left") { [weak self] in self?.showChat(session) }
                }),
                Section("文献", papers.map { paper in
                    let authors = (paper["authors"] as? [String] ?? []).joined(separator: "、")
                    return Item(paper.text("title"), authors, symbol: paper.flag("hasPdf") ? "doc.richtext" : "text.document") { [weak self] in self?.read(paper) }
                }),
                Section("知识卡", tree.rows("knowledge").map { card in
                    Item(card.text("title"), symbol: "rectangle.stack") { [weak self] in self?.knowledge(card) }
                })
            ]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func references() {
        guard !papers.isEmpty else { showError(ServiceError("此工程没有可引用的文献")); return }
        choose("引用文献", rows: papers.map { Item($0.text("title"), id: $0.text("slug")) },
               multiple: true, selected: Array(pinned)) { [weak self] values in
            self?.pinned = Set(values)
            self?.reload()
        }
    }

    private func create(round: Bool) {
        performTask { [self] in
            try lease.require()
            let session = try await lease.api.json(.scienceSessionsCreate, [
                "directory": lease.directory, "mode": round ? "roundtable" : "single"
            ])
            showChat(session)
            reload()
        }
    }

    private func showChat(_ session: Record) {
        let refs: [Record] = papers.filter { pinned.contains($0.text("slug")) }.map {
            ["kind": "paper", "id": $0.text("slug"), "slug": $0.text("slug"), "title": $0.text("title")]
        }
        let page = DiscussionPage(lease, session: session, refs: refs)
        page.changed = { [weak self] in self?.reload() }
        push(page)
    }

    private func read(_ paper: Record) {
        performTask { [self] in
            var input = query
            input["slug"] = paper.text("slug")
            let result = try await lease.api.json(.scienceLiteraturePaper, query: input)
            let page = TextPage(paper.text("title"), text: result.text("fulltext", paper.text("abstractText")))
            if result.flag("hasPdf") {
                page.navigationItem.rightBarButtonItem = buttonItem("doc.richtext", "阅读 PDF") { [weak page, api = lease.api, input] in
                    page?.performTask {
                        let bytes = try await api.data(.scienceLiteraturePdf, query: input)
                        guard let document = PDFDocument(data: bytes) else { throw ServiceError("无法读取 PDF 文件") }
                        let viewer = UIViewController()
                        viewer.title = paper.text("title")
                        let pdf = PDFView()
                        pdf.autoScales = true
                        pdf.document = document
                        viewer.view = pdf
                        page?.push(viewer)
                    }
                }
            }
            push(page)
        }
    }

    private func knowledge(_ card: Record) {
        performTask { [self] in
            var input = query
            input["path"] = card.text("path")
            let body = try await lease.api.json(.scienceKnowledgeRead, query: input)
            push(TextPage(card.text("title"), text: body.text("content")))
        }
    }
}

/// 圆桌直接调模型。单聊由电脑上的内核执行（externalKernelDesign §7），发起前这台设备要在电脑上批准过。
private final class DiscussionPage: ConversationPage {
    let lease: ProjectLease
    let session: Record
    var refs: [Record]
    var round: Bool { session.text("mode") == "roundtable" }
    var input: [String: String] { ["directory": lease.directory, "sessionId": session.text("sessionId")] }
    var seats: [Record] = []
    var moderator: Record = [:]
    var lastRound: Record = [:]
    var entry = ""
    var saving = ""
    var roundId = ""
    var changed: (() -> Void)?
    /// 单聊可选的内核、正在用的内核和它的模型与思考强度。
    private var kernels: KernelList?
    private var kernel: HarnessKernel?
    private var options: [AcpOption] = []
    /// 这段讨论上次用的内核。
    private var used: HarnessKernel?
    /// 内核已打开这段讨论，可以提问。
    private var ready = false
    private var loaded = false
    private var preparing: Task<Void, Never>?
    private weak var approval: UIAlertController?
    private let heading = HeadingButton(type: .system)
    override var allowAppend: Bool { round && !roundId.isEmpty }

    init(_ lease: ProjectLease, session: Record, refs: [Record]) {
        self.lease = lease
        self.session = session
        self.refs = refs
        super.init(lease.api)
        title = session.text("title", round ? "圆桌" : "问答")
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.rightBarButtonItem = buttonItem("square.and.arrow.down", "保存知识卡") { [weak self] in self?.saveCard() }
        if !refs.isEmpty { navigationItem.prompt = "已引用 \(refs.count) 篇文献" }
        if round {
            showModel("", title: "选择席位", symbol: "person.3.fill")
            _ = addTool("at", "追问席位") { [weak self] in TouchFeedback.play(.tap); self?.follow() }
        } else {
            prepareHeading(heading, in: self) { [weak self] in
                guard let self, canWrite, !busy, preparing == nil else { return [] }
                return try await modelActions()
            }
            heading.limit = headingLimit(in: self, icons: 1, handBack: false)
            refreshHeading()
        }
        canWrite = false
        performTask { [self] in
            try await loadHistory()
            loaded = true
            canWrite = true
            connect()
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if loaded, !ready, kernels == nil || kernel != nil { connect() }
    }

    /// 离开页面就不再等电脑批准或启动内核，回来时接着做。
    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        preparing?.cancel()
    }

    // MARK: 单聊的内核

    /// 内核、模型与强度的选择按工程记住，与同目录的 Harness 工程分开。
    private var memory: String { "science:" + lease.directory }

    /// 连接电脑、打开内核和改设置逐个进行：同时进行会在电脑上建出两个线程。
    private func prepare(_ note: String, _ work: @escaping @MainActor () async throws -> Void) {
        guard !round, preparing == nil else { return }
        setStatus(note, .running)
        preparing = Task { [weak self] in
            var failure: Error?
            do { try await work() } catch { failure = error }
            await self?.closeApproval()
            guard let self else { return }
            preparing = nil
            setStatus("")
            updateActions()
            if let failure { report(failure) }
        }
        updateActions()
    }

    /// 授权失效后回到未连接，下次发送或打开菜单时重新申请。
    private func report(_ error: Error) {
        if !round, (error as? ServiceError)?.status == 403 {
            lease.unpair()
            ready = false
        }
        showError(error)
    }

    private func connect() {
        prepare("正在连接电脑…") { [weak self] in try await self?.link() }
    }

    /// 核对电脑版本和设备授权，再按这段讨论用过的、手机上次选的、电脑默认的顺序选内核。
    private func link() async throws {
        let outdated = ServiceError("请更新电脑端 Coda，才能在手机上问答")
        do {
            let host: ClientCapabilities = try await api.typed(.clientCapabilities)
            guard (host.harnessRelay ?? 0) >= 3 else { throw outdated }
        } catch let error as ServiceError where error.status == 404 { throw outdated }
        let list = try await KernelList.load(try await pair(), forScience: true)
        kernels = list
        guard let next = list.pick([kernel, used, HarnessMemory.kernel(api, memory), list.science]) else {
            kernel = nil
            refreshHeading()
            if list.usable.isEmpty { throw ServiceError("电脑上还没有可用的内核，请在电脑的「设置 → 本机内核」安装并登录") }
            return
        }
        try await open(next)
    }

    private func pair() async throws -> HarnessRelay {
        let relay = try await lease.pair { [weak self] in self?.showCode($0) }
        await closeApproval()
        return relay
    }

    /// 校验码弹窗完全关掉才返回，后面的提示才弹得出来。
    private func closeApproval() async {
        guard let alert = approval, alert.presentingViewController != nil, !alert.isBeingDismissed else { return }
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in alert.dismiss(animated: true) { done.resume() } }
    }

    private func showCode(_ code: String) {
        setStatus("等待电脑批准 · \(code)", .asking)
        guard approval == nil, viewIfLoaded?.window != nil, presentedViewController == nil else { return }
        let alert = UIAlertController(title: "校验码  \(code)", message: "问答由电脑上的内核完成。请在电脑「设置 → 设备互联」核对并批准这台设备", preferredStyle: .alert)
        alert.addAction(dialogAction(title: "取消", style: .cancel) { [weak self] _ in self?.preparing?.cancel() })
        approval = alert
        present(alert, animated: true)
    }

    private func request(_ kernel: HarnessKernel, _ extra: Record = [:]) -> Record {
        var body: Record = input
        body["kernel"] = kernel.rawValue
        return body.merging(extra) { _, new in new }
    }

    /// 在内核里打开这段讨论。新线程套用上次选的模型与强度（换模型可能重置强度，所以按顺序来）。
    private func open(_ next: HarnessKernel) async throws {
        kernel = next
        options = []
        ready = false
        refreshHeading()
        let relay = try await pair()
        setStatus("正在启动 \(next.name)…", .running)
        var view = try await relay.signed(.scienceChatKernel, request(next))
        // 刚登录或模型桥还在连接时，模型目录晚一点才到。
        for _ in 0..<2 where Self.models(view).isEmpty {
            try await Task.sleep(for: .milliseconds(900))
            view = try await relay.signed(.scienceChatKernel, request(next))
        }
        guard !Self.models(view).isEmpty else { throw ServiceError("\(next.name) 没有可用的模型，请在电脑上登录或添加模型") }
        if view.flag("fresh") {
            let saved = HarnessMemory.choices(next, api, memory)
            for (key, pick) in [("model", \AcpOption.isModel), ("effort", \AcpOption.isEffort)] {
                guard let option = view.rows("options").map(AcpOption.init).first(where: { $0[keyPath: pick] }),
                      let value = saved[key], value != option.current,
                      option.choices.contains(where: { $0.value == value }) else { continue }
                view = try await relay.signed(.scienceChatOption, request(next, ["optionId": option.id, "value": value]))
            }
        }
        show(view)
    }

    private static func models(_ view: Record) -> [AcpOption.Choice] {
        view.rows("options").map(AcpOption.init).first(where: \.isModel)?.choices ?? []
    }

    private func show(_ view: Record) {
        options = view.rows("options").map(AcpOption.init)
        ready = true
        refreshHeading()
    }

    private func choose(_ item: HarnessKernel) {
        HarnessMemory.setKernel(item, api, memory)
        prepare("正在启动 \(item.name)…") { [weak self] in try await self?.open(item) }
    }

    private func configure(_ id: String, _ value: String) {
        guard let kernel, ready, !busy else { return }
        prepare("正在切换…") { [weak self] in
            guard let self else { return }
            show(try await pair().signed(.scienceChatOption, request(kernel, ["optionId": id, "value": value])))
            var saved: [String: String] = [:]
            for option in options {
                if option.isModel { saved["model"] = option.current }
                if option.isEffort { saved["effort"] = option.current }
            }
            HarnessMemory.save(saved, kernel, api, memory)
        }
    }

    private func refreshHeading() {
        guard !round, isViewLoaded else { return }
        let model = options.first(where: \.isModel), effort = options.first(where: \.isEffort)
        let name = kernel?.name ?? "选择内核"
        applyHeading(heading, title: title ?? "问答",
                     subtitle: [name, model?.currentName ?? "", effort?.currentName ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
        showModel(AcpOption.modelId(model?.current ?? ""), title: model?.currentName.nilIfEmpty ?? name, symbol: model == nil ? "cpu" : nil)
    }

    /// 模型按钮与标题菜单共用：内核、思考强度和模型。每次打开都重新取内核状态。
    private func kernelActions() async throws -> [UIMenuElement] {
        guard let relay = lease.relay else {
            return [touchAction(title: "连接电脑", image: icon("desktopcomputer")) { [weak self] _ in self?.connect() }]
        }
        let list = try await KernelList.load(relay, forScience: true)
        kernels = list
        let rows = HarnessKernel.science.map { item in
            let problem = list.problem(item)
            let action = touchAction(.selection, title: item.name, image: fittedImage(UIImage(named: item.logoName), 18),
                                     attributes: problem == nil ? [] : .disabled, state: item == kernel ? .on : .off) { [weak self] _ in
                guard let self, item != kernel || !ready else { return }
                choose(item)
            }
            action.subtitle = problem == .signedOut ? "请在电脑上登录" : problem?.rawValue
            return action
        }
        guard kernel != nil else { return [UIMenu(title: "选择内核", options: .displayInline, children: rows)] }
        let pick: (String, String) -> Void = { [weak self] id, value in self?.configure(id, value) }
        var menu: [UIMenuElement] = [UIMenu(title: "内核", subtitle: kernel?.name, image: icon("cpu"), options: .singleSelection, children: rows)]
        if let effort = options.first(where: \.isEffort) {
            menu.append(UIMenu(title: effort.name.nilIfEmpty ?? "思考强度", subtitle: effort.currentName.nilIfEmpty, image: icon("brain"),
                               options: .singleSelection, children: effort.menu(choose: pick)))
        }
        var result: [UIMenuElement] = [UIMenu(options: .displayInline, children: menu)]
        if let model = options.first(where: \.isModel) {
            result.append(UIMenu(options: .displayInline, children: model.menu(icons: true, choose: pick)))
        }
        return result
    }

    override func updateActions() {
        super.updateActions()
        // 写好的内容留在输入框，等内核就绪再发。
        guard preparing != nil else { return }
        modelButton.isEnabled = false
        send.isEnabled = false
    }

    private func loadHistory() async throws {
        let data = try await api.json(.scienceSessionsHistory, query: input)
        used = HarnessKernel(rawValue: data.text("kernel"))
        var view: [Line] = []
        for message in data.rows("messages") {
            let previous = message.object("roundtable")
            if !previous.isEmpty {
                lastRound = previous
                roundId = previous.text("roundId")
                let participants = previous.rows("seats")
                var summary: [String] = []
                for seat in participants {
                    let text = seat.text("content", seat.text("error"))
                    view.append(Line(text, name: seat.text("roleName"), note: seat.text("modelLabel", ModelCatalog.display(seat.text("modelId")))))
                    if !seat.text("reviewContent").isEmpty { view.append(Line(seat.text("reviewContent"), name: "交叉评议")) }
                    if !text.isEmpty { summary.append(seat.text("roleName") + "\n" + text) }
                }
                let conclusion = previous.object("moderator").text("content")
                if !conclusion.isEmpty { view.append(Line(conclusion, name: "综合结论")) }
                for follow in previous.rows("followUps") {
                    view.append(Line(follow.text("prompt"), role: "user"))
                    view.append(Line(follow.text("content", follow.text("error")), name: follow.text("targetSeatName")))
                }
                entry = message.text("entryId", previous.text("entryId", message.text("id")))
                saving = conclusion.nilIfEmpty ?? summary.joined(separator: "\n\n")
            } else {
                view += Line.history([message])
                if message.text("role") == "assistant", !message.flag("cancelled"), message.text("error").isEmpty {
                    entry = message.text("entryId", message.text("id"))
                    saving = message.text("content")
                }
            }
        }
        lines = view
        render(true)
    }

    override func modelActions() async throws -> [UIMenuElement] {
        guard round else { return try await kernelActions() }
        catalog = try await api.models()
        guard catalog.count >= 2 else { throw ServiceError("圆桌至少需要两个模型") }
        let choices = ModelCatalog.groups(catalog.map(ModelEntry.init)).map { group in
            (title: group.title, rows: group.entries.map { Item($0.label, ModelCatalog.hint($0, in: group.entries) ?? "", id: $0.id) })
        }
        let selected = seats.compactMap { ModelCatalog.resolve($0.text("modelId"), in: catalog)?.modelId }
        return ModelMenu.multiple(choices, selected: selected, title: "选择 2–4 个席位 · 首个兼任综合") { [weak self] ids in
            guard let self, canWrite, !busy else { return }
            guard (2...4).contains(ids.count) else { showError(ServiceError("请选 2–4 个模型")); return }
            let roles = ["方法论", "反方审阅", "实证分析", "跨学科视角"]
            do {
                seats = try ids.enumerated().map { index, id in
                    try ScienceSeat(seatId: "seat\(index + 1)", roleName: roles[index], modelId: id).fields()
                }
            } catch { showError(error); return }
            moderator = ["modelId": ids[0]]
            showModel("", title: "\(ids.count) 个席位", symbol: "person.3.fill")
        }
    }

    override func submit() {
        let text = field.text.trimmed
        guard !text.isEmpty else { return }
        if busy && round { steer(text, target: nil); return }
        if round, seats.isEmpty { pickModel(); return }
        if !round, !ready || lease.relay == nil {
            // 有几个内核可用又没选过：由用户点选；其余情况重新连接。
            if lease.relay != nil, kernels?.usable.isEmpty == false, kernel == nil { pickModel() } else { connect() }
            return
        }
        var body: Record = input
        body["prompt"] = text
        body["pinnedRefs"] = refs
        if round {
            body["seats"] = seats
            body["moderator"] = moderator
            confirm("开始圆桌？", "\(seats.count) 个模型将多轮发言，会多次调用模型。", button: "开始") { [weak self] in
                self?.roundId = ""
                self?.run(.scienceRoundtableStart, body)
            }
        } else {
            body["kernel"] = kernel?.rawValue
            run(.scienceChatStream, body)
        }
    }

    private func run(_ op: Endpoint, _ body: Record) {
        guard !busy else { return }
        do { try lease.require() } catch { showError(error); return }
        TouchFeedback.play(.press)
        busy = true
        setStatus("正在讨论…")
        field.text = ""
        textViewDidChange(field)
        let shown = lines.count
        lines.append(Line(body.text("prompt"), role: "user"))
        render(true)
        let turn = UUID().uuidString
        let relay = round ? nil : lease.relay
        liveTask = Task { [weak self, api] in
            var done = false
            var reached = false
            // 单聊的提问有没有留下记录，由电脑在结束时说明；内核没收下的不留。
            var saved: Bool?
            defer { self?.busy = false; self?.setStatus("") }
            do {
                let receive: (Record) throws -> Void = { [weak self] e in
                    guard let self else { throw CancellationError() }
                    reached = true
                    let type = e.text("type")
                    switch type {
                    case "approval":
                        let approval = e.object("approval")
                        var q = approval.object("request")
                        q["callId"] = approval.text("toolCallId")
                        lines.append(.prompt(q))
                        render()
                    case "tool":
                        // 工具已经结束，没答的授权卡不用再等。
                        let tool = e.object("tool")
                        if !["running", "awaitingApproval"].contains(tool.text("status")) {
                            increment(["type": "questionSettled", "callId": tool.text("id")])
                        }
                        increment(e)
                    case "roundStarted": roundId = e.text("roundId"); updateActions()
                    case "stageChanged": setStatus(["blind":"独立发言", "review":"交叉评议", "revise":"修订", "synthesis":"综合结论"][e.text("stage")] ?? "正在讨论…")
                    case "seatText", "moderatorText", "followUpText":
                        let seat = e.text("seatId")
                        let key = turn + seat + type + e.text("stage") + String(e.number("iteration"))
                        if !lines.contains(where: { $0.id == key }) {
                            let name = seats.first { $0.text("seatId") == seat }?.text("roleName") ?? (type == "moderatorText" ? "综合结论" : "追问")
                            lines.append(Line("", name: name, id: key))
                        }
                        var delta = e
                        delta["type"] = "text"
                        delta["blockId"] = key
                        increment(delta)
                    case "done":
                        done = true
                        saved = e["saved"] as? Bool
                    case "error":
                        saved = e["saved"] as? Bool
                        throw ServiceError(e.text("message", "讨论失败"))
                    default: increment(e)
                    }
                }
                if let relay { try await relay.signedStream(op, body, event: receive) }
                else { try await api.stream(op, body, event: receive) }
                guard done else { throw ServiceError("连接中断，可在历史讨论中查看") }
                if saved == false { self?.putBack(body.text("prompt")) }
                try await self?.loadHistory()
                self?.changed?()
            } catch is CancellationError {
            } catch {
                guard let self else { return }
                report(error)
                if done { return }
                let prompt = body.text("prompt")
                guard relay != nil else {
                    if field.text.isEmpty { putBack(prompt) }
                    return
                }
                if saved == true { try? await loadHistory(); return }
                // 中途断开时不知道有没有记下，电脑也可能还在继续：已经收到的内容先留着。
                guard saved == false || !reached else { return }
                lines = Array(lines.prefix(shown))
                render(true)
                putBack(prompt)
            }
        }
    }

    // 没发出去的提问放回输入框，排在期间新写的内容前面。
    private func putBack(_ text: String) {
        field.text = [text, field.text ?? ""].filter { !$0.trimmed.isEmpty }.joined(separator: "\n\n")
        textViewDidChange(field)
    }

    override func stopTurn() {
        performTask { [self] in
            _ = try await api.json(round ? .scienceRoundtableStop : .scienceChatStop, input)
        }
    }

    override func answer(_ question: Record, _ answer: Record) async throws {
        try lease.require()
        var body: Record = input
        body["toolCallId"] = question.text("callId")
        if answer.flag("cancelled") { body["skipped"] = true }
        else { body.merge(answer) { _, new in new } }
        _ = try await pair().signed(.scienceChatAnswer, body)
    }

    private func follow() {
        let candidates = busy ? seats : lastRound.rows("seats")
        guard !roundId.isEmpty, !candidates.isEmpty, !field.text.trimmed.isEmpty else {
            showError(ServiceError("请先输入问题")); return
        }
        choose("选择席位", rows: candidates.map { Item($0.text("roleName"), id: $0.text("seatId")) }) { [weak self] ids in
            guard let self, let target = candidates.first(where: { $0.text("seatId") == ids.first }) else { return }
            if busy { steer(field.text.trimmed, target: target); return }
            var body: Record = input
            body["roundId"] = roundId
            body["targetSeatId"] = target["seatId"]
            body["targetSeatName"] = target["roleName"]
            body["prompt"] = field.text.trimmed
            body["pinnedRefs"] = refs
            run(.scienceRoundtableFollowUp, body)
        }
    }

    private func steer(_ text: String, target: Record?) {
        performTask { [self] in
            try lease.require()
            var body: Record = input
            body["roundId"] = roundId
            body["content"] = text
            body["targetSeatId"] = target?["seatId"]
            body["targetSeatName"] = target?["roleName"]
            let reply = try await api.json(.scienceRoundtableSteer, body)
            guard reply.flag("accepted") else { throw ServiceError("本轮结束后才能追问") }
            TouchFeedback.play(.press, from: self)
            if field.text.trimmed == text { field.text = ""; textViewDidChange(field) }
            lines.append(Line(text, role: "user"))
            render(true)
        }
    }

    private func saveCard() {
        guard !entry.isEmpty, !saving.isEmpty, !busy else { showError(ServiceError("请先完成讨论")); return }
        ask("保存知识卡", value: session.text("title"), button: "保存") { [weak self] title in
            guard let self else { return }
            performTask { [self] in
                try self.lease.require()
                var payload: Record = self.input
                payload["entryId"] = self.entry
                payload["title"] = title
                payload["content"] = self.saving
                payload["paperSlugs"] = self.refs.map { $0.text("slug") }
                if self.round { payload["seats"] = self.lastRound.rows("seats").map { $0.filter { ["seatId", "roleName", "modelId", "thinkingLevel"].contains($0.key) } } }
                _ = try await self.api.json(.scienceKnowledgeSaveCard, payload)
                TouchFeedback.play(.success, from: self)
                self.setStatus("已存入知识卡")
                self.changed?()
            }
        }
    }
}
