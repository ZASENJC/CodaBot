import UIKit

@MainActor
final class LifeBillFields {
    let stack = UIStackView()
    /// 低频项。新记一笔普通收支时由编辑器收进「更多信息」，其他情况都留在 stack。
    let extra = UIStackView()
    var brief: Bool { !transfer && original.transferPeer == nil && original.pending != true && original.conflict != true }
    private weak var editor: LifeEditor?
    private let direct: Bool
    private var original: LifeEntry
    private var selected: LifeEntry
    /// 本人点过分类、入账状态或方向后，语音不再改动它们。
    private var chosen = false
    private var steered = false
    private let status = UISegmentedControl(items: ["待确认", "确认入账"])
    private let direction = UISegmentedControl(items: ["转入", "转出", "本人互转"])
    /// 普通收支由编辑器与时间排在同一组。
    let purpose = UITextField()
    private let merchant = UITextField()
    private let counterparty = UITextField()
    private let channel = UITextField()
    private let transactionId = UITextField()
    private let account = UITextField()
    private let destination = UITextField()
    private var peer: LifeEntry?
    private var finding = false
    private let ownsBoth = UISwitch()
    private let remember = UISwitch()
    private let categoryPanel = UIStackView()
    private let writer = LifeWriter()
    private var categories: [LifeCategory] = []
    private var loading = false

    private var transfer: Bool {
        original.kind != "refund" &&
            (original.kind == "transfer" || original.counterparty != nil || original.pending == true)
    }
    private var ownAccounts: Bool { transfer && direction.selectedSegmentIndex == 2 }
    private var pendingBill: Bool { original.id != nil && original.pending == true }
    private var manualTransfer: Bool {
        original.kind == "transfer" && (original.destination != nil ||
            original.direction == nil && ["本人互转", "内部划转"].contains(original.purpose ?? ""))
    }
    private var needsPeer: Bool { pendingBill && !manualTransfer }
    private var fromIncome: Bool { (original.direction ?? original.kind) == "income" }
    private var pairing: Bool { needsPeer && ownAccounts && status.selectedSegmentIndex == 1 }
    private var kind: String? {
        if !transfer { return original.kind == "refund" ? "expense" : original.kind }
        switch direction.selectedSegmentIndex {
        case 0: return "income"
        case 1: return "expense"
        default: return nil
        }
    }
    private var canRemember: Bool {
        direct && kind != nil && original.kind != "refund" && status.selectedSegmentIndex == 1
    }
    var remembersRule: Bool { canRemember && remember.isOn }

    init(_ entry: LifeEntry, editor: LifeEditor, direct: Bool) {
        original = entry
        selected = entry
        self.editor = editor
        self.direct = direct
        for part in [stack, extra] {
            part.axis = .vertical
            part.spacing = 16
        }
        categoryPanel.axis = .vertical
        categoryPanel.spacing = 8
        load()
        transactionId.autocapitalizationType = .none
        transactionId.autocorrectionType = .no
        for field in [purpose, merchant, counterparty, channel, transactionId, account, destination] {
            field.adjustsFontForContentSizeCategory = true
        }
        purpose.placeholder = "如 午饭、打车"
        counterparty.placeholder = "转账时填写"
        status.addAction(UIAction { [weak self] _ in
            self?.steered = true
            self?.editor?.touched()
            self?.remember.isOn = false
            self?.ownsBoth.isOn = false
            self?.rebuild()
        }, for: .valueChanged)
        direction.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            steered = true
            self.editor?.touched()
            if needsPeer && ownAccounts { status.selectedSegmentIndex = 1 }
            peer = nil
            ownsBoth.isOn = false
            if !ownAccounts && ["本人互转", "内部划转"].contains(purpose.text ?? "") { purpose.text = nil }
            select(nil)
            remember.isOn = false
            rebuild()
        }, for: .valueChanged)
        for field in [account, destination] {
            field.addAction(UIAction { [weak self] _ in self?.ownsBoth.isOn = false }, for: .editingChanged)
        }
        rebuild()
        if entry.transferPeer == nil { loadCategories() }
    }

    private func load() {
        purpose.text = original.purpose
        merchant.text = original.merchant
        counterparty.text = original.counterparty
        channel.text = original.channel
        channel.isEnabled = original.transactionId == nil || (pendingBill && original.channel == nil)
        transactionId.text = original.transactionId
        account.text = original.account
        destination.text = original.destination
        steer()
    }

    private func steer() {
        status.selectedSegmentIndex = original.pending == true || original.category == "待确认" ? 0 : 1
        direction.setEnabled(!needsPeer || (direct && original.conflict != true), forSegmentAt: 2)
        if manualTransfer {
            direction.selectedSegmentIndex = 2
        } else if transfer {
            let value = original.direction ?? original.kind
            direction.selectedSegmentIndex = value == "income" ? 0 : value == "expense" ? 1 : UISegmentedControl.noSegment
        }
    }

    /// 语音说到的用新内容，没说到的保留手填的。base 是编辑器里已经合并好的类型和方向。
    func fill(_ item: LifeEntry, base: LifeEntry, last: LifeEntry?) {
        original = base
        for (field, key) in [(purpose, \LifeEntry.purpose), (merchant, \.merchant), (counterparty, \.counterparty), (account, \.account)] {
            let now = field.text?.trimmed.nilIfEmpty
            if item[keyPath: key] != nil || now == last?[keyPath: key] { field.text = item[keyPath: key] }
        }
        original.counterparty = counterparty.text?.trimmed.nilIfEmpty
        if !chosen { (selected.categoryId, selected.category, selected.subcategory) = (item.categoryId, item.category, item.subcategory) }
        peer = nil
        if !steered { steer() }
        rebuild()
    }

    /// 换类型会重建这组字段，先把手头的内容写回去。
    func keep(in entry: inout LifeEntry) {
        for (field, key) in [(purpose, \LifeEntry.purpose), (merchant, \.merchant), (counterparty, \.counterparty), (account, \.account), (channel, \.channel)] {
            entry[keyPath: key] = field.text?.trimmed.nilIfEmpty
        }
    }

    /// 本人动手选了分类。
    private func choose(_ category: LifeCategory?) {
        chosen = true
        editor?.touched()
        select(category)
    }

    private func rebuild() {
        defer { stack.groupRows(); extra.groupRows() }
        for part in [stack, extra] { part.arrangedSubviews.forEach { $0.removeFromSuperview() } }
        if let linked = original.transferPeer {
            detail("本人转出 · " + (original.account ?? ""), summary(original))
            let time = Life.date(linked.at).formatted(date: .abbreviated, time: .standard)
            detail("本人转入 · " + linked.account, [time, Life.money(linked.cents), linked.channel,
                linked.transactionId, linked.title, linked.source].compactMap { $0 }.joined(separator: " · "))
            if let body = linked.body { detail("转入原文", body) }
            return
        }
        account.isEnabled = !pairing || original.account == nil
        let rest = brief ? extra : stack
        rest.lifeField("入账状态", status)
        if transfer {
            stack.lifeField("资金方向", direction)
            if !ownAccounts { addPresets() }
        }
        if pairing {
            addPairing()
            return
        }
        if kind != nil {
            stack.addArrangedSubview(categoryPanel)
            renderCategories()
        }
        if !ownAccounts && !brief { stack.lifeField("用途", purpose) }
        let showBothAccounts = ownAccounts && !needsPeer
        rest.lifeField(showBothAccounts ? "转出账户" : "账户", account)
        if showBothAccounts { rest.lifeField("转入账户", destination) }
        if !ownAccounts {
            rest.lifeField("商户", merchant)
            if original.kind != "refund" { rest.lifeField("交易对方", counterparty) }
        }
        rest.lifeField("交易渠道", channel)
        if let transaction = original.transactionId {
            detail("交易流水号", transaction)
        } else if pendingBill && original.kind != "refund" {
            rest.lifeField("交易流水号", transactionId)
        }
        if canRemember { rest.lifeField("以后按这次的对象和用途归类", remember) }
    }

    private func detail(_ title: String, _ text: String) {
        let label = UILabel()
        label.numberOfLines = 0
        label.text = text
        label.font = .preferredFont(forTextStyle: .body)
        label.adjustsFontForContentSizeCategory = true
        (brief ? extra : stack).lifeField(title, label)
        label.accessibilityValue = text
    }

    private func summary(_ row: LifeEntry) -> String {
        let time = Life.date(row.at).formatted(date: .abbreviated, time: .standard)
        return [time, row.cents.map(Life.money), row.channel, row.transactionId, row.title, row.source]
            .compactMap { $0 }.joined(separator: " · ")
    }

    private func addPairing() {
        let current = fromIncome ? "转入" : "转出"
        let other = fromIncome ? "转出" : "转入"
        detail(current + "流水", summary(original))
        stack.lifeField("本人" + current + "账户", account)
        let choose = touchAction(title: "选择对应的" + other + "流水", image: icon("link")) { [weak self] _ in
            self?.choosePeer()
        }
        stack.addArrangedSubview(LifeFormRow(nil, UIButton(configuration: .plain(), primaryAction: choose)))
        guard let peer else { return }
        detail(other + "流水", summary(peer))
        stack.lifeField("本人" + other + "账户", destination)
        stack.lifeField("确认两个账户均属本人，将两笔流水合并为一次内部划转，不计入收支", ownsBoth)
    }

    private func choosePeer() {
        guard !finding, direct, original.conflict != true, let id = original.id else { return }
        guard original.channel != nil, original.transactionId != nil else {
            editor?.showError(ServiceError("请先补齐渠道和流水号，保存为待确认后再关联"))
            return
        }
        finding = true
        editor?.performTask { [weak self] in
            defer { self?.finding = false }
            let result = try await Life.run(LifeCommand(action: "list", transferFor: id))
            guard let self, pairing, let editor, editor.viewIfLoaded?.window != nil else { return }
            let rows = result.items.compactMap { row -> Item? in
                guard let id = row.id, row.revision != nil, row.channel != nil, row.transactionId != nil else { return nil }
                return Item(row.account ?? row.title, self.summary(row), id: id)
            }
            guard !rows.isEmpty else {
                throw ServiceError("请核对 24 小时内同额、反向的待确认流水及其渠道和流水号")
            }
            editor.choose("选择对应流水", rows: rows, selected: [peer?.id ?? ""]) { [weak self] ids in
                guard let self, let id = ids.first, let row = result.items.first(where: { $0.id == id }) else { return }
                peer = row
                destination.text = row.account
                destination.isEnabled = row.account == nil
                ownsBoth.isOn = false
                rebuild()
            }
        }
    }

    private func applyPair(to item: inout LifeEntry) throws {
        guard direct, original.conflict != true, let peer, ownsBoth.isOn else {
            throw ServiceError("请选择另一侧流水并确认两个账户均属本人")
        }
        guard item.cents == original.cents, item.at / 60_000 == original.at / 60_000,
              item.title == original.title, item.body == original.body?.nilIfEmpty, item.cycle == original.cycle,
              item.pinned == (original.pinned ?? false), (item.tags ?? []) == (original.tags ?? []),
              channel.text == original.channel, original.account == nil || account.text == original.account else {
            throw ServiceError("请先将本笔修改保存为待确认，再关联另一侧流水")
        }
        let outgoing = fromIncome ? peer : original
        let incoming = fromIncome ? original : peer
        guard let from = (fromIncome ? destination : account).text?.trimmed.nilIfEmpty,
              let to = (fromIncome ? account : destination).text?.trimmed.nilIfEmpty, from != to,
              let id = incoming.id, let revision = incoming.revision, let cents = incoming.cents,
              let incomingChannel = incoming.channel, let transaction = incoming.transactionId else {
            throw ServiceError("请核对两个不同的本人账户和两侧流水号")
        }
        item = outgoing
        item.kind = "transfer"
        item.purpose = "本人互转"
        item.direction = "expense"
        item.pending = nil
        item.category = nil
        item.categoryId = nil
        item.subcategory = nil
        item.account = from
        item.destination = to
        item.transferPeer = LifeTransferPeer(id: id, revision: revision, title: incoming.title,
            at: incoming.at, cents: cents, account: to, channel: incomingChannel, transactionId: transaction,
            source: incoming.source)
    }

    private func addPresets() {
        guard let kind else { return }
        let choices = kind == "income"
            ? [("经营回款", "income.business"), ("收到工资", "income.salary"), ("其他用途", "income.other")]
            : [("发放工资", "expense.work"), ("兼职结算", "expense.work"), ("其他用途", "expense.other")]
        let row = UIStackView()
        row.distribution = .fillEqually
        row.spacing = 6
        for (title, id) in choices {
            let action = touchAction(.selection, title: title) { [weak self] _ in
                guard let self, let root = categories.first(where: { $0.id == id }) else { return }
                purpose.text = title
                choose(root)
                renderCategories()
            }
            let button = UIButton(configuration: .bordered(), primaryAction: action)
            button.isEnabled = !categories.isEmpty
            button.titleLabel?.numberOfLines = 0
            row.addArrangedSubview(button)
        }
        stack.addArrangedSubview(row)
    }

    private func loadCategories() {
        guard !loading else { return }
        loading = true
        editor?.performTask { [weak self] in
            defer { self?.loading = false }
            let response = try await Life.run(LifeCommand(action: "categoryOptions"))
            guard let self else { return }
            categories = response.categories ?? []
            rebuild()
        }
    }

    private func select(_ category: LifeCategory?) {
        let parent = categories.first { $0.id == category?.parentId }
        selected.categoryId = category?.id
        selected.category = parent?.name ?? category?.name
        selected.subcategory = parent == nil ? nil : category?.name
    }

    func linkRefund(to expense: LifeEntry?) {
        selected.refundOf = expense?.id
        if let expense {
            selected.category = expense.category
            selected.categoryId = expense.categoryId
            selected.subcategory = expense.subcategory
        }
        renderCategories()
    }

    private func renderCategories() {
        categoryPanel.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let kind else { return }
        if selected.refundOf != nil {
            let label = UILabel()
            label.font = .preferredFont(forTextStyle: .body)
            label.adjustsFontForContentSizeCategory = true
            label.numberOfLines = 0
            label.text = ["跟随原支出", selected.category, selected.subcategory].compactMap { $0 }.joined(separator: " · ")
            categoryPanel.addArrangedSubview(label)
            return
        }
        let current = categories.first { $0.id == selected.categoryId }
        let rootId = current?.parentId ?? current?.id
        let roots = categories.filter { $0.kind == kind && $0.parentId == nil }
        let root = roots.first { $0.id == rootId || (current == nil && $0.name == selected.category) }
        if roots.isEmpty {
            let retry = touchAction(title: "加载账单分类", image: icon("arrow.clockwise")) { [weak self] _ in
                self?.loadCategories()
            }
            categoryPanel.addArrangedSubview(UIButton(primaryAction: retry))
        }
        let columns = categoryPanel.traitCollection.preferredContentSizeCategory.isAccessibilityCategory ? 2 : 5
        var row = UIStackView()
        for (index, category) in roots.enumerated() {
            if index.isMultiple(of: columns) {
                row = UIStackView()
                row.distribution = .fillEqually
                row.spacing = 8
                categoryPanel.addArrangedSubview(row)
            }
            let active = root?.id == category.id
            var style = UIButton.Configuration.filled()
            style.image = icon(Self.symbols[category.id] ?? "square.grid.2x2")
            style.imagePlacement = .top
            style.imagePadding = 7
            style.background.cornerRadius = 16
            style.contentInsets = .init(top: 11, leading: 2, bottom: 10, trailing: 2)
            style.preferredSymbolConfigurationForImage = .init(pointSize: 17, weight: .medium)
            style.baseBackgroundColor = active ? .label : .secondarySystemGroupedBackground
            style.baseForegroundColor = active ? .systemBackground : .label
            var name = AttributedString(category.name)
            name.font = UIFont.preferredFont(forTextStyle: .caption1)
            style.attributedTitle = name
            let button = UIButton(configuration: style, primaryAction: touchAction(.selection) { [weak self] _ in
                // 再点一次取消选择，回到自动归类。
                self?.choose(active ? nil : category)
                self?.renderCategories()
            })
            button.accessibilityLabel = category.name
            if active { button.accessibilityTraits.insert(.selected) }
            row.addArrangedSubview(button)
        }
        while !roots.isEmpty, row.arrangedSubviews.count < columns { row.addArrangedSubview(UIView()) }
        if let root { addChildren(root, current: current) }
        // 没有手动选分类时，用一行小字写明会怎么归类，点开可改。
        guard root == nil || (current == nil && selected.subcategory != nil) else { return }
        let saved = [selected.category, selected.subcategory].compactMap { $0 }.joined(separator: " · ")
        let options = UIButton(configuration: .plain())
        options.configuration?.title = saved.nilIfEmpty ?? "按用途和偏好自动归类"
        options.configuration?.image = icon("chevron.up.chevron.down")
        options.configuration?.imagePlacement = .trailing
        options.configuration?.imagePadding = 4
        options.configuration?.baseForegroundColor = .secondaryLabel
        options.configuration?.buttonSize = .small
        options.enableTouchMenu()
        options.menu = UIMenu(children: [("", "自动归类"), ("待分类", "待分类")].map { value, title in
            touchAction(.selection, title: title, state: selected.category == value.nilIfEmpty ? .on : .off) { [weak self] _ in
                self?.choose(nil)
                self?.selected.category = value.nilIfEmpty
                self?.renderCategories()
            }
        })
        categoryPanel.addArrangedSubview(options)
    }

    private static let symbols = [
        "expense.food": "fork.knife", "expense.transport": "car", "expense.shopping": "bag", "expense.home": "house",
        "expense.health": "cross.case", "expense.entertainment": "gamecontroller", "expense.work": "briefcase",
        "expense.subscription": "arrow.triangle.2.circlepath", "expense.other": "ellipsis", "income.salary": "banknote",
        "income.business": "storefront", "income.investment": "chart.line.uptrend.xyaxis", "income.gift": "gift", "income.other": "ellipsis"
    ]

    private func addChildren(_ root: LifeCategory, current: LifeCategory?) {
        let children = categories.filter { $0.parentId == root.id && $0.hidden != true }
        let selectedName = current?.parentId == root.id ? current?.name : selected.subcategory
        let button = UIButton(configuration: .plain())
        button.configuration?.title = selectedName ?? "不细分"
        button.configuration?.baseForegroundColor = .secondaryLabel
        button.configuration?.image = icon("chevron.up.chevron.down")
        button.configuration?.imagePlacement = .trailing
        button.configuration?.imagePadding = 4
        button.configuration?.contentInsets = .zero
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 12, weight: .medium)
        button.enableTouchMenu()
        var choices = ([root] + children).map { child in
            let title = child.id == root.id ? "不细分" : child.name
            return touchAction(.selection, title: title, state: child.id == current?.id ? .on : .off) { [weak self] _ in
                self?.choose(child)
                self?.renderCategories()
            }
        }
        choices.append(touchAction(title: "新建二级分类", image: icon("plus")) { [weak self] _ in
            self?.editor?.ask("在「\(root.name)」下新建二级分类", button: "立即创建") { [weak self] name in
                self?.editor?.performTask { [weak self] in
                    guard let self else { return }
                    let change = LifeCategoryChange(parentId: root.id, name: name)
                    let result = try await writer.run(LifeCommand(action: "saveCategory", categoryChange: change))
                    guard let child = result.categories?.first else { loadCategories(); return }
                    categories.append(child)
                    if selected.category == root.name { choose(child) }
                    renderCategories()
                }
            }
        })
        button.menu = UIMenu(children: choices)
        categoryPanel.lifeField("细分", button)
        categoryPanel.groupRows()
    }

    func apply(to item: inout LifeEntry) throws {
        if pairing {
            try applyPair(to: &item)
            return
        }
        let pending = status.selectedSegmentIndex == 0
        if transfer && !ownAccounts && kind == nil && !pending {
            throw ServiceError("请选择转入、转出或本人互转，也可以保留待确认")
        }
        item.pending = pending
        item.account = account.text?.trimmed.nilIfEmpty
        if channel.isEnabled { item.channel = channel.text?.trimmed.nilIfEmpty }
        if pendingBill && original.transactionId == nil {
            item.transactionId = transactionId.text?.trimmed.nilIfEmpty
            if item.transactionId != nil && item.channel == nil {
                throw ServiceError("补录流水号时请填写对应渠道")
            }
        }
        if needsPeer && ownAccounts { return }
        item.categoryId = selected.categoryId
        item.category = selected.category == "待确认" ? nil : selected.category
        item.subcategory = selected.subcategory
        if ownAccounts {
            item.kind = "transfer"
            item.direction = nil
            item.purpose = "本人互转"
            item.destination = destination.text?.trimmed.nilIfEmpty
            if !pending && (item.account == nil || item.destination == nil || item.account == item.destination) {
                throw ServiceError("请核对本人的转出、转入账户")
            }
            return
        }
        item.purpose = purpose.text?.trimmed.nilIfEmpty
        item.merchant = merchant.text?.trimmed.nilIfEmpty
        item.counterparty = counterparty.text?.trimmed.nilIfEmpty
        if transfer, let kind {
            item.direction = kind
            if !pending || (pendingBill && item.kind != "transfer") { item.kind = kind }
            item.destination = nil
        } else if item.counterparty != nil && ["income", "expense"].contains(item.kind) {
            item.direction = item.kind
        }
        if remembersRule && (item.categoryId == nil || item.purpose == nil ||
            (item.merchant == nil && item.counterparty == nil)) {
            throw ServiceError("记住规则需要明确的商户或对方、用途和分类")
        }
    }

    func configure(_ command: inout LifeCommand) {
        guard command.action == "save", command.items?.first?.pending != true else { return }
        command.confirmed = true
        if remembersRule { command.remember = true }
    }
}
