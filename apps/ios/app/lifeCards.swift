import UIKit

extension UIColor {
    /// 设计令牌 `--uiBrand`：图形用的淡蓝，浅色模式略深以保证对比。
    static let codaBlue = UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(red: 134 / 255, green: 197 / 255, blue: 250 / 255, alpha: 1) : UIColor(red: 47 / 255, green: 138 / 255, blue: 220 / 255, alpha: 1) }
}

extension UIFont {
    /// 金额用等宽圆体数字，跳动时不左右晃。
    static func amount(_ size: CGFloat, _ style: UIFont.TextStyle, weight: UIFont.Weight = .semibold) -> UIFont {
        let base = UIFont.monospacedDigitSystemFont(ofSize: size, weight: weight)
        let round = base.fontDescriptor.withDesign(.rounded).map { UIFont(descriptor: $0, size: size) } ?? base
        return UIFontMetrics(forTextStyle: style).scaledFont(for: round)
    }
}

func lifeLabel(_ style: UIFont.TextStyle, _ color: UIColor = .label, lines: Int = 1, weight: UIFont.Weight? = nil) -> UILabel {
    let label = UILabel()
    let font = UIFont.preferredFont(forTextStyle: style, compatibleWith: UITraitCollection(preferredContentSizeCategory: .large))
    label.font = weight.map { UIFontMetrics(forTextStyle: style).scaledFont(for: .systemFont(ofSize: font.pointSize, weight: $0)) }
        ?? .preferredFont(forTextStyle: style)
    label.adjustsFontForContentSizeCategory = true
    label.textColor = color
    label.numberOfLines = lines
    return label
}

/// 生活页的卡片底板。整张可点，按下时下沉，松手回弹。
class LifeCard: UIControl {
    static let radius: CGFloat = 22
    let content = UIStackView()

    init(insets: NSDirectionalEdgeInsets = .init(top: 14, leading: 16, bottom: 14, trailing: 16)) {
        super.init(frame: .zero)
        backgroundColor = .secondarySystemGroupedBackground
        layer.cornerRadius = Self.radius
        layer.cornerCurve = .continuous
        content.axis = .vertical
        content.spacing = 6
        content.isLayoutMarginsRelativeArrangement = true
        content.directionalLayoutMargins = insets
        content.translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: leadingAnchor), content.trailingAnchor.constraint(equalTo: trailingAnchor),
            content.topAnchor.constraint(equalTo: topAnchor), content.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
    }
    required init?(coder: NSCoder) { nil }

    func tap(_ action: @escaping () -> Void) { addAction(touchAction { _ in action() }, for: .touchUpInside) }

    /// 卡片里只有按钮单独响应，其余位置都算点了整张卡片。
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard let hit = super.hitTest(point, with: event) else { return nil }
        return hit is UIControl ? hit : self
    }

    override var isHighlighted: Bool {
        didSet {
            guard isHighlighted != oldValue else { return }
            let pressed = isHighlighted
            guard !UIAccessibility.isReduceMotionEnabled else { alpha = pressed ? 0.7 : 1; return }
            UIView.animate(springDuration: pressed ? 0.16 : 0.42, bounce: pressed ? 0 : 0.36, options: [.allowUserInteraction, .beginFromCurrentState]) {
                self.transform = pressed ? CGAffineTransform(scaleX: 0.965, y: 0.965) : .identity
            }
        }
    }
}

/// 备忘录入口。底部沿用输入框的弧形彩光，点卡片直接开始说。
final class LifeMemoCard: LifeCard {
    private let light = ComposerLight()
    private let snippet = lifeLabel(.subheadline, .secondaryLabel, lines: 3)
    private let count = UIButton(configuration: .plain())
    private let type = UIButton(configuration: .plain())
    var openList: (() -> Void)?
    var typing: (() -> Void)?

    init() {
        super.init()
        clipsToBounds = true
        light.translatesAutoresizingMaskIntoConstraints = false
        insertSubview(light, at: 0)
        let title = lifeLabel(.headline, weight: .semibold)
        title.text = "备忘录"
        count.configuration?.contentInsets = .init(top: 6, leading: 8, bottom: 6, trailing: 0)
        count.configuration?.baseForegroundColor = .secondaryLabel
        count.setContentHuggingPriority(.required, for: .horizontal)
        count.contentHorizontalAlignment = .trailing
        count.widthAnchor.constraint(greaterThanOrEqualToConstant: 56).isActive = true
        count.heightAnchor.constraint(greaterThanOrEqualToConstant: 36).isActive = true
        count.addAction(touchAction { [weak self] _ in self?.openList?() }, for: .touchUpInside)
        let head = UIStackView(arrangedSubviews: [title, UIView(), count])
        head.alignment = .center
        let mic = UIImageView(image: icon("mic.fill"))
        mic.preferredSymbolConfiguration = .init(pointSize: 18, weight: .semibold)
        mic.tintColor = .systemBackground
        mic.contentMode = .center
        mic.backgroundColor = .label
        mic.layer.cornerRadius = 23
        type.configuration?.image = icon("keyboard")
        type.configuration?.contentInsets = .zero
        type.configuration?.baseForegroundColor = .label
        type.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 17, weight: .medium)
        type.addAction(touchAction { [weak self] _ in self?.typing?() }, for: .touchUpInside)
        let foot = UIStackView(arrangedSubviews: [type, UIView(), mic])
        foot.alignment = .center
        let space = UIView()
        space.setContentHuggingPriority(.init(1), for: .vertical)
        for part in [head, snippet, space, foot] { content.addArrangedSubview(part) }
        content.spacing = 2
        NSLayoutConstraint.activate([
            light.leadingAnchor.constraint(equalTo: leadingAnchor), light.trailingAnchor.constraint(equalTo: trailingAnchor),
            light.bottomAnchor.constraint(equalTo: bottomAnchor), light.heightAnchor.constraint(equalToConstant: 104),
            mic.widthAnchor.constraint(equalToConstant: 46), mic.heightAnchor.constraint(equalToConstant: 46),
            type.widthAnchor.constraint(equalToConstant: 44), type.heightAnchor.constraint(equalToConstant: 44),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 184)
        ])
        light.set(active: true, listening: false)
        accessibilityLabel = "备忘录"
        accessibilityHint = "开始说话并转成文字"
    }
    required init?(coder: NSCoder) { nil }

    /// archived 表示还有归档的备忘，没有未归档的也要留着入口。
    func show(_ latest: LifeEntry?, total: Int, archived: Bool) {
        snippet.text = latest.map { $0.body?.trimmed.nilIfEmpty ?? $0.title }
        var title = AttributedString(total > 0 ? "\(total)" : "已归档")
        title.font = UIFont.amount(13, .footnote, weight: .medium)
        count.configuration?.attributedTitle = title
        count.configuration?.image = icon("chevron.right")
        count.configuration?.imagePlacement = .trailing
        count.configuration?.imagePadding = 3
        count.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 11, weight: .semibold)
        count.isHidden = total == 0 && !archived
        accessibilityValue = latest.map { "最近一条，" + $0.title }
        accessibilityCustomActions = [
            UIAccessibilityCustomAction(name: "打字") { [weak self] _ in self?.typing?(); return true },
            UIAccessibilityCustomAction(name: "全部备忘") { [weak self] _ in self?.openList?(); return true }
        ]
    }
}

/// 图标、名称加一行状态的小卡片。
final class LifeSmallCard: LifeCard {
    private let detail = lifeLabel(.footnote, .secondaryLabel, lines: 2)
    private let more = UIButton(configuration: .plain())
    private let number = lifeLabel(.footnote, .secondaryLabel)
    private let name: String
    var openList: (() -> Void)?

    init(_ name: String, symbol: String) {
        self.name = name
        super.init(insets: .init(top: 12, leading: 14, bottom: 10, trailing: 14))
        let image = UIImageView(image: icon(symbol))
        image.preferredSymbolConfiguration = .init(pointSize: 17, weight: .medium)
        image.tintColor = .label
        image.setContentHuggingPriority(.required, for: .horizontal)
        let title = lifeLabel(.subheadline, weight: .semibold)
        title.text = name
        title.adjustsFontSizeToFitWidth = true
        title.minimumScaleFactor = 0.8
        number.setContentHuggingPriority(.required, for: .horizontal)
        number.setContentCompressionResistancePriority(.required, for: .horizontal)
        let head = UIStackView(arrangedSubviews: [image, title, number])
        head.spacing = 7
        head.alignment = .center
        more.configuration?.contentInsets = .init(top: 5, leading: 0, bottom: 3, trailing: 12)
        more.configuration?.baseForegroundColor = .secondaryLabel
        more.configuration?.image = icon("chevron.right")
        more.configuration?.imagePlacement = .trailing
        more.configuration?.imagePadding = 3
        more.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 11, weight: .semibold)
        more.contentHorizontalAlignment = .leading
        more.contentVerticalAlignment = .bottom
        // 下半张卡片都算点列表入口，上半张是主操作。
        more.heightAnchor.constraint(greaterThanOrEqualToConstant: 42).isActive = true
        more.addAction(touchAction { [weak self] _ in self?.openList?() }, for: .touchUpInside)
        let space = UIView()
        space.setContentHuggingPriority(.init(1), for: .vertical)
        for part in [head, space, detail, more] { content.addArrangedSubview(part) }
        content.spacing = 2
        accessibilityLabel = name
        show(nil)
    }
    required init?(coder: NSCoder) { nil }

    /// listed 为真时状态文字可点，进入对应列表。count 显示在名称右侧。
    func show(_ text: String?, count: Int = 0, listed: Bool = false) {
        number.text = count > 0 ? String(count) : nil
        number.font = .amount(13, .footnote, weight: .medium)
        detail.text = text
        detail.isHidden = listed || text == nil
        var title = AttributedString(text ?? "")
        title.font = UIFont.preferredFont(forTextStyle: .footnote)
        more.configuration?.attributedTitle = title
        more.isHidden = !listed || text == nil
        accessibilityValue = [count > 0 ? "\(count) 项" : nil, text].compactMap { $0 }.joined(separator: "，")
        accessibilityCustomActions = listed ? [UIAccessibilityCustomAction(name: "全部" + name) { [weak self] _ in self?.openList?(); return true }] : nil
    }
}

/// 图标在上、名称在下的小格，记账区一排三个。
final class LifeTile: LifeCard {
    private let badge = lifeLabel(.caption2, .onBrandContainer, weight: .semibold)
    private let name: String

    init(_ name: String, symbol: String) {
        self.name = name
        super.init(insets: .init(top: 13, leading: 4, bottom: 11, trailing: 4))
        let image = UIImageView(image: icon(symbol))
        image.preferredSymbolConfiguration = .init(pointSize: 20, weight: .medium)
        image.tintColor = .label
        image.contentMode = .center
        image.heightAnchor.constraint(equalToConstant: 26).isActive = true
        let title = lifeLabel(.caption1, weight: .medium)
        title.text = name
        title.textAlignment = .center
        title.adjustsFontSizeToFitWidth = true
        title.minimumScaleFactor = 0.75
        content.addArrangedSubview(image)
        content.addArrangedSubview(title)
        badge.textAlignment = .center
        badge.backgroundColor = .brandContainer
        badge.layer.cornerRadius = 9
        badge.clipsToBounds = true
        badge.isHidden = true
        badge.translatesAutoresizingMaskIntoConstraints = false
        addSubview(badge)
        NSLayoutConstraint.activate([
            badge.topAnchor.constraint(equalTo: topAnchor, constant: 8), badge.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            badge.heightAnchor.constraint(equalToConstant: 18), badge.widthAnchor.constraint(greaterThanOrEqualToConstant: 18)
        ])
        accessibilityLabel = name
    }
    required init?(coder: NSCoder) { nil }

    func show(badge count: Int) {
        badge.isHidden = count == 0
        badge.text = count > 99 ? " 99+ " : " \(count) "
        accessibilityValue = count == 0 ? nil : "\(count) 笔待确认"
    }
}

/// 本月收支一览：大字净支出，右侧是近六个月的柱形，有预算时加一条进度。底部直接记一笔，也可以说一句。
final class LifeLedgerCard: LifeCard {
    private let caption = lifeLabel(.footnote, .secondaryLabel, weight: .medium)
    private let amount = UILabel()
    private let detail = lifeLabel(.footnote, .secondaryLabel)
    private let bars = LifeBars()
    private let budget = UIProgressView(progressViewStyle: .bar)
    var write: (() -> Void)?
    var speak: (() -> Void)?

    init() {
        super.init(insets: .init(top: 16, leading: 18, bottom: 14, trailing: 18))
        amount.font = .amount(33, .largeTitle)
        amount.adjustsFontForContentSizeCategory = true
        amount.adjustsFontSizeToFitWidth = true
        amount.minimumScaleFactor = 0.55
        detail.adjustsFontSizeToFitWidth = true
        detail.minimumScaleFactor = 0.75
        budget.progressTintColor = .label
        budget.trackTintColor = .tertiarySystemFill
        budget.layer.cornerRadius = 2.5
        budget.clipsToBounds = true
        budget.heightAnchor.constraint(equalToConstant: 5).isActive = true
        let figures = UIStackView(arrangedSubviews: [caption, amount, detail])
        figures.axis = .vertical
        figures.spacing = 3
        let row = UIStackView(arrangedSubviews: [figures, bars])
        row.alignment = .bottom
        row.spacing = 14
        let pen = UIButton(configuration: .filled(), primaryAction: touchAction(title: "记一笔", image: icon("square.and.pencil")) { [weak self] _ in self?.write?() })
        pen.configuration?.cornerStyle = .capsule
        pen.configuration?.imagePadding = 7
        pen.configuration?.baseBackgroundColor = .brandContainer
        pen.configuration?.baseForegroundColor = .onBrandContainer
        pen.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 15, weight: .semibold)
        pen.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
            var next = attributes
            next.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .semibold))
            return next
        }
        let mic = UIButton(configuration: .filled(), primaryAction: touchAction(.press, image: icon("mic.fill")) { [weak self] _ in self?.speak?() })
        mic.configuration?.cornerStyle = .capsule
        mic.configuration?.baseBackgroundColor = .label
        mic.configuration?.baseForegroundColor = .systemBackground
        mic.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 16, weight: .semibold)
        mic.accessibilityLabel = "说一句记账"
        let foot = UIStackView(arrangedSubviews: [pen, mic])
        foot.spacing = 10
        for part in [row, budget, foot] { content.addArrangedSubview(part) }
        content.setCustomSpacing(12, after: row)
        content.setCustomSpacing(14, after: budget)
        pen.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        mic.widthAnchor.constraint(equalToConstant: 44).isActive = true
        accessibilityCustomActions = [
            UIAccessibilityCustomAction(name: "记一笔") { [weak self] _ in self?.write?(); return true },
            UIAccessibilityCustomAction(name: "说一句记账") { [weak self] _ in self?.speak?(); return true }
        ]
        bars.widthAnchor.constraint(equalToConstant: 96).isActive = true
        bars.heightAnchor.constraint(equalToConstant: 62).isActive = true
    }
    required init?(coder: NSCoder) { nil }

    func show(_ report: LifeReport) {
        let month = Life.date(report.months.last?.start ?? Life.millis(Date())).formatted(.dateTime.month())
        caption.text = month + "支出"
        amount.text = Life.money(report.monthlyExpense)
        let left = report.budget - report.monthlyExpense
        detail.text = ["收入 " + Life.money(report.monthlyIncome),
                       report.budget > 0 ? (left >= 0 ? "预算剩 " : "超预算 ") + Life.money(abs(left)) : nil].compactMap { $0 }.joined(separator: " · ")
        budget.isHidden = report.budget <= 0
        budget.progress = report.budget > 0 ? Float(min(1, max(0, Double(report.monthlyExpense) / Double(report.budget)))) : 0
        budget.progressTintColor = left < 0 ? .systemRed : .label
        bars.values = report.months.map { max(0, $0.cents) }
        accessibilityLabel = "账本，" + (caption.text ?? "")
        accessibilityValue = [amount.text, detail.text].compactMap { $0 }.joined(separator: "，")
    }
}

/// 等宽圆头柱形，最后一根是当前月份。
final class LifeBars: UIView {
    var values: [Int] = [] { didSet { setNeedsDisplay() } }

    init() {
        super.init(frame: .zero)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isUserInteractionEnabled = false
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: LifeBars, _: UITraitCollection) in view.setNeedsDisplay() }
    }
    required init?(coder: NSCoder) { nil }

    override func draw(_ rect: CGRect) {
        guard !values.isEmpty else { return }
        let peak = max(1, values.max() ?? 1), step = bounds.width / CGFloat(values.count), width = min(11, step * 0.62)
        for (index, value) in values.enumerated() {
            let height = max(width, bounds.height * CGFloat(value) / CGFloat(peak))
            (index == values.count - 1 ? UIColor.codaBlue : .systemFill).setFill()
            UIBezierPath(roundedRect: CGRect(x: bounds.maxX - step * CGFloat(values.count - index) + (step - width), y: bounds.height - height, width: width, height: height),
                         cornerRadius: width / 2).fill()
        }
    }
}

/// 一条记录：类型图标、标题、一行说明，右侧是附件缩略图或完成圈。
final class LifeRow: UIView {
    private let symbol = UIImageView()
    private let title = lifeLabel(.body, lines: 2)
    private let detail = lifeLabel(.footnote, .secondaryLabel)
    private let amount = UILabel()
    private let thumb = UIImageView()
    private let check = UIButton(configuration: .plain())
    private var shown: String?
    var toggle: (() -> Void)?
    var spoken: String { [title.text, amount.isHidden ? nil : amount.text, detail.text].compactMap { $0?.nilIfEmpty }.joined(separator: "，") }

    init() {
        super.init(frame: .zero)
        symbol.contentMode = .center
        symbol.preferredSymbolConfiguration = .init(pointSize: 15, weight: .medium)
        symbol.tintColor = .label
        symbol.backgroundColor = .tertiarySystemFill
        symbol.layer.cornerRadius = 11
        symbol.layer.cornerCurve = .continuous
        amount.font = .amount(16, .callout, weight: .medium)
        amount.adjustsFontForContentSizeCategory = true
        amount.setContentCompressionResistancePriority(.required, for: .horizontal)
        amount.setContentHuggingPriority(.required, for: .horizontal)
        thumb.contentMode = .scaleAspectFill
        thumb.clipsToBounds = true
        thumb.layer.cornerRadius = 10
        thumb.layer.cornerCurve = .continuous
        thumb.backgroundColor = .tertiarySystemFill
        check.configuration?.contentInsets = .zero
        check.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 21, weight: .regular)
        check.addAction(touchAction(.selection) { [weak self] _ in self?.toggle?() }, for: .touchUpInside)
        let labels = UIStackView(arrangedSubviews: [title, detail])
        labels.axis = .vertical
        labels.spacing = 2
        let row = UIStackView(arrangedSubviews: [symbol, labels, amount, thumb, check])
        row.alignment = .center
        row.spacing = 12
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            symbol.widthAnchor.constraint(equalToConstant: 36), symbol.heightAnchor.constraint(equalToConstant: 36),
            thumb.widthAnchor.constraint(equalToConstant: 42), thumb.heightAnchor.constraint(equalToConstant: 42),
            check.widthAnchor.constraint(equalToConstant: 44), check.heightAnchor.constraint(equalToConstant: 44),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14), row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 10), row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -10),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 60)
        ])
    }
    required init?(coder: NSCoder) { nil }

    /// 按天分组的列表已有日期标题，dated 传 false 时只写时刻。
    func show(_ entry: LifeEntry, dated: Bool = true) {
        let task = Life.taskKinds.contains(entry.kind), done = entry.done == true && task
        shown = entry.id
        symbol.image = icon(Life.symbol(entry.kind))
        title.attributedText = NSAttributedString(string: entry.title, attributes: done
            ? [.strikethroughStyle: NSUnderlineStyle.single.rawValue, .foregroundColor: UIColor.secondaryLabel] : [:])
        let state = entry.conflict == true ? "冲突副本" : entry.pending == true ? "待确认" : entry.done == true && !task ? "已归档" : nil
        let clock = Life.date(entry.at).formatted(date: .omitted, time: .shortened)
        let time = !dated ? clock : task || Life.isBill(entry.kind) ? Life.moment(entry.at) : Life.ago(entry.at)
        // 标题已写明的取件码、分类不再重复。
        let extra = (Life.isBill(entry.kind) ? [entry.category, entry.subcategory, entry.account] : [entry.code, entry.address, entry.category])
            .compactMap { $0?.nilIfEmpty }.filter { !entry.title.contains($0) }.prefix(2)
        let kind = Life.isBill(entry.kind) && !extra.isEmpty ? nil : Life.label(entry.kind)
        let parts = [entry.pinned == true ? "置顶" : nil, state, kind].compactMap { $0 } + extra + [time]
        detail.text = parts.joined(separator: " · ")
        detail.textColor = task && !done && entry.at < Life.millis(Date()) && ["reminder", "deadline", "subscription"].contains(entry.kind) ? .systemRed : .secondaryLabel
        amount.text = entry.cents.map { (["income", "refund"].contains(entry.kind) ? "+" : "") + Life.money($0) }
        amount.textColor = ["income", "refund"].contains(entry.kind) ? .systemGreen : .label
        amount.isHidden = entry.cents == nil
        check.isHidden = !task || toggle == nil
        check.configuration?.image = icon(done ? "checkmark.circle.fill" : "circle")
        check.configuration?.baseForegroundColor = done ? .label : .tertiaryLabel
        check.accessibilityLabel = (done ? "恢复" : "完成") + entry.title
        // 已经取过的直接用，刷新时不闪。
        thumb.image = LifeThumbs.ready(entry)
        thumb.isHidden = task || !LifeThumbs.available(entry)
        guard !thumb.isHidden, thumb.image == nil else { return }
        Task { [weak self] in
            let image = await LifeThumbs.image(entry)
            guard let self, shown == entry.id else { return }
            thumb.image = image
            thumb.isHidden = image == nil
        }
    }
}

/// 阅读页右下角的按钮，把当前内容带到对话的草稿里。
final class LifeDiscuss: UIButton {
    init(on page: UIViewController, _ content: @escaping () async throws -> (text: String, file: URL?)) {
        super.init(frame: .zero)
        configuration = .glass()
        configuration?.title = "添加到对话"
        configuration?.image = icon("plus.bubble")
        configuration?.imagePadding = 7
        configuration?.cornerStyle = .capsule
        configuration?.contentInsets = .init(top: 12, leading: 16, bottom: 12, trailing: 18)
        configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 16, weight: .semibold)
        configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
            var next = attributes
            next.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .semibold))
            return next
        }
        addAction(touchAction { [weak page] _ in
            page?.performTask { [weak page] in
                let now = try await content()
                guard let page else { return }
                try (page.view.window?.rootViewController as? RootTabs)?.discuss(now.text, file: now.file, from: page)
            }
        }, for: .touchUpInside)
        translatesAutoresizingMaskIntoConstraints = false
        page.view.addSubview(self)
        NSLayoutConstraint.activate([
            trailingAnchor.constraint(equalTo: page.view.safeAreaLayoutGuide.trailingAnchor, constant: -16),
            bottomAnchor.constraint(equalTo: page.view.safeAreaLayoutGuide.bottomAnchor, constant: -14)
        ])
    }
    required init?(coder: NSCoder) { nil }
}

/// 附件缩略图。按内容摘要缓存，滚动时不重复读取原件。
@MainActor
enum LifeThumbs {
    private static let cache = NSCache<NSString, UIImage>()
    private static var loading: [String: Task<UIImage?, Never>] = [:]

    static func available(_ entry: LifeEntry) -> Bool {
        guard let mime = entry.asset?.mime else { return false }
        return mime.hasPrefix("image/") || mime == "application/pdf"
    }

    static func ready(_ entry: LifeEntry) -> UIImage? { entry.asset.flatMap { cache.object(forKey: $0.digest as NSString) } }

    static func image(_ entry: LifeEntry) async -> UIImage? {
        guard available(entry), let id = entry.id, let asset = entry.asset else { return nil }
        if let image = cache.object(forKey: asset.digest as NSString) { return image }
        if let task = loading[asset.digest] { return await task.value }
        let task = Task { () -> UIImage? in
            guard let data = try? await Life.attachment(id) else { return nil }
            return await Task.detached(priority: .utility) {
                if asset.mime == "application/pdf" { return PagedPDF.cover(data, width: 420) }
                guard let image = UIImage(data: data) else { return nil }
                return image.preparingThumbnail(of: image.size.bounded(240_000))
            }.value
        }
        loading[asset.digest] = task
        let image = await task.value
        loading[asset.digest] = nil
        if let image { cache.setObject(image, forKey: asset.digest as NSString) }
        return image
    }

    static func clear() { cache.removeAllObjects() }
}

/// 底部短提示，可带一个操作，数秒后自行消失。
@MainActor
enum LifeToast {
    private static weak var current: UIView?

    static func show(_ message: String, in view: UIView, action: (title: String, run: () -> Void)? = nil) {
        current?.removeFromSuperview()
        let plate = UIVisualEffectView(effect: UIGlassEffect(style: .regular))
        plate.cornerConfiguration = .capsule()
        let label = lifeLabel(.subheadline, weight: .medium)
        label.text = message
        label.numberOfLines = 2
        let row = UIStackView(arrangedSubviews: [label])
        row.spacing = 12
        row.alignment = .center
        row.translatesAutoresizingMaskIntoConstraints = false
        if let action {
            let button = UIButton(configuration: .plain(), primaryAction: touchAction(title: action.title) { [weak plate] _ in
                plate?.removeFromSuperview()
                action.run()
            })
            button.configuration?.contentInsets = .init(top: 8, leading: 6, bottom: 8, trailing: 0)
            button.configuration?.baseForegroundColor = .codaBlue
            button.setContentCompressionResistancePriority(.required, for: .horizontal)
            row.addArrangedSubview(button)
        }
        plate.contentView.addSubview(row)
        plate.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(plate)
        current = plate
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: plate.contentView.leadingAnchor, constant: 20),
            row.trailingAnchor.constraint(equalTo: plate.contentView.trailingAnchor, constant: -20),
            row.topAnchor.constraint(equalTo: plate.contentView.topAnchor, constant: action == nil ? 13 : 5),
            row.bottomAnchor.constraint(equalTo: plate.contentView.bottomAnchor, constant: action == nil ? -13 : -5),
            plate.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            plate.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 24),
            plate.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -14)
        ])
        UIAccessibility.post(notification: .announcement, argument: message)
        plate.alpha = 0
        plate.transform = CGAffineTransform(translationX: 0, y: 14)
        UIView.animate(springDuration: 0.42, bounce: 0.2) { plate.alpha = 1; plate.transform = .identity }
        Task { [weak plate] in
            try? await Task.sleep(for: .seconds(action == nil ? 2.6 : 5))
            guard let plate else { return }
            UIView.animate(withDuration: 0.25) { plate.alpha = 0 } completion: { _ in plate.removeFromSuperview() }
        }
    }
}
