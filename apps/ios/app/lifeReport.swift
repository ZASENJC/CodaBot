import UIKit
import WidgetKit

@MainActor
enum LifeLaunch {
    private static var pending: LifeDestination?
    private static var record: String?
    private static var undo: ReceiptNotice?

    static func route(_ url: URL) {
        guard let bundle = Bundle.main.bundleIdentifier, url.scheme == bundle + ".life",
              url.host == "record", url.pathComponents.count == 2, url.query == nil,
              let id = UUID(uuidString: url.lastPathComponent) else { return }
        open(.overview, id: id.uuidString.lowercased())
    }

    static func open(_ target: LifeDestination, id: String? = nil, undo: ReceiptNotice? = nil) {
        self.undo = undo
        record = id
        pending = target
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard let root = scenes.first(where: { $0.activationState == .foregroundActive })?.keyWindow?.rootViewController as? RootTabs
        else { return }
        present(on: root)
    }

    static func present(on root: RootTabs) {
        guard let action = pending, !root.reviewingHistory, root.viewIfLoaded?.window != nil else { return }
        let reference = record
        record = nil
        pending = nil
        if let notice = undo {
            undo = nil
            notice.confirmUndo(on: root)
            return
        }
        if root.presentedViewController == nil {
            if !root.hasCollectionDraft {
                root.showLife(action, id: reference)
                return
            }
            root.showLife()
        }
        // 保留未提交的收纳原件和表单，快捷入口临时呈现在上方。
        var front: UIViewController = root
        while let next = front.presentedViewController { front = next }
        // 备忘录面板已经开着，不再叠一个。
        if front is MemoIsland, reference == nil, action == .capture || action == .note { return }
        if let navigation = front as? UINavigationController, let page = navigation.topViewController as? LifePage {
            page.open(action, id: reference)
        } else {
            let page = LifePage()
            page.startingAt = action
            page.startingRecord = reference
            front.sheet(page)
        }
    }
}

@MainActor
enum LifeSnapshot {
    private static var version = 0
    // 冷启动时场景可能先于根页面激活，首次取得汇总也要刷新锁屏时留下的空时间线。
    private static var needsReload = true

    static func refresh(force: Bool = false) async {
        guard !Native.clearingHistory else { return }
        needsReload = needsReload || force
        version += 1
        let current = version
        do {
            let token = try LifeQueue.begin()
            let review = try await Life.run(LifeCommand(action: "report", limit: 1))
            guard current == version, let overview = review.report?.overview else { return }
            if try LifeQueue.publish(overview, token: token) || needsReload {
                needsReload = false
                WidgetCenter.shared.reloadTimelines(ofKind: "lifeToday")
            }
        } catch {
            // 锁屏时受保护的共享目录可能不可读，下次进入前台再更新。
        }
    }

    static func clear() {
        version += 1
        WidgetCenter.shared.reloadTimelines(ofKind: "lifeToday")
    }
}

/// 账本。柱形是近六个月净支出，点一根看那个月。下面是这个月的支出分类、子钱包用量和账单，不列备忘和待办。
final class LifeReportPage: UIViewController {
    private let select: (LifeEntry) -> Void
    private var month = Date()
    private let picker = UIButton(configuration: .plain())
    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let caption = lifeLabel(.footnote, .secondaryLabel, weight: .medium)
    private let amount = UILabel()
    private let detail = lifeLabel(.footnote, .secondaryLabel, lines: 0)
    private let bars = UIStackView()
    private let shareHead = LifeReportPage.header("支出分类")
    private let shares = LifeCard()
    private let walletHead = LifeReportPage.header("钱包")
    private let wallets = LifeCard()
    private let billHead = LifeReportPage.header("账单")
    private let bills = UIStackView()
    private var limit = 50
    private let more = UIButton(configuration: .plain())
    private var request: Task<Void, Never>?

    init(select: @escaping (LifeEntry) -> Void) {
        self.select = select
        super.init(nibName: nil, bundle: nil)
        picker.configuration?.image = icon("chevron.down")
        picker.configuration?.imagePlacement = .trailing
        picker.configuration?.imagePadding = 5
        picker.configuration?.baseForegroundColor = .label
        picker.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 11, weight: .bold)
        picker.accessibilityHint = "换一个月份"
        picker.enableTouchMenu()
        navigationItem.titleView = picker
        turn(to: month)
    }
    required init?(coder: NSCoder) { nil }
    deinit { request?.cancel() }

    private static func header(_ title: String) -> UILabel {
        let label = lifeLabel(.title3, weight: .semibold)
        label.text = title
        label.accessibilityTraits = .header
        return label
    }

    private func turn(to next: Date) {
        month = next
        limit = 50
        var title = AttributedString(next.formatted(.dateTime.year().month()))
        title.font = UIFont.systemFont(ofSize: 17, weight: .semibold)
        picker.configuration?.attributedTitle = title
        picker.menu = calendar()
        reload()
    }

    /// 今年逐月列出，更早的按年收起。
    private func calendar() -> UIMenu {
        let calendar = Calendar.current, now = Date(), year = calendar.component(.year, from: now)
        func rows(_ year: Int, _ last: Int) -> [UIAction] {
            (1...last).reversed().compactMap { number in
                guard let start = calendar.date(from: DateComponents(year: year, month: number)) else { return nil }
                return touchAction(.selection, title: "\(number)月", state: calendar.isDate(start, equalTo: month, toGranularity: .month) ? .on : .off) { [weak self] _ in
                    self?.turn(to: start)
                }
            }
        }
        let past = (1...9).map { UIMenu(title: "\(year - $0)年", children: rows(year - $0, 12)) }
        return UIMenu(children: [UIMenu(options: .displayInline, children: rows(year, calendar.component(.month, from: now))),
                                 UIMenu(options: .displayInline, children: past)])
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        scroll.alwaysBounceVertical = true
        scroll.topEdgeEffect.style = .soft
        stack.axis = .vertical
        stack.spacing = 12
        for part in [scroll, stack] { part.translatesAutoresizingMaskIntoConstraints = false }
        view.addSubview(scroll)
        scroll.addSubview(stack)
        let width = stack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -32)
        width.priority = .init(999)
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.topAnchor), scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 10),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -28),
            stack.centerXAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerXAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualToConstant: 700), width
        ])
        amount.font = .amount(36, .largeTitle)
        amount.adjustsFontForContentSizeCategory = true
        amount.adjustsFontSizeToFitWidth = true
        amount.minimumScaleFactor = 0.5
        bars.distribution = .fillEqually
        bars.alignment = .bottom
        bars.spacing = 6
        caption.text = "净支出"
        let summary = LifeCard(insets: .init(top: 18, leading: 18, bottom: 14, trailing: 18))
        for part in [caption, amount, detail, bars] { summary.content.addArrangedSubview(part) }
        summary.content.setCustomSpacing(16, after: detail)
        for card in [summary, shares, wallets] {
            card.isEnabled = false
            card.isAccessibilityElement = false
        }
        for card in [shares, wallets] { card.content.spacing = 14 }
        bills.axis = .vertical
        bills.spacing = 8
        more.configuration?.title = "显示更多"
        more.configuration?.baseForegroundColor = .secondaryLabel
        more.addAction(touchAction { [weak self] _ in self?.limit += 100; self?.reload() }, for: .touchUpInside)
        for part in [summary, shareHead, shares, walletHead, wallets, billHead, bills, more] { stack.addArrangedSubview(part) }
        for part in [summary, shares, wallets] { stack.setCustomSpacing(20, after: part) }
        let refresh = UIRefreshControl()
        refresh.addAction(UIAction { [weak self] _ in self?.reload() }, for: .valueChanged)
        scroll.refreshControl = refresh
        for part in stack.arrangedSubviews { part.isHidden = true }
        reload()
    }

    func reload() {
        guard isViewLoaded, let span = Calendar.current.dateInterval(of: .month, for: month) else { return }
        request?.cancel()
        let (start, end, size) = (Life.millis(span.start), Life.millis(span.end), min(1000, limit))
        request = Task { [weak self] in
            defer { self?.scroll.refreshControl?.endRefreshing() }
            do {
                async let summary = Life.run(LifeCommand(action: "report", start: start, limit: 1))
                async let list = Life.run(LifeCommand(action: "list", kind: Life.billKinds.joined(separator: ","), start: start, end: end, limit: size, pending: false))
                async let usage = Self.usage(start, end)
                let (report, items, used) = try await (summary.report, list, usage)
                try Task.checkCancellation()
                guard let report else { throw ServiceError("无法读取账本") }
                self?.show(report, items, used)
            } catch { self?.showError(error, feedback: false) }
        }
    }

    /// 这个月用到的子钱包，花得多的在前。同一笔账可以归进几个子钱包，各自按全额计。
    private static func usage(_ start: Int, _ end: Int) async throws -> [(name: String, month: LifeResult)] {
        var used: [(name: String, month: LifeResult)] = []
        for wallet in try await Life.wallets() {
            guard let id = wallet.id else { continue }
            let month = try await Life.run(LifeCommand(action: "walletView", start: start, end: end, limit: 1, walletIds: [id]))
            if month.total > 0 { used.append((wallet.name, month)) }
        }
        return used.sorted { $0.month.expense > $1.month.expense }
    }

    private func show(_ report: LifeReport, _ list: LifeResult, _ used: [(name: String, month: LifeResult)]) {
        for part in stack.arrangedSubviews { part.isHidden = false }
        amount.text = Life.money(report.monthlyExpense)
        let left = report.budget - report.monthlyExpense
        detail.text = ["收入 " + Life.money(report.monthlyIncome), report.recurring > 0 ? "计划续费 " + Life.money(report.recurring) : nil,
                       report.budget > 0 ? (left >= 0 ? "预算剩 " : "超预算 ") + Life.money(abs(left)) : nil].compactMap { $0 }.joined(separator: " · ")
        bars.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let peak = max(1, report.months.map(\.cents).max() ?? 1)
        for (index, bucket) in report.months.enumerated() {
            let bar = LifeMonthBar(bucket, peak: peak, current: index == report.months.count - 1)
            bar.addAction(touchAction(.selection) { [weak self] _ in
                if let start = bucket.start, index < report.months.count - 1 { self?.turn(to: Life.date(start)) }
            }, for: .touchUpInside)
            bars.addArrangedSubview(bar)
        }
        let spent = report.categories.filter { $0.cents > 0 }, sum = max(1, spent.map(\.cents).reduce(0, +))
        fill(shareHead, shares, spent.map { bucket in
            let ratio = CGFloat(bucket.cents) / CGFloat(sum), share = "\(Int((ratio * 100).rounded()))%"
            return LifeShareRow(bucket.label, note: share, cents: bucket.cents, ratio: ratio, spoken: "\(bucket.count) 笔，占 " + share)
        })
        fill(walletHead, wallets, used.map { name, month in
            let note = "\(month.total) 笔" + (month.income > 0 ? " · 收入 " + Life.money(month.income) : "")
            return LifeShareRow(name, note: note, cents: month.expense, ratio: CGFloat(max(0, month.expense)) / CGFloat(max(1, report.monthlyExpense)), spoken: note)
        })
        display(list.items)
        billHead.isHidden = list.items.isEmpty
        bills.isHidden = list.items.isEmpty
        more.isHidden = list.items.count >= list.total
    }

    private func fill(_ head: UILabel, _ card: LifeCard, _ rows: [UIView]) {
        card.content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        rows.forEach(card.content.addArrangedSubview)
        for part in [head, card] { part.isHidden = rows.isEmpty }
    }

    /// 按天分组。周期账单只占一行，记的是第一次的日期，单独放一组。
    private func display(_ entries: [LifeEntry]) {
        bills.arrangedSubviews.forEach { $0.removeFromSuperview() }
        func group(_ entry: LifeEntry) -> String {
            entry.pinned == true ? "置顶" : entry.cycle?.nilIfEmpty != nil ? "周期账单" : Life.day(Life.date(entry.at))
        }
        var rest = entries[...]
        while let first = rest.first {
            let name = group(first), rows = rest.prefix { group($0) == name }
            rest = rest.dropFirst(rows.count)
            let head = lifeLabel(.footnote, .secondaryLabel, weight: .medium)
            head.text = name
            bills.addArrangedSubview(head)
            let card = LifeGroup(Array(rows), dated: first.pinned == true || first.cycle?.nilIfEmpty != nil) { [weak self] in self?.select($0) }
            bills.addArrangedSubview(card)
            bills.setCustomSpacing(16, after: card)
        }
    }
}

/// 一个月的柱形，可点。
private final class LifeMonthBar: UIControl {
    init(_ bucket: LifeBucket, peak: Int, current: Bool) {
        super.init(frame: .zero)
        let bar = UIView(), name = lifeLabel(.caption2, current ? .label : .secondaryLabel, weight: current ? .semibold : .regular)
        bar.backgroundColor = current ? .codaBlue : .systemFill
        bar.layer.cornerRadius = 7
        bar.layer.cornerCurve = .continuous
        bar.isUserInteractionEnabled = false
        name.text = bucket.start.map { Life.date($0).formatted(.dateTime.month(.defaultDigits)) } ?? bucket.label
        name.textAlignment = .center
        name.adjustsFontSizeToFitWidth = true
        for part in [bar, name] {
            part.translatesAutoresizingMaskIntoConstraints = false
            addSubview(part)
        }
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 128),
            name.leadingAnchor.constraint(equalTo: leadingAnchor), name.trailingAnchor.constraint(equalTo: trailingAnchor),
            name.bottomAnchor.constraint(equalTo: bottomAnchor), bar.bottomAnchor.constraint(equalTo: name.topAnchor, constant: -7),
            bar.centerXAnchor.constraint(equalTo: centerXAnchor), bar.widthAnchor.constraint(equalTo: widthAnchor, multiplier: 0.62),
            bar.heightAnchor.constraint(equalToConstant: max(8, 100 * CGFloat(max(0, bucket.cents)) / CGFloat(peak)))
        ])
        isAccessibilityElement = true
        accessibilityTraits = current ? [.button, .selected] : .button
        accessibilityLabel = (name.text ?? "") + "，净支出 " + Life.money(bucket.cents)
    }
    required init?(coder: NSCoder) { nil }
    override var isHighlighted: Bool { didSet { alpha = isHighlighted ? 0.5 : 1 } }
}

/// 一项的金额与占比，分类和子钱包共用。
private final class LifeShareRow: UIView {
    init(_ title: String, note: String, cents: Int, ratio: CGFloat, spoken: String) {
        super.init(frame: .zero)
        let name = lifeLabel(.subheadline), value = UILabel(), aside = lifeLabel(.caption1, .secondaryLabel)
        name.text = title
        aside.text = note
        value.text = Life.money(cents)
        value.font = .amount(15, .subheadline, weight: .medium)
        value.adjustsFontForContentSizeCategory = true
        // 放不下时先截名称，再截说明，金额始终完整。
        for (label, rank) in [(aside, UILayoutPriority(751)), (value, .required)] {
            label.setContentHuggingPriority(.required, for: .horizontal)
            label.setContentCompressionResistancePriority(rank, for: .horizontal)
        }
        let head = UIStackView(arrangedSubviews: [name, aside, value])
        head.spacing = 8
        let bar = UIProgressView(progressViewStyle: .bar)
        bar.progress = Float(min(1, ratio))
        bar.progressTintColor = .codaBlue
        bar.trackTintColor = .tertiarySystemFill
        bar.layer.cornerRadius = 3
        bar.clipsToBounds = true
        bar.heightAnchor.constraint(equalToConstant: 6).isActive = true
        let column = UIStackView(arrangedSubviews: [head, bar])
        column.axis = .vertical
        column.spacing = 7
        column.translatesAutoresizingMaskIntoConstraints = false
        addSubview(column)
        NSLayoutConstraint.activate([
            column.leadingAnchor.constraint(equalTo: leadingAnchor), column.trailingAnchor.constraint(equalTo: trailingAnchor),
            column.topAnchor.constraint(equalTo: topAnchor), column.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        isAccessibilityElement = true
        accessibilityLabel = [title, Life.money(cents), spoken].joined(separator: "，")
    }
    required init?(coder: NSCoder) { nil }
}

/// 一组账单，点一行打开。
private final class LifeGroup: UIView {
    init(_ entries: [LifeEntry], dated: Bool, open: @escaping (LifeEntry) -> Void) {
        super.init(frame: .zero)
        backgroundColor = .secondarySystemGroupedBackground
        layer.cornerRadius = LifeCard.radius
        layer.cornerCurve = .continuous
        clipsToBounds = true
        let stack = UIStackView()
        stack.axis = .vertical
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor), stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 4), stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -4)
        ])
        for (index, entry) in entries.enumerated() {
            let row = LifeGroupRow(entry, dated: dated, separated: index > 0)
            row.addAction(touchAction(.selection) { _ in open(entry) }, for: .touchUpInside)
            stack.addArrangedSubview(row)
        }
    }
    required init?(coder: NSCoder) { nil }
}

private final class LifeGroupRow: UIControl {
    init(_ entry: LifeEntry, dated: Bool, separated: Bool) {
        super.init(frame: .zero)
        let row = LifeRow()
        row.show(entry, dated: dated)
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
        accessibilityLabel = row.spoken
    }
    required init?(coder: NSCoder) { nil }

    override var isHighlighted: Bool { didSet { backgroundColor = isHighlighted ? .tertiarySystemFill : .clear } }
}
