import UIKit
import UniformTypeIdentifiers

enum Life {
    static let cloudChanged = Notification.Name("lifeCloudChanged")

    @MainActor
    static func refreshAfterMerge() {
        guard !Native.clearingHistory, UIApplication.shared.applicationState == .active else { return }
        NotificationCenter.default.post(name: cloudChanged, object: nil)
        Task { await LifeSnapshot.refresh() }
    }

    static let kinds = [
        ("expense", "支出"), ("income", "收入"), ("transfer", "转账"), ("refund", "退款"), ("budget", "预算"),
        ("note", "备忘"), ("reminder", "提醒"), ("event", "日程"), ("later", "稍后处理"),
        ("subscription", "订阅"), ("deadline", "到期管理"), ("shopping", "购物清单"), ("parcel", "快递"),
        ("parking", "停车"), ("place", "地点收藏"), ("belonging", "物品"), ("voice", "语音"), ("scan", "扫描件")
    ]
    static let cycles = [("", "不重复"), ("daily", "每天"), ("weekly", "每周"), ("monthly", "每月"), ("yearly", "每年")]
    static let destinations = [("desktop", "打开电脑上的 Coda"), ("harness", "进入 Harness"), ("work", "进入 Work")]

    /// 页面按用途分组，不逐类陈列。
    static let memoKinds = ["note", "voice"]
    static let taskKinds = ["reminder", "event", "shopping", "parcel", "later", "deadline", "subscription"]
    static let placeKinds = ["parking", "place", "belonging"]
    static let billKinds = ["expense", "income", "transfer", "refund"]
    private static let symbols = [
        "expense": "creditcard", "income": "arrow.down.to.line", "transfer": "arrow.left.arrow.right", "refund": "arrow.uturn.backward",
        "budget": "chart.pie", "note": "note.text", "reminder": "bell", "event": "calendar", "later": "bookmark",
        "subscription": "arrow.triangle.2.circlepath", "deadline": "hourglass", "shopping": "cart", "parcel": "shippingbox",
        "parking": "parkingsign", "place": "mappin.and.ellipse", "belonging": "archivebox", "voice": "waveform", "scan": "doc.viewfinder"
    ]

    static func label(_ kind: String) -> String { kinds.first { $0.0 == kind }?.1 ?? kind }
    static func symbol(_ kind: String) -> String { symbols[kind] ?? "circle" }
    static func date(_ millis: Int) -> Date { Date(timeIntervalSince1970: Double(millis) / 1000) }
    static func millis(_ date: Date) -> Int { Int((date.timeIntervalSince1970 * 1000).rounded()) }
    /// 账本只记人民币，固定用中文区域的写法，避免在其他地区显示成「CN¥」。
    static func money(_ value: Int) -> String {
        (Decimal(value) / 100).formatted(.currency(code: "CNY").locale(Locale(identifier: "zh_CN")))
    }
    static func isBill(_ kind: String) -> Bool { billKinds.contains(kind) }
    static func day(_ date: Date) -> String {
        let calendar = Calendar.current
        if calendar.isDateInToday(date) { return "今天" }
        if calendar.isDateInTomorrow(date) { return "明天" }
        if calendar.isDateInYesterday(date) { return "昨天" }
        return calendar.isDate(date, equalTo: Date(), toGranularity: .year)
            ? date.formatted(.dateTime.month().day()) : date.formatted(.dateTime.year().month().day())
    }
    /// 有约定时间的记录写明日期和时刻。
    static func moment(_ millis: Int) -> String {
        let date = date(millis)
        return day(date) + " " + date.formatted(date: .omitted, time: .shortened)
    }
    /// 随手记下的内容当天只写时刻，之后只写日期。
    static func ago(_ millis: Int) -> String {
        let date = date(millis)
        return Calendar.current.isDateInToday(date) ? date.formatted(date: .omitted, time: .shortened) : day(date)
    }
    /// 宿主的正文上限是 64 KB，识别出的长文字按字符边界截断。
    static let textLimit = 65_000
    static func clip(_ text: String) -> String {
        guard text.utf8.count > textLimit else { return text }
        var size = 0
        return String(text.prefix { letter in
            size += String(letter).utf8.count
            return size <= textLimit
        })
    }
    static func attachment(_ id: String) async throws -> Data {
        let result = try await run(LifeCommand(action: "attachment", text: id))
        guard let data = result.file.flatMap({ Data(base64Encoded: $0) }) else { throw ServiceError("无法读取附件") }
        return data
    }
    static func run(_ command: LifeCommand) async throws -> LifeResult {
        try await API().typed(.life, body: command.fields())
    }
}

@MainActor
final class LifeWriter {
    private var saving = false
    private var previous: (body: Data, id: String)?

    static func encoded(_ value: some Encodable) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        return try encoder.encode(value)
    }

    func run(_ input: LifeCommand) async throws -> LifeResult {
        guard !saving else { throw ServiceError("正在保存") }
        saving = true
        defer { saving = false }
        var command = input
        let body = try Self.encoded(input)
        if previous?.body != body { previous = (body, input.requestId ?? UUID().uuidString) }
        command.requestId = previous?.id
        let result = try await Life.run(command)
        previous = nil
        return result
    }
}

/// 生活首页。备忘录、扫描和待办放在最前，记账单独成区，最近的记录列在最后。
final class LifePage: UIViewController {
    var startingAt: LifeDestination?
    var startingRecord: String?
    private let writer = LifeWriter()
    private var request: Task<Void, Never>?
    private var undoId: String?
    private var cloudShown: Bool?
    private var hasScans = false
    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let top = UIStackView()
    private let side = UIStackView()
    private let tiles = UIStackView()
    private let memo = LifeMemoCard()
    private let scan = LifeSmallCard("扫描文档", symbol: "doc.viewfinder")
    private let task = LifeSmallCard("待办", symbol: "checklist")
    private let shared = LifeSmallCard("待收纳", symbol: "tray.and.arrow.down")
    private let ledger = LifeLedgerCard()
    private let receipt = LifeTile("智能记账", symbol: "text.viewfinder")
    private let recentHead = UIStackView()
    private let recent = LifeGroup()
    private var share: NSLayoutConstraint?
    private lazy var more = UIBarButtonItem(image: icon("ellipsis"), menu: menu())
    private(set) lazy var scanner = ScanSource(front: { [weak self] in self?.front }, room: { ScanStudio.pageLimit }) { [weak self] in self?.openScan($0, skipped: $1) }
    /// 列表和阅读页都从首页取操作，弹窗须由当前可见的页面给出。
    var front: UIViewController { navigationController?.topViewController ?? self }

    init() {
        super.init(nibName: nil, bundle: nil)
        title = "生活"
        LifeThumbs.clear()
    }
    required init?(coder: NSCoder) { nil }
    deinit { request?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        navigationItem.largeTitleDisplayMode = .always
        more.accessibilityLabel = "更多"
        navigationItem.rightBarButtonItems = [more, buttonItem("magnifyingglass", "查找记录") { [weak self] in
            self?.go(LifeRecords(.all, searching: true, home: self))
        }]
        build()
        let refresh = UIRefreshControl()
        refresh.addAction(UIAction { [weak self] _ in self?.reload() }, for: .valueChanged)
        scroll.refreshControl = refresh
        for name in [UIApplication.didBecomeActiveNotification, ReceiptNotice.changed, Life.cloudChanged] {
            NotificationCenter.default.addObserver(self, selector: #selector(refreshInbox), name: name, object: nil)
        }
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (page: LifePage, _: UITraitCollection) in page.arrange() }
        arrange()
        reload()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        navigationController?.navigationBar.prefersLargeTitles = true
        navigationItem.largeSubtitle = Date().formatted(.dateTime.month().day().weekday(.wide))
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        checkCloud()
        if let action = startingAt {
            startingAt = nil
            open(action, id: startingRecord)
            startingRecord = nil
        }
    }

    // MARK: 布局

    private func build() {
        scroll.alwaysBounceVertical = true
        scroll.topEdgeEffect.style = .soft
        stack.axis = .vertical
        stack.spacing = 12
        for part in [scroll, stack] { part.translatesAutoresizingMaskIntoConstraints = false }
        view.addSubview(scroll)
        scroll.addSubview(stack)
        let width = stack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -32)
        // 高于文字的抗压缩优先级，长标题换行而不是撑宽页面。
        width.priority = .init(999)
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.topAnchor), scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 8),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -28),
            stack.centerXAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerXAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualToConstant: 700), width
        ])
        side.axis = .vertical
        side.distribution = .fillEqually
        for (group, parts) in [(side, [scan, task]), (top, [memo, side]), (tiles, [
            tile("记一笔", "square.and.pencil", primary: true) { [weak self] in self?.edit(nil) }, receipt,
            tile("钱包", "wallet.bifold") { [weak self] in self?.go(LifeWalletPage { [weak self] item in self?.edit(item) }) },
            tile("分类", "tag") { [weak self] in self?.go(LifeCategoryPage { [weak self] in self?.reload() }) }
        ])] as [(UIStackView, [UIView])] {
            group.spacing = 12
            parts.forEach(group.addArrangedSubview)
        }
        share = memo.widthAnchor.constraint(equalTo: side.widthAnchor, multiplier: 1.36)
        tiles.distribution = .fillEqually
        tiles.spacing = 10
        let options = UIButton(configuration: .plain())
        options.configuration?.image = icon("ellipsis")
        options.configuration?.baseForegroundColor = .secondaryLabel
        options.accessibilityLabel = "导入与导出"
        options.menu = UIMenu(children: [
            touchAction(title: "导入账单", image: icon("square.and.arrow.down")) { [weak self] _ in self?.pick(bills: true) },
            touchAction(title: "导出 CSV 账本", image: icon("square.and.arrow.up")) { [weak self] _ in self?.shareLifeExport("csv") },
            touchAction(title: "导出 Excel 账本", image: icon("square.and.arrow.up")) { [weak self] _ in self?.shareLifeExport("xlsx") }
        ])
        options.enableTouchMenu()
        let all = UIButton(configuration: .plain(), primaryAction: touchAction(title: "全部") { [weak self] _ in
            self?.go(LifeRecords(.all, home: self))
        })
        all.configuration?.baseForegroundColor = .secondaryLabel
        all.configuration?.contentInsets = .init(top: 8, leading: 8, bottom: 8, trailing: 4)
        fill(recentHead, "最近", all)
        let ledgerHead = UIStackView()
        fill(ledgerHead, "记账", options)
        for part in [top, shared, ledgerHead, ledger, tiles, recentHead, recent] { stack.addArrangedSubview(part) }
        for part in [shared, top, tiles] { stack.setCustomSpacing(18, after: part) }
        for head in [ledgerHead, recentHead] { stack.setCustomSpacing(4, after: head) }

        memo.tap { [weak self] in self?.capture() }
        memo.typing = { [weak self] in self?.capture(typing: true) }
        memo.openList = { [weak self] in self?.go(LifeRecords(.memo, home: self)) }
        scan.tap { [weak self] in self?.scanDocument() }
        // 还没有扫描件时，这一行用来从照片或文件导入，不必先拍一页。
        scan.openList = { [weak self] in
            guard let self else { return }
            if hasScans { go(LifeRecords(.scan, home: self)) } else { chooseScan() }
        }
        task.tap { [weak self] in self?.go(LifeRecords(.task, home: self)) }
        shared.tap { [weak self] in self?.openShared() }
        shared.isHidden = true
        ledger.tap { [weak self] in self?.go(LifeReportPage { [weak self] item in self?.edit(item) }) }
        receipt.tap { [weak self] in self?.go(ReceiptPage { [weak self] item in self?.edit(item) }) }
        recentHead.isHidden = true
        recent.isHidden = true
        recent.open = { [weak self] in self?.show($0) }
        recent.menu = { [weak self] in self?.actions($0) }
    }

    private func tile(_ name: String, _ symbol: String, primary: Bool = false, action: @escaping () -> Void) -> LifeTile {
        let tile = LifeTile(name, symbol: symbol, primary: primary)
        tile.tap(action)
        return tile
    }

    private func fill(_ head: UIStackView, _ name: String, _ action: UIView) {
        let title = lifeLabel(.title3, weight: .semibold)
        title.text = name
        title.accessibilityTraits = .header
        head.alignment = .center
        head.isLayoutMarginsRelativeArrangement = true
        head.directionalLayoutMargins = .init(top: 0, leading: 4, bottom: 0, trailing: 0)
        action.setContentHuggingPriority(.required, for: .horizontal)
        for part in [title, action] { head.addArrangedSubview(part) }
    }

    /// 特大字号下并排的卡片改为上下排列。
    private func arrange() {
        let large = traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        share?.isActive = !large
        top.axis = large ? .vertical : .horizontal
        tiles.axis = large ? .vertical : .horizontal
    }

    private func go(_ page: UIViewController) {
        page.navigationItem.largeTitleDisplayMode = .never
        push(page)
    }

    // MARK: 数据

    func reload() {
        guard isViewLoaded else { return }
        request?.cancel()
        request = Task { [weak self] in
            defer { self?.scroll.refreshControl?.endRefreshing() }
            do {
                let now = Life.millis(Date())
                @Sendable func count(_ kinds: [String], _ limit: Int = 1) async throws -> LifeResult {
                    try await Life.run(LifeCommand(action: "list", kind: kinds.joined(separator: ","), limit: limit))
                }
                async let memos = count(Life.memoKinds)
                async let scans = count(["scan"])
                async let bills = count(Life.billKinds)
                async let duties = count(Life.taskKinds, 200)
                async let records = count(Life.memoKinds + ["scan"] + Life.placeKinds, 5)
                async let summary = Life.run(LifeCommand(action: "report", limit: 1))
                async let upcoming = Life.run(LifeCommand(action: "alerts", start: now, end: now + 7 * 86_400_000, limit: 1))
                let (memo, scan, bill, latest, report, next, duty) = try await (memos, scans, bills, records, summary, upcoming, duties)
                try Task.checkCancellation()
                guard let self else { return }
                undoId = latest.undoId
                more.menu = menu()
                self.memo.show(memo.items.first, total: memo.total)
                hasScans = scan.total > 0
                self.scan.show(hasScans ? "\(scan.total) 份" : "照片或文件", listed: true)
                let open = duty.items.filter { $0.done != true }
                task.show((next.items.first ?? open.first).map { ($0.alert == nil ? Life.label($0.kind) : Life.moment($0.at)) + "\n" + $0.title }, count: open.count)
                receipt.show(badge: bill.pendingCount)
                if let report = report.report { ledger.show(report) }
                recent.show(latest.items)
                recent.isHidden = latest.items.isEmpty
                recentHead.isHidden = latest.items.isEmpty
                let waiting = (try? LifeQueue.pending()) ?? []
                shared.show("\(waiting.count) 个分享等待确认")
                shared.isHidden = waiting.isEmpty
            } catch { self?.showError(error, feedback: false) }
        }
    }

    @objc private func refreshInbox() {
        guard let navigationController, navigationController.viewIfLoaded?.window != nil else { return }
        refreshPages()
    }

    /// 记录变化后，导航栈里打开着的列表一起更新。
    func refreshPages() {
        reload()
        for page in navigationController?.viewControllers ?? [] {
            if let page = page as? LifeRecords { page.reload() }
            else if let page = page as? LifeReportPage { page.reload() }
            else if let page = page as? MemoReader { page.refresh() }
            else if let page = page as? ScanReader { page.refresh() }
            else if page is LifeWalletPage || page is ReceiptPage { (page as? ListPage)?.reload() }
        }
    }

    // MARK: 入口

    func open(_ target: LifeDestination, id: String? = nil) {
        if let id {
            // 从其他标签页直达某笔账时，关闭编辑器后仍要看到最新列表。
            reload()
            performTask { [weak self] in
                let result = try await Life.run(LifeCommand(action: "list", query: id))
                guard let item = result.items.first(where: { $0.id == id }) else { throw ServiceError("记录已移除") }
                self?.show(item)
            }
            return
        }
        switch target {
        case .overview: reload()
        case .capture: capture()
        case .note: capture(typing: true)
        case .expense: edit(nil)
        case .reminder: create("reminder")
        }
    }

    func capture(typing: Bool = false) {
        guard front.viewIfLoaded?.window != nil, front.presentedViewController == nil else { return }
        front.present(MemoIsland(typing: typing) { [weak self] command in
            guard let self else { throw CancellationError() }
            try await commit(command)
        }, animated: false)
    }

    func create(_ kind: String) {
        let at = Date().addingTimeInterval(["reminder", "event", "deadline"].contains(kind) ? 3600 : 0)
        edit(LifeEntry(kind: kind, title: "", at: Life.millis(at)))
    }

    /// 备忘和扫描件进阅读页，其他记录进编辑表单。
    func show(_ item: LifeEntry) {
        if Life.memoKinds.contains(item.kind) { go(MemoReader(item, home: self)) }
        else if item.kind == "scan", item.asset?.mime == "application/pdf" { go(ScanReader(item, home: self)) }
        else { edit(item) }
    }

    func edit(_ item: LifeEntry?) {
        var entry = item ?? LifeEntry(kind: "expense", title: "", at: Life.millis(Date()))
        if entry.direction == "in" { entry.direction = "income" }
        if entry.direction == "out" { entry.direction = "expense" }
        if entry.pending == true, entry.id != nil,
           entry.imageDigest != nil || entry.receiptPage != nil || entry.receiptIssue != nil {
            let page = ReceiptReview(entry, edit: { [weak self] draft in
                self?.presentEditor(draft)
            }, discard: { [weak self, entry] in
                guard let self else { throw CancellationError() }
                try await commit(LifeCommand(action: "delete", items: [entry]))
            })
            front.sheet(page)
            return
        }
        if entry.kind == "subscription" && entry.cycle == nil { entry.cycle = "monthly" }
        presentEditor(entry)
    }

    private func presentEditor(_ entry: LifeEntry) {
        let page = LifeEditor(entry, direct: true) { [weak self] command in
            guard let self else { throw CancellationError() }
            try await commit(command)
        }
        page.related = { [weak self] reference in
            guard let self else { return }
            go(LifeRecords(.related(reference), home: self))
        }
        front.sheet(page)
    }

    func commit(_ command: LifeCommand) async throws {
        let response = try await writer.run(command)
        refreshPages()
        LifeNotifications.refresh(request: response.items.contains { $0.alert != nil || $0.kind == "reminder" })
        // 从详情页删除后会立即返回，提示挂在导航容器上才留得住。
        guard let host = navigationController?.viewIfLoaded ?? viewIfLoaded else { return }
        if !response.conflicts.isEmpty {
            LifeToast.show("时间冲突：" + response.conflicts.joined(separator: "、"), in: host)
        } else if command.action == "delete", let id = response.undoId {
            LifeToast.show("已删除", in: host, action: ("撤销", { [weak self] in self?.apply(LifeCommand(action: "undo", text: id)) }))
        }
    }

    func apply(_ command: LifeCommand) {
        front.performTask { [weak self] in try await self?.commit(command) }
    }

    /// 列表里一条记录的快捷操作。
    func actions(_ item: LifeEntry) -> UIMenu {
        var rows: [UIMenuElement] = []
        if item.conflict != true, item.transferPeer == nil {
            let pinned = item.pinned == true
            rows.append(touchAction(title: pinned ? "取消置顶" : "置顶", image: icon(pinned ? "pin.slash" : "pin")) { [weak self] _ in
                var next = item
                next.pinned = !pinned
                self?.apply(LifeCommand(action: "save", items: [next]))
            })
        }
        rows.append(touchAction(title: "编辑信息", image: icon("slider.horizontal.3")) { [weak self] _ in self?.edit(item) })
        rows.append(touchAction(title: "删除", image: icon("trash"), attributes: .destructive) { [weak self] _ in self?.remove(item) })
        return UIMenu(children: rows)
    }

    func remove(_ item: LifeEntry, then done: (() -> Void)? = nil) {
        let page = front
        let message = Life.isBill(item.kind) ? "主钱包原账和子钱包中的引用会一起删除。" : nil
        page.confirm("删除「\(item.title.prefix(20))」？", message, button: "删除", destructive: true) { [weak self, weak page] in
            page?.performTask { [weak self] in
                try await self?.commit(LifeCommand(action: "delete", items: [item]))
                done?()
            }
        }
    }

    /// 完成或恢复一条待办。订阅会先确认记账。
    func complete(_ item: LifeEntry) {
        let command = LifeCommand(action: "complete", items: [item])
        guard item.kind == "subscription" else { apply(command); return }
        front.confirm("记录本期支出并推进到下次续费？", button: "记账") { [weak self] in self?.apply(command) }
    }

    // MARK: 菜单

    static let creatable = Life.taskKinds + Life.placeKinds

    private func menu() -> UIMenu {
        let kinds = Self.creatable.map { kind in
            touchAction(title: Life.label(kind), image: icon(Life.symbol(kind))) { [weak self] _ in self?.create(kind) }
        }
        var rows: [UIMenuElement] = []
        if let undoId {
            rows.append(touchAction(title: "撤销上次操作", image: icon("arrow.uturn.backward")) { [weak self] _ in
                self?.confirm("撤销最近一次更改？", "同批次记录、子钱包关联和对应的分类反馈将一起撤销。已开启生活同步的设备会收到记录变更。", button: "撤销") {
                    self?.apply(LifeCommand(action: "undo", text: undoId))
                }
            })
        }
        let cloud = touchAction(title: "iCloud 同步", image: icon("cloud")) { [weak self] _ in
            self?.go(LifeCloudPage { [weak self] in self?.reload() })
        }
        let direct = touchAction(title: "设备直连", image: icon("arrow.triangle.2.circlepath")) { [weak self] _ in self?.configureSync() }
        rows += [
            UIMenu(title: "新建", image: icon("plus"), children: kinds),
            touchAction(title: "收纳文件", image: icon("paperclip")) { [weak self] _ in self?.pick(bills: false) },
            UIMenu(title: "系统", options: .displayInline, children: [
                touchAction(title: "系统日历", image: icon("calendar")) { [weak self] _ in self?.go(SystemAgenda(events: true)) },
                touchAction(title: "系统提醒事项", image: icon("checklist")) { [weak self] _ in self?.go(SystemAgenda(events: false)) },
                touchAction(title: "导出日历", image: icon("square.and.arrow.up")) { [weak self] _ in self?.shareLifeExport("ics") }
            ]),
            UIMenu(title: "同步", options: .displayInline, children: cloudShown == true ? [cloud, direct] : [direct])
        ]
        return UIMenu(children: rows)
    }

    /// iCloud 只对宿主核对过的 Apple 设备开放。查不到状态时沿用上次结果，首次就失败则先显示，避免已开启的人找不到关闭入口。
    private func checkCloud() {
        Task { [weak self] in
            let result = try? await Life.run(LifeCommand(action: "cloudStatus"))
            guard let self else { return }
            var shown = cloudShown ?? true
            if let result { shown = result.cloudStatus.map { $0.icloudVisible || $0.settings.provider != "off" } ?? false }
            guard shown != cloudShown else { return }
            cloudShown = shown
            more.menu = menu()
        }
    }

    private func configureSync() {
        performTask { [weak self] in
            let result = try await Life.run(LifeCommand(action: "peers"))
            guard let peer = result.peers?.first else { throw ServiceError("请先绑定主工作机") }
            let action = peer.enabled ? "停止" : "开启"
            let message = peer.enabled ? "两端保留已有记录和原件。" : "主工作机也开启后，前台直连会双向交换全部生活记录和原件，包括换号前留在本机的内容。后续删除也会同步。直连与 iCloud 同步分别授权。"
            self?.confirm(action + "设备直连？", message, button: action) { [weak self] in
                self?.performTask { [weak self] in
                    guard let self else { return }
                    _ = try await writer.run(LifeCommand(action: "peers", peer: peer.id, enabled: !peer.enabled))
                    LifeToast.show("手机端已" + action + "设备直连", in: view)
                }
            }
        }
    }

    // MARK: 文件

    private func pick(bills: Bool) {
        let types = bills ? [UTType.commaSeparatedText, UTType(filenameExtension: "xlsx")].compactMap { $0 }
            : [.pdf, .jpeg, .png, .plainText, .wav, .mpeg4Audio]
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        picker.delegate = self
        present(picker, animated: true)
    }

    private func openShared() {
        let waiting = (try? LifeQueue.pending()) ?? []
        guard waiting.count != 1 else { openPending(waiting[0]); return }
        choose("待收纳", rows: waiting.enumerated().map { index, url in
            let date = try? url.resourceValues(forKeys: [.creationDateKey]).creationDate
            return Item("分享 \(index + 1)", date?.formatted() ?? "", symbol: "tray", id: url.lastPathComponent)
        }) { [weak self] ids in
            if let url = waiting.first(where: { $0.lastPathComponent == ids.first }) { self?.openPending(url) }
        }
    }
}

extension LifePage: UIDocumentPickerDelegate {
    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first else { return }
        performTask { [weak self] in
            let bill = ["csv", "xlsx"].contains(url.pathExtension.lowercased())
            let text = try await Task.detached {
                defer { try? FileManager.default.removeItem(at: url) }
                guard let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
                      size <= (bill ? 3 : 16) * 1024 * 1024 else { throw ServiceError("账单最多 3 MB，附件最多 16 MB") }
                return try Data(contentsOf: url).base64EncodedString()
            }.value
            if !bill {
                self?.review(LifeCommand(action: "suggest", upload: LifeUpload(name: url.lastPathComponent, content: text)))
                return
            }
            let result = try await Life.run(LifeCommand(format: url.pathExtension.lowercased(), action: "importPreview", text: text))
            self?.confirm("导入 \(result.total) 条账单？", "疑似重复 \(result.conflicts.count) 条", button: "全部导入") {
                self?.apply(LifeCommand(action: "save", items: result.items, origin: "import"))
            }
        }
    }
}

/// 首页的记录分组。点一行打开，长按弹出操作。
final class LifeGroup: UIView {
    private let stack = UIStackView()
    var open: ((LifeEntry) -> Void)?
    var menu: ((LifeEntry) -> UIMenu?)?

    init() {
        super.init(frame: .zero)
        backgroundColor = .secondarySystemGroupedBackground
        layer.cornerRadius = LifeCard.radius
        layer.cornerCurve = .continuous
        clipsToBounds = true
        stack.axis = .vertical
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor), stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 4), stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -4)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func show(_ entries: [LifeEntry]) {
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, entry) in entries.enumerated() {
            let row = LifeGroupRow(entry, separated: index > 0)
            row.addAction(touchAction(.selection) { [weak self] _ in self?.open?(entry) }, for: .touchUpInside)
            row.menu = { [weak self] in self?.menu?(entry) }
            stack.addArrangedSubview(row)
        }
    }
}

private final class LifeGroupRow: UIControl {
    var menu: (() -> UIMenu?)?

    init(_ entry: LifeEntry, separated: Bool) {
        super.init(frame: .zero)
        let row = LifeRow()
        row.show(entry)
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor), row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor), row.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        if separated {
            let line = UIView()
            line.backgroundColor = .separator
            line.translatesAutoresizingMaskIntoConstraints = false
            addSubview(line)
            NSLayoutConstraint.activate([
                line.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 62), line.trailingAnchor.constraint(equalTo: trailingAnchor),
                line.topAnchor.constraint(equalTo: topAnchor), line.heightAnchor.constraint(equalToConstant: 0.5)
            ])
        }
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = [Life.label(entry.kind), entry.title].joined(separator: "，")
        accessibilityValue = Life.ago(entry.at)
        isContextMenuInteractionEnabled = true
    }
    required init?(coder: NSCoder) { nil }

    override var isHighlighted: Bool { didSet { backgroundColor = isHighlighted ? .tertiarySystemFill : .clear } }

    override func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                         configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        menu?().map { menu in UIContextMenuConfiguration(actionProvider: { _ in menu }) }
    }
}

extension UIViewController {
    func shareLifeExport(_ format: String, anchor: UIBarButtonItem? = nil, returned: (() -> Void)? = nil) {
        performTask { [weak self] in
            var presented = false
            defer { if !presented { returned?() } }
            let result = try await Life.run(LifeCommand(format: format, action: "export"))
            guard let self, viewIfLoaded?.window != nil, let file = result.file,
                  let data = Data(base64Encoded: file) else { throw ServiceError("导出失败") }
            let folder = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            let url = folder.appendingPathComponent((format == "ics" ? "日历." : "账本.") + format)
            do { try data.write(to: url, options: [.atomic, .completeFileProtection]) }
            catch { try? FileManager.default.removeItem(at: folder); throw error }
            let share = UIActivityViewController(activityItems: [url], applicationActivities: nil)
            if let anchor { share.popoverPresentationController?.barButtonItem = anchor }
            else {
                share.popoverPresentationController?.sourceView = view
                share.popoverPresentationController?.sourceRect = CGRect(x: view.bounds.midX, y: view.bounds.midY, width: 1, height: 1)
            }
            share.completionWithItemsHandler = { _, _, _, _ in
                try? FileManager.default.removeItem(at: folder)
                Task { @MainActor in returned?() }
            }
            presented = true
            present(share, animated: true)
        }
    }
}
