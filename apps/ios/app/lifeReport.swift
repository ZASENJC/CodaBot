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

/// 收支分析与个人日报。柱形是近六个月净支出，点一根看那个月；分类按占比排列，最后是当天的记录。
final class LifeReportPage: UIViewController {
    private let select: (LifeEntry) -> Void
    private let date = UIDatePicker()
    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let caption = lifeLabel(.footnote, .secondaryLabel, weight: .medium)
    private let amount = UILabel()
    private let detail = lifeLabel(.footnote, .secondaryLabel, lines: 0)
    private let months = UIStackView()
    private let shares = LifeCard()
    private let shareHead = LifeReportPage.header("支出分类")
    private let dayHead = LifeReportPage.header("")
    private let day = LifeCard()
    private let records = LifeGroup()
    private var limit = 50
    private let more = UIButton(configuration: .plain())
    private var request: Task<Void, Never>?

    init(select: @escaping (LifeEntry) -> Void) {
        self.select = select
        super.init(nibName: nil, bundle: nil)
        date.datePickerMode = .date
        date.preferredDatePickerStyle = .compact
        date.minimumDate = Life.date(86400000)
        date.maximumDate = Life.date(4102244800000 - 86400000)
        date.accessibilityLabel = "回顾日期"
        date.addAction(UIAction { [weak self] _ in self?.limit = 50; self?.reload() }, for: .valueChanged)
        navigationItem.titleView = date
    }
    required init?(coder: NSCoder) { nil }
    deinit { request?.cancel() }

    private static func header(_ title: String) -> UILabel {
        let label = lifeLabel(.title3, weight: .semibold)
        label.text = title
        label.accessibilityTraits = .header
        return label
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
        months.distribution = .fillEqually
        months.alignment = .bottom
        months.spacing = 6
        let month = LifeCard(insets: .init(top: 18, leading: 18, bottom: 14, trailing: 18))
        for part in [caption, amount, detail, months] { month.content.addArrangedSubview(part) }
        month.content.setCustomSpacing(16, after: detail)
        for card in [month, shares, day] {
            card.isEnabled = false
            card.isAccessibilityElement = false
        }
        shares.content.spacing = 14
        more.configuration?.title = "显示更多"
        more.configuration?.baseForegroundColor = .secondaryLabel
        more.addAction(touchAction { [weak self] _ in self?.limit += 100; self?.reload() }, for: .touchUpInside)
        records.open = { [weak self] in self?.select($0) }
        for part in [month, shareHead, shares, dayHead, day, records, more] { stack.addArrangedSubview(part) }
        for part in [month, shares] { stack.setCustomSpacing(20, after: part) }
        let refresh = UIRefreshControl()
        refresh.addAction(UIAction { [weak self] _ in self?.reload() }, for: .valueChanged)
        scroll.refreshControl = refresh
        for part in stack.arrangedSubviews { part.isHidden = true }
        reload()
    }

    func reload() {
        guard isViewLoaded else { return }
        request?.cancel()
        let command = LifeCommand(action: "report", start: Life.millis(date.date), limit: min(1000, limit))
        request = Task { [weak self] in
            defer { self?.scroll.refreshControl?.endRefreshing() }
            do {
                let response = try await Life.run(command)
                try Task.checkCancellation()
                guard let report = response.report else { throw ServiceError("无法生成生活回顾") }
                self?.show(report, response)
            } catch { self?.showError(error, feedback: false) }
        }
    }

    private func show(_ report: LifeReport, _ response: LifeResult) {
        for part in stack.arrangedSubviews { part.isHidden = false }
        let start = report.months.last?.start ?? Life.millis(date.date)
        caption.text = Life.date(start).formatted(.dateTime.year().month()) + "净支出"
        amount.text = Life.money(report.monthlyExpense)
        let left = report.budget - report.monthlyExpense
        detail.text = ["收入 " + Life.money(report.monthlyIncome), report.recurring > 0 ? "计划续费 " + Life.money(report.recurring) : nil,
                       report.budget > 0 ? (left >= 0 ? "预算剩 " : "超预算 ") + Life.money(abs(left)) : nil].compactMap { $0 }.joined(separator: " · ")
        months.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let peak = max(1, report.months.map(\.cents).max() ?? 1)
        for (index, bucket) in report.months.enumerated() {
            let bar = LifeMonthBar(bucket, peak: peak, current: index == report.months.count - 1)
            bar.addAction(touchAction(.selection) { [weak self] _ in
                guard let self, let start = bucket.start, index < report.months.count - 1 else { return }
                date.date = Life.date(start)
                limit = 50
                reload()
            }, for: .touchUpInside)
            months.addArrangedSubview(bar)
        }
        shares.content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let spent = report.categories.filter { $0.cents > 0 }, sum = max(1, spent.map(\.cents).reduce(0, +))
        for bucket in spent { shares.content.addArrangedSubview(LifeShareRow(bucket, ratio: CGFloat(bucket.cents) / CGFloat(sum))) }
        shares.isHidden = spent.isEmpty
        shareHead.isHidden = spent.isEmpty
        dayHead.text = Life.day(date.date)
        day.content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let overview = report.overview
        let row = UIStackView(arrangedSubviews: [metric("支出", Life.money(overview.expense)), metric("收入", Life.money(overview.income)),
                                                 metric("待办", String(overview.pending)), metric("记录", String(overview.count))])
        row.distribution = .fillProportionally
        row.spacing = 10
        day.content.addArrangedSubview(row)
        records.show(response.items)
        records.isHidden = response.items.isEmpty
        more.isHidden = response.items.count >= response.total
    }

    private func metric(_ name: String, _ value: String) -> UIView {
        let title = lifeLabel(.caption1, .secondaryLabel), number = UILabel()
        title.text = name
        number.text = value
        number.font = .amount(17, .headline)
        number.adjustsFontForContentSizeCategory = true
        number.adjustsFontSizeToFitWidth = true
        number.minimumScaleFactor = 0.6
        let column = UIStackView(arrangedSubviews: [title, number])
        column.axis = .vertical
        column.spacing = 3
        column.isAccessibilityElement = true
        column.accessibilityLabel = name + "，" + value
        return column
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

/// 一个分类的金额与占比。
private final class LifeShareRow: UIView {
    init(_ bucket: LifeBucket, ratio: CGFloat) {
        super.init(frame: .zero)
        let name = lifeLabel(.subheadline), value = UILabel()
        name.text = bucket.label
        value.text = Life.money(bucket.cents)
        value.font = .amount(15, .subheadline, weight: .medium)
        value.adjustsFontForContentSizeCategory = true
        value.setContentHuggingPriority(.required, for: .horizontal)
        let share = lifeLabel(.caption1, .secondaryLabel)
        share.text = "\(Int((ratio * 100).rounded()))%"
        share.setContentHuggingPriority(.required, for: .horizontal)
        let head = UIStackView(arrangedSubviews: [name, share, value])
        head.spacing = 8
        let bar = UIProgressView(progressViewStyle: .bar)
        bar.progress = Float(ratio)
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
        accessibilityLabel = "\(bucket.label)，\(bucket.count) 笔，\(Life.money(bucket.cents))，占 \(share.text ?? "")"
    }
    required init?(coder: NSCoder) { nil }
}

/// 一天的记录，点一行打开。
private final class LifeGroup: UIView {
    private let stack = UIStackView()
    var open: ((LifeEntry) -> Void)?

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
            stack.addArrangedSubview(row)
        }
    }
}

private final class LifeGroupRow: UIControl {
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
    }
    required init?(coder: NSCoder) { nil }

    override var isHighlighted: Bool { didSet { backgroundColor = isHighlighted ? .tertiarySystemFill : .clear } }
}
