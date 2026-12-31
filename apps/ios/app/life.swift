import UIKit
import UniformTypeIdentifiers

enum Life {
    static let cloudChanged = Notification.Name("lifeCloudChanged")

    @MainActor
    static func refreshAfterMerge() {
        guard !Native.clearingHistory, UIApplication.shared.applicationState == .active else { return }
        NotificationCenter.default.post(name: cloudChanged, object: nil)
        LifeNotifications.refresh()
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
    /// 没有「完成」一说的分类，完成标记用来表示归档。
    static let archiveKinds = memoKinds + ["scan"] + placeKinds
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
    /// 还没归档的备忘和扫描件。只剩归档的时，入口直接打开归档的那些。
    private var memoCount = 0
    private var scanCount = 0
    private var hasScans = false
    private var hasRecords = false
    private var list: UICollectionView!
    private var source: UICollectionViewDiffableDataSource<Int, String>!
    private var recents: [LifeEntry] = []
    private static let cards = "cards"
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
        list.refreshControl = refresh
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
        stack.axis = .vertical
        stack.spacing = 12
        list = UICollectionView(frame: view.bounds, collectionViewLayout: layout())
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.backgroundColor = .clear
        list.alwaysBounceVertical = true
        list.topEdgeEffect.style = .soft
        list.delegate = self
        view.addSubview(list)
        connect()
        side.axis = .vertical
        side.distribution = .fillEqually
        for (group, parts) in [(side, [scan, task]), (top, [memo, side]), (tiles, [
            receipt,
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
        for part in [top, shared, ledgerHead, ledger, tiles, recentHead] { stack.addArrangedSubview(part) }
        for part in [shared, top, tiles] { stack.setCustomSpacing(18, after: part) }
        stack.setCustomSpacing(4, after: ledgerHead)

        memo.tap { [weak self] in self?.capture() }
        memo.typing = { [weak self] in self?.capture(typing: true) }
        memo.openList = { [weak self] in
            guard let self else { return }
            go(LifeRecords(.memo, archived: memoCount == 0, home: self))
        }
        scan.tap { [weak self] in self?.scanDocument() }
        // 还没有扫描件时，这一行用来从照片或文件导入，不必先拍一页。
        scan.openList = { [weak self] in
            guard let self else { return }
            if hasScans { go(LifeRecords(.scan, archived: scanCount == 0, home: self)) } else { chooseScan() }
        }
        task.tap { [weak self] in self?.go(LifeRecords(.task, home: self)) }
        shared.tap { [weak self] in self?.openShared() }
        shared.isHidden = true
        ledger.write = { [weak self] in self?.edit(nil) }
        ledger.speak = { [weak self] in self?.edit(nil, speaking: true) }
        ledger.tap { [weak self] in self?.go(LifeReportPage { [weak self] item in self?.edit(item) }) }
        receipt.tap { [weak self] in self?.go(ReceiptPage { [weak self] item in self?.edit(item) }) }
        recentHead.isHidden = true
    }

    /// 上面一格放所有卡片，下面是最近的记录。整页由同一个列表滚动，增删和移动才有连续的动画。
    private func layout() -> UICollectionViewLayout {
        UICollectionViewCompositionalLayout { [weak self] index, environment in
            let room = environment.container.effectiveContentSize.width, side = max(16, (room - 700) / 2)
            guard index == 1 else {
                // 卡片区给出量好的高度。用估算值时，下面的行移动会从错开一截的位置起步。
                let fit = self?.stack.systemLayoutSizeFitting(CGSize(width: room - side * 2, height: 0), withHorizontalFittingPriority: .required,
                                                             verticalFittingPriority: .fittingSizeLevel).height ?? 560
                let size = NSCollectionLayoutSize(widthDimension: .fractionalWidth(1), heightDimension: .absolute(max(1, ceil(fit))))
                let section = NSCollectionLayoutSection(group: .vertical(layoutSize: size, subitems: [NSCollectionLayoutItem(layoutSize: size)]))
                section.contentInsets = .init(top: 8, leading: side, bottom: 0, trailing: side)
                return section
            }
            var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
            config.backgroundColor = .clear
            config.trailingSwipeActionsConfigurationProvider = { [weak self] path in
                guard let self, let item = record(path), let id = item.id else { return nil }
                return swipe(item) { [weak self] _ in
                    self?.recents.removeAll { $0.id == id }
                    self?.display()
                }
            }
            let section = NSCollectionLayoutSection.list(using: config, layoutEnvironment: environment)
            section.contentInsets = .init(top: 4, leading: side, bottom: 28, trailing: side)
            return section
        }
    }

    private func connect() {
        let cards = UICollectionView.CellRegistration<UICollectionViewCell, String> { [weak self] cell, _, _ in
            guard let stack = self?.stack, stack.superview !== cell.contentView else { return }
            stack.translatesAutoresizingMaskIntoConstraints = false
            cell.contentView.addSubview(stack)
            NSLayoutConstraint.activate([
                stack.leadingAnchor.constraint(equalTo: cell.contentView.leadingAnchor), stack.trailingAnchor.constraint(equalTo: cell.contentView.trailingAnchor),
                stack.topAnchor.constraint(equalTo: cell.contentView.topAnchor), stack.bottomAnchor.constraint(equalTo: cell.contentView.bottomAnchor)
            ])
        }
        let row = UICollectionView.CellRegistration<LifeRowCell, String> { [weak self] cell, _, id in
            if let item = self?.recents.first(where: { $0.id == id }) { cell.show(item) }
        }
        source = UICollectionViewDiffableDataSource(collectionView: list) { view, path, id in
            path.section == 0 ? view.dequeueConfiguredReusableCell(using: cards, for: path, item: id)
                : view.dequeueConfiguredReusableCell(using: row, for: path, item: id)
        }
        display()
    }

    private func record(_ path: IndexPath) -> LifeEntry? {
        guard path.section == 1, let id = source.itemIdentifier(for: path) else { return nil }
        return recents.first { $0.id == id }
    }

    private func display() {
        var snapshot = NSDiffableDataSourceSnapshot<Int, String>()
        snapshot.appendSections([0, 1])
        snapshot.appendItems([Self.cards], toSection: 0)
        snapshot.appendItems(recents.compactMap(\.id), toSection: 1)
        let visible = viewIfLoaded?.window != nil && source.snapshot().numberOfItems > 0
        source.apply(snapshot, animatingDifferences: visible && !UIAccessibility.isReduceMotionEnabled)
        // 内容就地更新。和移动放在同一次里，系统会当成删掉再插入，途中留下空白。
        // 没改过的行也要重写，过了零点「22:15」应变成「昨天」。
        for path in list.indexPathsForVisibleItems {
            if let item = record(path) { (list.cellForItem(at: path) as? LifeRowCell)?.show(item) }
        }
    }

    /// 卡片里的文字或显隐变了，重新量一次高度。
    private func measure() {
        // 全部归档后仍要能从「全部」找到。
        recentHead.isHidden = !hasRecords
        list.collectionViewLayout.invalidateLayout()
        list.layoutIfNeeded()
    }

    private func tile(_ name: String, _ symbol: String, action: @escaping () -> Void) -> LifeTile {
        let tile = LifeTile(name, symbol: symbol)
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
        list.collectionViewLayout.invalidateLayout()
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
            defer { self?.list.refreshControl?.endRefreshing() }
            do {
                let now = Life.millis(Date())
                @Sendable func count(_ kinds: [String], _ limit: Int = 1, done: Bool? = nil) async throws -> LifeResult {
                    try await Life.run(LifeCommand(action: "list", kind: kinds.joined(separator: ","), limit: limit, done: done))
                }
                async let memos = count(Life.memoKinds, done: false)
                async let scans = count(["scan"], done: false)
                async let bills = count(Life.billKinds)
                async let duties = count(Life.taskKinds, 200, done: false)
                async let records = count(Life.archiveKinds, 8, done: false)
                async let oldMemos = count(Life.memoKinds, done: true)
                async let oldScans = count(["scan"], done: true)
                async let all = count(Life.archiveKinds)
                async let summary = Life.run(LifeCommand(action: "report", limit: 1))
                async let upcoming = Life.run(LifeCommand(action: "alerts", start: now, end: now + 7 * 86_400_000, limit: 1))
                let (memo, scan, bill, latest, report, next, duty) = try await (memos, scans, bills, records, summary, upcoming, duties)
                let (filedMemos, filedScans, every) = try await (oldMemos.total, oldScans.total, all.total)
                try Task.checkCancellation()
                guard let self else { return }
                undoId = latest.undoId
                more.menu = menu()
                self.memo.show(memo.items.first, total: memo.total, archived: filedMemos > 0)
                (memoCount, scanCount) = (memo.total, scan.total)
                hasScans = scan.total + filedScans > 0
                hasRecords = every > 0
                self.scan.show(scan.total > 0 ? "\(scan.total) 份" : hasScans ? "已归档" : "照片或文件", listed: true)
                task.show((next.items.first ?? duty.items.first).map { ($0.alert == nil ? Life.label($0.kind) : Life.moment($0.at)) + "\n" + $0.title }, count: duty.total)
                receipt.show(badge: bill.pendingCount)
                if let report = report.report { ledger.show(report) }
                let waiting = (try? LifeQueue.pending()) ?? []
                shared.show("\(waiting.count) 个分享等待确认")
                shared.isHidden = waiting.isEmpty
                recents = latest.items
                measure()
                display()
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

    /// speaking 只用于新记一笔，打开后直接开始听。
    func edit(_ item: LifeEntry?, speaking: Bool = false) {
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
        presentEditor(entry, speaking: speaking)
    }

    private func presentEditor(_ entry: LifeEntry, speaking: Bool = false) {
        let page = LifeEditor(entry, direct: true, speaking: speaking) { [weak self] command in
            guard let self else { throw CancellationError() }
            try await commit(command)
        }
        page.related = { [weak self] reference in
            guard let self else { return }
            go(LifeRecords(.related(reference), home: self))
        }
        front.sheet(page)
    }

    /// notice 是完成后的短提示，附带撤销。
    func commit(_ command: LifeCommand, notice: String? = nil) async throws {
        let response = try await writer.run(command)
        refreshPages()
        LifeNotifications.refresh(request: response.items.contains { $0.alert != nil || $0.kind == "reminder" })
        // 从详情页删除后会立即返回，提示挂在导航容器上才留得住。
        guard let host = navigationController?.viewIfLoaded ?? viewIfLoaded else { return }
        if !response.conflicts.isEmpty {
            LifeToast.show("时间冲突：" + response.conflicts.joined(separator: "、"), in: host)
        } else if let notice = notice ?? (command.action == "delete" ? "已删除" : nil), let id = response.undoId {
            LifeToast.show(notice, in: host, action: ("撤销", { [weak self] in self?.apply(LifeCommand(action: "undo", text: id)) }))
        }
    }

    func apply(_ command: LifeCommand, notice: String? = nil) {
        front.performTask { [weak self] in
            do { try await self?.commit(command, notice: notice) } catch {
                // 列表可能已经先把这一行收起来了，没做成就放回去。
                self?.refreshPages()
                throw error
            }
        }
    }

    func pin(_ item: LifeEntry) {
        var next = item
        next.pinned = item.pinned != true
        apply(LifeCommand(action: "save", items: [next]))
    }

    func archive(_ item: LifeEntry) {
        front.performTask { [weak self] in
            do { try await self?.file(item) } catch {
                self?.refreshPages()
                throw error
            }
        }
    }

    /// 归档或取消归档，做成了才返回。
    func file(_ item: LifeEntry) async throws {
        var next = item
        // 归档的不再占着置顶的位置，到期提醒也随之停止。
        if item.done != true { next.pinned = false }
        let notice = item.done == true ? "已取消归档" : item.alert == nil ? "已归档" : "已归档，不再提醒"
        try await commit(LifeCommand(action: "complete", items: [next]), notice: notice)
    }

    private func canPin(_ item: LifeEntry) -> Bool { item.conflict != true && item.transferPeer == nil }
    private func canArchive(_ item: LifeEntry) -> Bool { item.conflict != true && Life.archiveKinds.contains(item.kind) }

    /// 左滑一行：删除、归档、置顶。leave 让这一行先离开原处，不等保存完成。参数为假表示归档，由列表决定要不要留下。
    func swipe(_ item: LifeEntry, leave: @escaping (Bool) -> Void) -> UISwipeActionsConfiguration {
        func row(_ title: String, _ symbol: String, _ color: UIColor, _ run: @escaping () -> Void) -> UIContextualAction {
            let action = UIContextualAction(style: .normal, title: title) { _, _, done in
                TouchFeedback.play(.tap)
                done(true)
                run()
            }
            action.image = icon(symbol)
            action.backgroundColor = color
            return action
        }
        var rows = [row("删除", "trash", .systemRed) { [weak self] in
            // 账单会牵连子钱包，仍要先确认；其他记录直接删，几秒内可以撤销。
            if Life.isBill(item.kind) { self?.remove(item); return }
            leave(true)
            self?.apply(LifeCommand(action: "delete", items: [item]))
        }]
        if canArchive(item) {
            rows.append(row(item.done == true ? "取消归档" : "归档", item.done == true ? "tray.and.arrow.up" : "archivebox", .systemGray) { [weak self] in
                leave(false)
                self?.archive(item)
            })
        }
        // 待办按时间排列，置顶不改变位置。
        if canPin(item), !Life.taskKinds.contains(item.kind) {
            rows.append(row(item.pinned == true ? "取消置顶" : "置顶", item.pinned == true ? "pin.slash" : "pin", .codaBlue) { [weak self] in
                // 滑开的行直接移动会画错位置，先从原处收起，保存后再从新位置出现。
                leave(true)
                self?.pin(item)
            })
        }
        let config = UISwipeActionsConfiguration(actions: rows)
        config.performsFirstActionWithFullSwipe = false
        return config
    }

    /// 列表里一条记录的快捷操作。
    func actions(_ item: LifeEntry) -> UIMenu {
        var rows: [UIMenuElement] = []
        if canPin(item) {
            let pinned = item.pinned == true
            rows.append(touchAction(title: pinned ? "取消置顶" : "置顶", image: icon(pinned ? "pin.slash" : "pin")) { [weak self] _ in self?.pin(item) })
        }
        if canArchive(item) {
            let done = item.done == true
            rows.append(touchAction(title: done ? "取消归档" : "归档", image: icon(done ? "tray.and.arrow.up" : "archivebox")) { [weak self] _ in self?.archive(item) })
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
        let direct = touchAction(title: "设备直连", image: icon("arrow.triangle.2.circlepath")) { [weak self] _ in
            self?.go(LifeDirectPage { [weak self] in self?.reload() })
        }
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

extension LifePage: UICollectionViewDelegate {
    func collectionView(_ collectionView: UICollectionView, shouldHighlightItemAt indexPath: IndexPath) -> Bool { indexPath.section == 1 }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        guard let item = record(indexPath) else { return }
        TouchFeedback.play(.selection)
        show(item)
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt indexPaths: [IndexPath],
                        point: CGPoint) -> UIContextMenuConfiguration? {
        guard let item = indexPaths.first.flatMap({ record($0) }) else { return nil }
        let menu = actions(item)
        return UIContextMenuConfiguration(actionProvider: { _ in menu })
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
