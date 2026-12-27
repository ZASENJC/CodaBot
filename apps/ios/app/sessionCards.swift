import UIKit

enum SessionDestination: Equatable {
    /// 本机会话，参数是手机上的会话文件。
    case conversation(String)
    /// 远端会话，参数是主工作机上的会话文件。
    case remote(String)
    case create
    case settings
}

/// 浮层和宽屏左栏共用一套卡片。头像、加载取消与重试沿用通用列表。
final class SessionCards: ListPage {
    private var times: [String: String] = [:]
    private var remoteRows = Set<String>()
    private var offlineRows = Set<String>()
    /// 多选时可以勾选的会话。默认 Coda 不能删除，电脑没连上时它的会话暂时删不了，都不在内。
    private var removable: [String: Record] = [:]
    private var picks = Set<String>()
    /// 多选中点卡片只勾选，不打开会话。
    private(set) var picking = false
    /// 进入或退出多选、勾选变化、列表刷新后调用。
    var picksChanged: (() -> Void)?
    /// 勾选的会话，按列表顺序。刷新或切换筛选后已不在列表里的不算。
    var picked: [Record] {
        sections.flatMap(\.items).compactMap { picks.contains($0.id) ? removable[$0.id] : nil }
    }
    var allPicked: Bool { picked.count == removable.count }
    var canPick: Bool { !removable.isEmpty }
    /// 会话所在执行端的接口，电脑未连接时抛出。
    var service: ((Record) throws -> API)?
    /// 远端会话的头像从主工作机读取。
    var remotePortraits: BotPortraits?
    var choose: ((SessionDestination) -> Void)?
    private static let kernelNames = ["codex": "Codex", "codexCoda": "Codex · Coda 模型", "agy": "Antigravity"]

    init() { super.init("会话", style: .plain) }
    required init?(coder: NSCoder) { nil }

    override var sections: [Section] { didSet { picksChanged?() } }

    func setPicking(_ on: Bool) {
        picking = on
        picks.removeAll()
        refreshRows()
        picksChanged?()
    }

    func pickAll() {
        picks = Set(removable.keys)
        refreshRows()
        picksChanged?()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.backgroundColor = .clear
        tableView.separatorStyle = .none
        tableView.contentInsetAdjustmentBehavior = .never
        tableView.sectionHeaderTopPadding = 0
        tableView.estimatedRowHeight = 96
        tableView.showsVerticalScrollIndicator = false
    }

    /// 本机与远端合并后的会话，行标识为「执行端:会话标识」。远端卡片写明电脑名和外部内核，
    /// 电脑离线时置灰并提示可改到本机继续。
    func entries(_ sessions: [Record], current: String, computer: String) -> [Section] {
        times.removeAll(keepingCapacity: true)
        remoteRows.removeAll(keepingCapacity: true)
        offlineRows.removeAll(keepingCapacity: true)
        removable.removeAll(keepingCapacity: true)
        let items = sessions.compactMap { bot -> Item? in
            guard let file = bot.text("file").nilIfEmpty, let key = bot.text("key").nilIfEmpty else { return nil }
            let remote = bot.text("side") == "remote"
            let id = (remote ? "remote:" : "local:") + key
            let members = bot["members"] as? [String]
            let avatar = members == nil ? bot.text("avatar", "codaAvatar") : "person.2.fill"
            let preview = bot.text("preview").trimmed.nilIfEmpty ?? members.map { "群聊 · \($0.count) 位成员" }
                ?? bot.object("intro").text("greeting")
            var detail = preview
            if remote {
                remoteRows.insert(id)
                let place: String
                if bot.flag("offline") {
                    offlineRows.insert(id)
                    place = "离线"
                } else {
                    place = [computer, Self.kernelNames[bot.text("kernel")]].compactMap { $0 }.joined(separator: " · ")
                }
                detail = preview.isEmpty ? place : place + "\n" + preview
            }
            if !bot.flag("isDefault"), !offlineRows.contains(id), (try? service?(bot)) != nil { removable[id] = bot }
            times[id] = bot.flag("running") ? "回复中" : Self.time(bot.text("modified"))
            let destination: SessionDestination = remote ? .remote(file) : .conversation(file)
            return Item(bot.text("name", "Coda"), detail, symbol: avatar, id: id,
                        accessory: id == current ? .checkmark : UITableViewCell.AccessoryType.none) { [weak self] in
                self?.choose?(destination)
            }
        }
        return [Section("", items)]
    }

    private static func time(_ value: String) -> String? {
        guard let date = (try? Date(value, strategy: .iso8601.time(includingFractionalSeconds: true)))
                ?? (try? Date(value, strategy: .iso8601)), date.timeIntervalSince1970 > 0 else { return nil }
        if Calendar.current.isDateInToday(date) { return date.formatted(date: .omitted, time: .shortened) }
        if Calendar.current.isDateInYesterday(date) { return "昨天" }
        return date.formatted(.dateTime.month().day())
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        let row = sections[indexPath.section].items[indexPath.row]
        // 多选时的高亮与勾表示已勾选，不再标记当前会话。
        let locked = picking && removable[row.id] == nil
        let selected = picking ? picks.contains(row.id) && !locked : row.accessory == .checkmark
        let large = traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        let narrow = tableView.bounds.width < 300
        let size: CGFloat = narrow ? 38 : 46
        var background = UIBackgroundConfiguration.clear()
        background.cornerRadius = 22
        background.backgroundInsets = .init(top: 5, leading: 0, bottom: 5, trailing: 0)
        background.backgroundColor = selected ? UIColor.systemBlue.withAlphaComponent(0.14) : .secondarySystemGroupedBackground
        cell.backgroundConfiguration = background
        cell.tintColor = .systemBlue
        cell.accessoryType = .none
        cell.contentView.alpha = locked ? 0.4 : 1
        if var content = cell.contentConfiguration as? UIListContentConfiguration {
            content.directionalLayoutMargins = .init(top: 20, leading: narrow ? 12 : 16, bottom: 20, trailing: 10)
            content.imageToTextPadding = narrow ? 10 : 13
            content.textToSecondaryTextVerticalPadding = 5
            content.imageProperties.maximumSize = CGSize(width: size, height: size)
            content.imageProperties.reservedLayoutSize = CGSize(width: size, height: size)
            content.imageProperties.cornerRadius = size / 2
            content.textProperties.font = .preferredFont(forTextStyle: .headline)
            content.textProperties.numberOfLines = large ? 0 : 1
            content.secondaryTextProperties.font = .preferredFont(forTextStyle: .subheadline)
            content.secondaryTextProperties.numberOfLines = large ? 3 : 2
            if offlineRows.contains(row.id) { content.textProperties.color = .secondaryLabel }
            if remoteRows.contains(row.id), let name = row.symbol, name.hasPrefix("assets/"), let remote = remotePortraits {
                let id = row.id
                let image = remote.image(name) { [weak self, weak cell] image in
                    guard let self, let cell, let path = tableView.indexPath(for: cell),
                          sections.indices.contains(path.section), sections[path.section].items.indices.contains(path.row),
                          sections[path.section].items[path.row].id == id,
                          var current = cell.contentConfiguration as? UIListContentConfiguration else { return }
                    current.image = image
                    cell.contentConfiguration = current
                }
                content.image = image ?? ClientProduct.bot.logo
            }
            cell.contentConfiguration = content
        }
        let time = times[row.id]
        let info = UIStackView()
        info.axis = .vertical
        info.alignment = .trailing
        info.spacing = 8
        if let time, !large, !narrow {
            let label = UILabel()
            label.font = .preferredFont(forTextStyle: .caption1)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .secondaryLabel
            label.text = time
            info.addArrangedSubview(label)
        }
        if selected || (picking && !locked) {
            let check = UIImageView(image: icon(selected ? "checkmark.circle.fill" : "circle"))
            check.tintColor = selected ? .systemBlue : .tertiaryLabel
            info.addArrangedSubview(check)
        }
        info.alpha = cell.contentView.alpha
        info.frame.size = info.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        cell.accessoryView = info.arrangedSubviews.isEmpty ? nil : info
        cell.accessibilityLabel = [row.title, row.detail.nilIfEmpty, time].compactMap { $0 }.joined(separator: "，")
        cell.accessibilityTraits = selected ? [.button, .selected] : locked ? [.button, .notEnabled] : .button
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        guard picking else { return super.tableView(tableView, didSelectRowAt: indexPath) }
        tableView.deselectRow(at: indexPath, animated: true)
        let id = sections[indexPath.section].items[indexPath.row].id
        guard removable[id] != nil else { return }
        TouchFeedback.play(.selection)
        if picks.remove(id) == nil { picks.insert(id) }
        tableView.reconfigureRows(at: [indexPath])
        picksChanged?()
    }
}

final class SessionPanel: UIViewController {
    let cards = SessionCards()
    private let column: Bool
    private let location: String
    private let scope: String?
    private let blur = UIVisualEffectView()
    private let content = UIView()
    private let shade = CAGradientLayer()
    private let heading = UILabel()
    private lazy var pick = headerButton { [weak self] in
        guard let self else { return }
        cards.setPicking(!cards.picking)
    }
    private lazy var all = footerButton("全选", symbol: "checklist") { [weak self] in self?.cards.pickAll() }
    private lazy var remove = footerButton("删除", symbol: "trash", color: .systemRed) { [weak self] in self?.removePicked() }
    /// 浏览时的副标题、收起、新建和设置，多选时让位给全选和删除。
    private var browseViews: [UIView] = []
    var perform: ((SessionDestination) -> Void)?
    /// 多选删除成功的会话。
    var removed: (([Record]) -> Void)?
    /// 「全部 · 本机 · 远端」筛选变化。未绑定主工作机时不显示筛选。
    var scopeChanged: ((String) -> Void)?
    static let scopes = [("all", "全部"), ("local", "本机"), ("remote", "远端")]

    init(column: Bool, location: String, scope: String?) {
        self.column = column
        self.location = location
        self.scope = scope
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityViewIsModal = !column
        if !column {
            blur.frame = view.bounds
            blur.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(blur)
            shade.startPoint = CGPoint(x: 0, y: 0.5)
            shade.endPoint = CGPoint(x: 1, y: 0.5)
            shade.locations = [0, 0.60, 1]
            blur.contentView.layer.addSublayer(shade)
            updateShade()
            registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (page: SessionPanel, _: UITraitCollection) in
                page.updateShade()
            }
        } else { view.backgroundColor = .systemGroupedBackground }
        heading.font = UIFontMetrics(forTextStyle: column ? .title2 : .largeTitle).scaledFont(
            for: .systemFont(ofSize: column ? 22 : 30, weight: .bold), maximumPointSize: 42)
        heading.adjustsFontForContentSizeCategory = true
        heading.accessibilityTraits = .header
        heading.setContentCompressionResistancePriority(.required, for: .horizontal)
        let subtitle = UILabel()
        subtitle.text = location
        subtitle.textColor = .secondaryLabel
        subtitle.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15), maximumPointSize: 26)
        subtitle.adjustsFontForContentSizeCategory = true
        let header = UIStackView(arrangedSubviews: [heading, subtitle, pick])
        header.spacing = 12
        header.alignment = .center
        let create = footerButton("新建", symbol: "square.and.pencil", prominent: true) { [weak self] in self?.perform?(.create) }
        create.tintColor = .systemBlue
        create.accessibilityHint = "新建角色或群聊"
        let settings = footerButton("设置", symbol: "gearshape") { [weak self] in self?.perform?(.settings) }
        browseViews = [subtitle, create, settings]
        if !column {
            let close = headerButton { [weak self] in self?.close() }
            close.accessibilityLabel = "收起会话侧栏"
            close.configuration?.image = icon("xmark")
            header.addArrangedSubview(close)
            browseViews.append(close)
        }
        let footer = UIStackView(arrangedSubviews: [create, all, UIView(), settings, remove])
        footer.alignment = .center
        footer.spacing = 6
        footer.isLayoutMarginsRelativeArrangement = true
        footer.directionalLayoutMargins = .init(top: 0, leading: column ? 0 : 12, bottom: 0, trailing: column ? 0 : 12)
        content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(content)
        addChild(cards)
        var rows: [UIView] = [header]
        if let scope {
            let filter = UISegmentedControl(items: Self.scopes.map(\.1))
            filter.selectedSegmentIndex = Self.scopes.firstIndex { $0.0 == scope } ?? 0
            filter.accessibilityLabel = "会话范围"
            filter.addAction(UIAction { [weak self, weak filter] _ in
                guard let self, let filter, Self.scopes.indices.contains(filter.selectedSegmentIndex) else { return }
                TouchFeedback.play(.selection)
                scopeChanged?(Self.scopes[filter.selectedSegmentIndex].0)
            }, for: .valueChanged)
            rows.append(filter)
        }
        let stack = UIStackView(arrangedSubviews: rows + [cards.view!, footer])
        stack.axis = .vertical
        stack.spacing = column ? 8 : 16
        stack.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(stack)
        cards.didMove(toParent: self)
        let safe = view.safeAreaLayoutGuide
        let margin: CGFloat = column ? 12 : 20
        let full = content.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -margin)
        full.priority = .defaultHigh
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: margin),
            content.widthAnchor.constraint(lessThanOrEqualToConstant: 560), full,
            content.topAnchor.constraint(equalTo: safe.topAnchor, constant: column ? 12 : 18),
            content.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -12),
            stack.topAnchor.constraint(equalTo: content.topAnchor), stack.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor), stack.trailingAnchor.constraint(equalTo: content.trailingAnchor)
        ])
        for button in [create, all, settings, remove] {
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 50).isActive = true
        }
        cards.picksChanged = { [weak self] in self?.updatePicks() }
        updatePicks()
    }

    private func updatePicks() {
        let picking = cards.picking, count = cards.picked.count
        heading.text = !picking ? "会话" : count == 0 ? "选择会话" : "已选 \(count)"
        browseViews.forEach { $0.isHidden = picking }
        [all, remove].forEach { $0.isHidden = !picking }
        // 只有默认 Coda 时没有可管理的会话，不显示入口。
        pick.isHidden = !picking && !cards.canPick
        pick.configuration?.image = icon(picking ? "xmark" : "checkmark.circle")
        pick.accessibilityLabel = picking ? "退出多选" : "多选"
        all.isEnabled = !cards.allPicked
        remove.isEnabled = count > 0
    }

    /// 核对与删除期间不响应操作，也不能划走侧栏。
    private func setBusy(_ busy: Bool) {
        view.isUserInteractionEnabled = !busy
        remove.configuration?.showsActivityIndicator = busy
    }

    /// 向各自的执行端核对当前版本，列出可保留到全局的记忆与技能，确认后再删除。
    private func removePicked() {
        guard let service = cards.service else { return }
        let sessions = cards.picked
        setBusy(true)
        performTask { [weak self] in
            guard let self else { return }
            defer { setBusy(false) }
            var found: [BotRemoval] = []
            do {
                for side in ["local", "remote"] {
                    let group = sessions.filter { $0.text("side") == side }
                    // 分批核对，会话多时请求地址不会超长。
                    for start in stride(from: 0, to: group.count, by: 40) {
                        let part = Array(group[start..<min(start + 40, group.count)])
                        let batch = try await BotRemoval.prepare(part, api: service(part[0]), named: sessions.count > 1)
                        found += batch
                    }
                }
            } catch {
                cards.reload()
                throw ServiceError(reason(error))
            }
            let removals = found, rows = found.flatMap(\.keepable)
            if rows.isEmpty {
                confirmRemoval(removals, keep: [])
            } else {
                choose("保留到全局的记忆与技能", rows: rows, multiple: true, selected: rows.map(\.id)) { [weak self] keep in
                    self?.confirmRemoval(removals, keep: keep)
                }
            }
        }
    }

    private func confirmRemoval(_ removals: [BotRemoval], keep: [String]) {
        guard !removals.isEmpty else { return }
        let text = BotRemoval.summary(removals, keep: keep.count)
        confirm(text.title, text.detail, button: "删除", destructive: true) { [weak self] in
            self?.removeAll(removals, keep: keep)
        }
    }

    /// 逐个删除。被执行端拒绝的留在勾选里，全部处理完再说明原因。
    private func removeAll(_ removals: [BotRemoval], keep: [String]) {
        setBusy(true)
        performTask { [weak self] in
            guard let self else { return }
            defer { setBusy(false) }
            var done: [Record] = [], failure: Error?
            for removal in removals {
                do {
                    try await removal.run(keep: keep)
                    done.append(removal.bot)
                } catch {
                    failure = error
                    // 连接中断时剩下的也删不了，不逐个等到超时。
                    if [0, 502, 503, 504].contains((error as? ServiceError)?.status ?? 0) { break }
                }
            }
            if !done.isEmpty { removed?(done) }
            guard let failure else {
                TouchFeedback.play(.success, from: self)
                cards.setPicking(false)
                return
            }
            cards.reload()
            let text = reason(failure)
            throw ServiceError(removals.count == 1 ? text : "\(removals.count - done.count) 项未删除：\(text)")
        }
    }

    /// 换了连接时旧请求按取消处理，通用提示不显示取消，这里写明原因。
    private func reason(_ error: Error) -> String {
        if error is CancellationError { return "连接有变化，请重新核对后删除" }
        if (error as? ServiceError)?.status == 400 { return "会话列表有变化，请重新核对后删除" }
        return error.localizedDescription
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if !column { shade.frame = blur.contentView.bounds }
    }

    private func updateShade() {
        let dark = traitCollection.userInterfaceStyle == .dark
        let tone: UIColor = dark ? .black : .white
        let values: [CGFloat] = dark ? [0.10, 0.88, 0.94] : [0.1, 0.62, 0.8]
        shade.colors = values.map { tone.withAlphaComponent($0).cgColor }
    }

    private func headerButton(action: @escaping () -> Void) -> UIButton {
        let button = UIButton(configuration: .glass(), primaryAction: touchAction { _ in action() })
        button.configuration?.cornerStyle = .capsule
        button.widthAnchor.constraint(equalToConstant: 44).isActive = true
        button.heightAnchor.constraint(equalToConstant: 44).isActive = true
        return button
    }

    private func footerButton(_ title: String, symbol: String, prominent: Bool = false, color: UIColor = .label,
                              action: @escaping () -> Void) -> UIButton {
        var style: UIButton.Configuration = prominent ? .prominentGlass() : .glass()
        style.baseForegroundColor = prominent ? .white : color
        style.preferredSymbolConfigurationForImage = .init(pointSize: 19, weight: .medium)
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { value in
            var result = value
            result.font = UIFontMetrics(forTextStyle: .headline).scaledFont(
                for: .systemFont(ofSize: 17, weight: .semibold), maximumPointSize: 22)
            return result
        }
        style.cornerStyle = .capsule
        style.image = icon(symbol)
        style.imagePadding = 7
        style.title = title
        style.contentInsets = .init(top: 10, leading: column ? 10 : 23, bottom: 10, trailing: column ? 10 : 23)
        return UIButton(configuration: style, primaryAction: touchAction { _ in action() })
    }

    func reveal(_ visible: Bool, offset: CGFloat = 0) {
        blur.effect = visible ? UIBlurEffect(style: .systemMaterial) : nil
        blur.contentView.alpha = visible ? 1 : 0
        content.alpha = visible ? 1 : 0
        content.transform = visible || UIAccessibility.isReduceMotionEnabled ? .identity :
            CGAffineTransform(translationX: offset, y: 0)
    }

    @objc func close() {
        guard !column, !isBeingDismissed else { return }
        dismiss(animated: true)
    }

    override func accessibilityPerformEscape() -> Bool {
        if cards.picking {
            if view.isUserInteractionEnabled { cards.setPicking(false) }
            return true
        }
        guard !column else { return false }
        close()
        return true
    }
}
