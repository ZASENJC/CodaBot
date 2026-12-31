import UIKit

/// 一类记录的列表。备忘和扫描件用双列卡片，待办按时间分组，其余按天排列。
final class LifeRecords: UIViewController {
    enum Scope {
        case memo, scan, task, all
        case related(LifeEntry)

        var title: String {
            switch self {
            case .memo: "备忘录"
            case .scan: "扫描件"
            case .task: "待办"
            case .all: "全部记录"
            case .related: "关联记录"
            }
        }
        var kinds: [String]? {
            switch self {
            case .memo: Life.memoKinds
            case .scan: ["scan"]
            case .task: Life.taskKinds
            case .all, .related: nil
            }
        }
        var grid: Bool {
            switch self {
            case .memo, .scan: true
            default: false
            }
        }
        var task: Bool { if case .task = self { true } else { false } }
        /// 归档的记录收在单独的视图里，「全部记录」仍然都列出来。
        var archives: Bool { grid }
    }

    private weak var home: LifePage?
    private let scope: Scope
    private var searching: Bool
    private var filter: String?
    private var archived: Bool
    private var keyword = ""
    private var entries: [String: LifeEntry] = [:]
    private var order: [LifeEntry] = []
    private var total = 0
    private var loading = false
    private var request: Task<Void, Never>?
    private var typing: Task<Void, Never>?
    private let search = UISearchController()
    private var list: UICollectionView!
    private var source: UICollectionViewDiffableDataSource<String, String>!
    private let pageSize = 60

    init(_ scope: Scope, searching: Bool = false, archived: Bool = false, home: LifePage?) {
        self.scope = scope
        self.searching = searching
        self.archived = archived
        self.home = home
        super.init(nibName: nil, bundle: nil)
        title = archived ? "已归档" : scope.title
    }
    required init?(coder: NSCoder) { nil }
    deinit { request?.cancel(); typing?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        list = UICollectionView(frame: view.bounds, collectionViewLayout: layout())
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.backgroundColor = .clear
        list.delegate = self
        list.alwaysBounceVertical = true
        list.keyboardDismissMode = .onDrag
        list.topEdgeEffect.style = .soft
        view.addSubview(list)
        connect()
        let refresh = UIRefreshControl()
        refresh.addAction(UIAction { [weak self] _ in self?.reload() }, for: .valueChanged)
        list.refreshControl = refresh
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.searchBar.placeholder = "关键词或 #标签"
        navigationItem.searchController = search
        // 底部留给应用的底栏，搜索框固定放在标题下方。
        navigationItem.preferredSearchBarPlacement = .stacked
        navigationItem.hidesSearchBarWhenScrolling = !searching
        updateActions()
        reload()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard searching else { return }
        searching = false
        DispatchQueue.main.async { [weak self] in self?.search.searchBar.becomeFirstResponder() }
    }

    private func updateActions() {
        switch scope {
        case .memo:
            navigationItem.rightBarButtonItems = [archiveItem(), buttonItem("plus", "记一条") { [weak self] in self?.home?.capture() }]
        case .scan:
            let add = UIBarButtonItem(image: icon("plus"), menu: home?.scanMenu())
            add.accessibilityLabel = "新扫描件"
            navigationItem.rightBarButtonItems = [archiveItem(), add]
        case .task:
            let kinds = Life.taskKinds.map { kind in
                touchAction(title: Life.label(kind), image: icon(Life.symbol(kind))) { [weak self] _ in self?.home?.create(kind) }
            }
            navigationItem.rightBarButtonItem = UIBarButtonItem(image: icon("plus"), menu: UIMenu(children: kinds))
            navigationItem.rightBarButtonItem?.accessibilityLabel = "新建待办"
        case .all:
            let choices = ([("", "全部类型")] + Life.kinds).map { key, name in
                touchAction(.selection, title: name, image: key.isEmpty ? nil : icon(Life.symbol(key)), state: key == (filter ?? "") ? .on : .off) { [weak self] _ in
                    guard let self else { return }
                    filter = key.nilIfEmpty
                    title = filter.map(Life.label) ?? scope.title
                    updateActions()
                    reload()
                }
            }
            navigationItem.rightBarButtonItem = UIBarButtonItem(image: icon("line.3.horizontal.decrease"), menu: UIMenu(children: choices))
            navigationItem.rightBarButtonItem?.accessibilityLabel = "按类型筛选"
        case .related: break
        }
    }

    private func archiveItem() -> UIBarButtonItem {
        let item = UIBarButtonItem(image: icon("ellipsis"), menu: UIMenu(children: [
            touchAction(.selection, title: "看已归档的", image: icon("archivebox"), state: archived ? .on : .off) { [weak self] _ in
                guard let self else { return }
                archived.toggle()
                title = archived ? "已归档" : scope.title
                updateActions()
                reload()
            }
        ]))
        item.accessibilityLabel = "更多"
        return item
    }

    // MARK: 布局

    private func layout() -> UICollectionViewLayout {
        guard scope.grid else {
            var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
            config.headerMode = .supplementary
            config.backgroundColor = .clear
            config.trailingSwipeActionsConfigurationProvider = { [weak self] path in
                guard let entry = self?.entry(path), let id = entry.id else { return nil }
                return self?.home?.swipe(entry) { [weak self] gone in
                    // 归档后仍留在「全部记录」里。
                    guard let self, gone else { return }
                    order.removeAll { $0.id == id }
                    display()
                }
            }
            return UICollectionViewCompositionalLayout.list(using: config)
        }
        let scan = scope.kinds == ["scan"]
        return UICollectionViewCompositionalLayout { _, environment in
            let columns = max(2, Int(environment.container.effectiveContentSize.width / 200))
            let large = environment.traitCollection.preferredContentSizeCategory.isAccessibilityCategory
            let count = large ? 1 : columns
            let text = UIFontMetrics(forTextStyle: .subheadline).scaledValue(for: 1, compatibleWith: environment.traitCollection)
            let height = scan ? 164 + 62 * text : 172 * max(1, text)
            let item = NSCollectionLayoutItem(layoutSize: .init(widthDimension: .fractionalWidth(1 / CGFloat(count)), heightDimension: .fractionalHeight(1)))
            let group = NSCollectionLayoutGroup.horizontal(layoutSize: .init(widthDimension: .fractionalWidth(1), heightDimension: .absolute(height)),
                                                           repeatingSubitem: item, count: count)
            group.interItemSpacing = .fixed(12)
            let section = NSCollectionLayoutSection(group: group)
            section.interGroupSpacing = 12
            section.contentInsets = .init(top: 8, leading: 16, bottom: 24, trailing: 16)
            return section
        }
    }

    private func connect() {
        let row = UICollectionView.CellRegistration<LifeRowCell, String> { [weak self] cell, _, id in self?.fill(cell, id) }
        let memo = UICollectionView.CellRegistration<MemoCell, String> { [weak self] cell, _, id in self?.fill(cell, id) }
        let scan = UICollectionView.CellRegistration<ScanCell, String> { [weak self] cell, _, id in self?.fill(cell, id) }
        let scope = scope
        source = UICollectionViewDiffableDataSource(collectionView: list) { view, path, id in
            switch scope {
            case .memo: view.dequeueConfiguredReusableCell(using: memo, for: path, item: id)
            case .scan: view.dequeueConfiguredReusableCell(using: scan, for: path, item: id)
            default: view.dequeueConfiguredReusableCell(using: row, for: path, item: id)
            }
        }
        guard !scope.grid else { return }
        let head = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind: UICollectionView.elementKindSectionHeader) { [weak self] cell, _, path in
            var content = UIListContentConfiguration.header()
            content.text = self?.source.sectionIdentifier(for: path.section)
            cell.contentConfiguration = content
        }
        source.supplementaryViewProvider = { view, _, path in view.dequeueConfiguredReusableSupplementary(using: head, for: path) }
    }

    private func fill(_ cell: UICollectionViewCell, _ id: String) {
        guard let entry = entries[id] else { return }
        if let cell = cell as? LifeRowCell {
            cell.toggle = Life.taskKinds.contains(entry.kind) ? { [weak self] in self?.home?.complete(entry) } : nil
            cell.show(entry, dated: scope.task || entry.pinned == true)
        }
        (cell as? MemoCell)?.show(entry)
        (cell as? ScanCell)?.show(entry)
    }

    private func entry(_ path: IndexPath) -> LifeEntry? { source.itemIdentifier(for: path).flatMap { entries[$0] } }

    // MARK: 数据

    func reload() { load(max(pageSize, order.count)) }

    private func load(_ limit: Int, offset: Int = 0) {
        guard isViewLoaded else { return }
        request?.cancel()
        // ACT: 待办一次取全，由界面按到期时间排序。超过 1000 条时需改为宿主按状态分页。
        let size = scope.task ? 1000 : min(1000, limit)
        var command = LifeCommand(action: "list", kind: filter ?? scope.kinds?.joined(separator: ","), query: keyword, offset: offset, limit: size,
                                  done: scope.archives ? archived : nil)
        if case .related(let entry) = scope {
            command.action = "related"
            command.text = entry.id
        }
        loading = true
        request = Task { [weak self] in
            do {
                let result = try await Life.run(command)
                try Task.checkCancellation()
                guard let self else { return }
                finished()
                if offset == 0 { order = [] }
                let known = Set(order.compactMap(\.id))
                order += result.items.filter { $0.id.map { !known.contains($0) } ?? false }
                total = result.total
                display()
            } catch is CancellationError {
                // 已有新的请求接手，由它收尾。
            } catch {
                self?.finished()
                self?.showError(error, feedback: false)
            }
        }
    }

    private func finished() {
        loading = false
        list.refreshControl?.endRefreshing()
    }

    private func display() {
        let previous = entries
        entries = Dictionary(order.compactMap { entry in entry.id.map { ($0, entry) } }) { $1 }
        var snapshot = NSDiffableDataSourceSnapshot<String, String>()
        for (name, items) in groups() where !items.isEmpty {
            snapshot.appendSections([name])
            snapshot.appendItems(items.compactMap(\.id), toSection: name)
        }
        source.apply(snapshot, animatingDifferences: !previous.isEmpty && !UIAccessibility.isReduceMotionEnabled)
        // 内容就地更新，不和移动放在同一次里。日期写法会随时间变，看得见的都重写。
        for path in list.indexPathsForVisibleItems {
            if let id = source.itemIdentifier(for: path), let cell = list.cellForItem(at: path) { fill(cell, id) }
        }
        contentUnavailableConfiguration = order.isEmpty ? unavailable() : nil
    }

    private func unavailable() -> UIContentUnavailableConfiguration {
        guard keyword.isEmpty else { return .search() }
        var state = UIContentUnavailableConfiguration.empty()
        state.image = icon(scope.kinds.map { Life.symbol($0[0]) } ?? "tray")
        state.text = archived ? "没有归档的记录" : "还没有" + scope.title
        return state
    }

    private func groups() -> [(String, [LifeEntry])] {
        guard !scope.grid else { return [("", order)] }
        guard scope.task else {
            var groups: [(String, [LifeEntry])] = []
            for entry in order {
                let name = entry.pinned == true ? "置顶" : Life.day(Life.date(entry.at))
                if let index = groups.firstIndex(where: { $0.0 == name }) { groups[index].1.append(entry) } else { groups.append((name, [entry])) }
            }
            return groups
        }
        let start = Life.millis(Calendar.current.startOfDay(for: Date())), end = start + 86_400_000
        let open = order.filter { $0.done != true }.sorted { $0.at < $1.at }
        // 清单类记录的时间是记下的时刻，不算到期。
        let dated = open.filter { ["reminder", "event", "deadline", "subscription"].contains($0.kind) }
        return [("已过期", dated.filter { $0.at < start }), ("今天", dated.filter { $0.at >= start && $0.at < end }),
                ("清单", open.filter { ["shopping", "parcel", "later"].contains($0.kind) }), ("之后", dated.filter { $0.at >= end }),
                ("已完成", order.filter { $0.done == true })]
    }
}

extension LifeRecords: UICollectionViewDelegate, UISearchResultsUpdating {
    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        guard let entry = entry(indexPath) else { return }
        TouchFeedback.play(.selection)
        home?.show(entry)
    }

    func collectionView(_ collectionView: UICollectionView, willDisplay cell: UICollectionViewCell, forItemAt indexPath: IndexPath) {
        guard !loading, !scope.task, order.count < total, source.itemIdentifier(for: indexPath) == order.last?.id else { return }
        load(pageSize, offset: order.count)
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt indexPaths: [IndexPath],
                        point: CGPoint) -> UIContextMenuConfiguration? {
        guard let entry = indexPaths.first.flatMap({ entry($0) }), let menu = home?.actions(entry) else { return nil }
        return UIContextMenuConfiguration(actionProvider: { _ in menu })
    }

    func updateSearchResults(for searchController: UISearchController) {
        let text = searchController.searchBar.text?.trimmed ?? ""
        typing?.cancel()
        guard text != keyword else { return }
        typing = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(260))
            guard let self, !Task.isCancelled else { return }
            keyword = text
            load(pageSize)
        }
    }
}

final class LifeRowCell: UICollectionViewListCell {
    private let row = LifeRow()
    var toggle: (() -> Void)? { didSet { row.toggle = toggle } }

    /// 整行朗读成一条，完成待办放进操作菜单。
    func show(_ entry: LifeEntry, dated: Bool = true) {
        row.show(entry, dated: dated)
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = row.spoken
        accessibilityCustomActions = toggle.map { toggle in
            [UIAccessibilityCustomAction(name: entry.done == true ? "恢复" : "完成") { _ in toggle(); return true }]
        }
        // 标题行数可能变了，让列表重新量这一行。
        invalidateIntrinsicContentSize()
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor), row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            row.topAnchor.constraint(equalTo: contentView.topAnchor), row.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            separatorLayoutGuide.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 62)
        ])
    }
    required init?(coder: NSCoder) { nil }
}

private class LifeGridCell: UICollectionViewCell {
    var shown: String?

    override init(frame: CGRect) {
        super.init(frame: frame)
        var plate = UIBackgroundConfiguration.clear()
        plate.backgroundColor = .secondarySystemGroupedBackground
        plate.cornerRadius = LifeCard.radius
        backgroundConfiguration = plate
        isAccessibilityElement = true
        accessibilityTraits = .button
    }
    required init?(coder: NSCoder) { nil }

    override var isHighlighted: Bool {
        didSet {
            guard !UIAccessibility.isReduceMotionEnabled else { alpha = isHighlighted ? 0.7 : 1; return }
            UIView.animate(springDuration: 0.3, bounce: 0.3, options: [.allowUserInteraction, .beginFromCurrentState]) {
                self.transform = self.isHighlighted ? CGAffineTransform(scaleX: 0.965, y: 0.965) : .identity
            }
        }
    }
}

/// 备忘卡片：有图时图在上，正文按剩余高度截断，底部是时间和类型标记。
private final class MemoCell: LifeGridCell {
    private let cover = UIImageView()
    private let body = lifeLabel(.subheadline, lines: 0)
    private let time = lifeLabel(.caption1, .secondaryLabel)
    private let mark = UIImageView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        cover.contentMode = .scaleAspectFill
        cover.clipsToBounds = true
        cover.layer.cornerRadius = 14
        cover.layer.cornerCurve = .continuous
        cover.backgroundColor = .tertiarySystemFill
        mark.preferredSymbolConfiguration = .init(textStyle: .caption1, scale: .medium)
        mark.tintColor = .secondaryLabel
        mark.setContentHuggingPriority(.required, for: .horizontal)
        body.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        // 短内容靠上，空出来的高度留在正文下方。
        let space = UIView()
        space.setContentHuggingPriority(.init(1), for: .vertical)
        space.setContentCompressionResistancePriority(.init(1), for: .vertical)
        let foot = UIStackView(arrangedSubviews: [time, mark])
        foot.spacing = 6
        let stack = UIStackView(arrangedSubviews: [cover, body, space, foot])
        stack.axis = .vertical
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -14),
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 14),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -12),
            cover.heightAnchor.constraint(equalTo: contentView.heightAnchor, multiplier: 0.46)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func show(_ entry: LifeEntry) {
        shown = entry.id
        let style = NSMutableParagraphStyle()
        style.lineSpacing = 2
        style.lineBreakMode = .byTruncatingTail
        body.attributedText = NSAttributedString(string: entry.body?.trimmed.nilIfEmpty ?? entry.title, attributes: [.paragraphStyle: style])
        time.text = Life.ago(entry.at)
        let voice = entry.asset?.mime.hasPrefix("audio/") == true
        mark.image = icon(entry.pinned == true ? "pin.fill" : "waveform")
        mark.isHidden = entry.pinned != true && !voice
        accessibilityLabel = [entry.pinned == true ? "置顶" : nil, voice ? "原声" : nil, entry.title, time.text].compactMap { $0 }.joined(separator: "，")
        cover.image = LifeThumbs.ready(entry)
        cover.isHidden = !LifeThumbs.available(entry)
        guard !cover.isHidden, cover.image == nil else { return }
        Task { [weak self] in
            let image = await LifeThumbs.image(entry)
            guard let self, shown == entry.id else { return }
            cover.image = image
        }
    }
}

/// 扫描件卡片：首页缩略图居中，下面是名称和日期。
private final class ScanCell: LifeGridCell {
    private let paper = UIImageView()
    private let name = lifeLabel(.subheadline, weight: .medium)
    private let time = lifeLabel(.caption1, .secondaryLabel)

    override init(frame: CGRect) {
        super.init(frame: frame)
        paper.contentMode = .scaleAspectFit
        paper.setContentHuggingPriority(.init(1), for: .vertical)
        paper.setContentCompressionResistancePriority(.init(1), for: .vertical)
        paper.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        for label in [name, time] { label.textAlignment = .center }
        let stack = UIStackView(arrangedSubviews: [paper, name, time])
        stack.axis = .vertical
        stack.spacing = 3
        stack.setCustomSpacing(10, after: paper)
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 12),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -12),
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 14),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -12)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func show(_ entry: LifeEntry) {
        shown = entry.id
        name.text = entry.title
        time.text = Life.ago(entry.at)
        accessibilityLabel = entry.title + "，" + (time.text ?? "")
        paper.image = LifeThumbs.ready(entry).map(Self.edged)
        guard paper.image == nil else { return }
        Task { [weak self] in
            let image = await LifeThumbs.image(entry)
            guard let self, shown == entry.id else { return }
            paper.image = image.map(Self.edged)
        }
    }

    /// 白底纸张放在白卡片上看不出边界，画一条细边。
    private static func edged(_ page: UIImage) -> UIImage {
        UIGraphicsImageRenderer(size: page.size).image { _ in
            let frame = CGRect(origin: .zero, size: page.size)
            let path = UIBezierPath(roundedRect: frame.insetBy(dx: 1, dy: 1), cornerRadius: 10)
            path.addClip()
            page.draw(in: frame)
            UIColor.black.withAlphaComponent(0.16).setStroke()
            path.lineWidth = 2
            path.stroke()
        }
    }
}
