import UIKit

extension UIStackView {
    func lifeField(_ title: String, _ control: UIView) {
        let label = UILabel()
        label.text = title
        label.textColor = .secondaryLabel
        label.font = .preferredFont(forTextStyle: .footnote)
        label.adjustsFontForContentSizeCategory = true
        label.numberOfLines = 0
        label.isAccessibilityElement = false
        control.accessibilityLabel = title
        addArrangedSubview(label)
        setCustomSpacing(4, after: label)
        addArrangedSubview(control)
    }
}

@MainActor
final class LifeBillFields {
    let stack = UIStackView()
    private weak var editor: LifeEditor?
    private let direct: Bool
    private let original: LifeEntry
    private var selected: LifeEntry
    private let status = UISegmentedControl(items: ["待确认", "确认入账"])
    private let direction = UISegmentedControl(items: ["转入", "转出", "本人互转"])
    private let purpose = UITextField()
    private let merchant = UITextField()
    private let counterparty = UITextField()
    private let channel = UITextField()
    private let account = UITextField()
    private let destination = UITextField()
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
        stack.axis = .vertical
        stack.spacing = 12
        categoryPanel.axis = .vertical
        categoryPanel.spacing = 8
        purpose.text = entry.purpose
        merchant.text = entry.merchant
        counterparty.text = entry.counterparty
        channel.text = entry.channel
        channel.isEnabled = entry.transactionId == nil
        account.text = entry.account
        destination.text = entry.destination
        for field in [purpose, merchant, counterparty, channel, account, destination] {
            field.borderStyle = .roundedRect
            field.font = .preferredFont(forTextStyle: .body)
            field.adjustsFontForContentSizeCategory = true
        }
        status.selectedSegmentIndex = entry.pending == true || entry.category == "待确认" ? 0 : 1
        if entry.kind == "transfer" && (entry.destination != nil || entry.purpose == "本人互转" || entry.purpose == "内部划转") {
            direction.selectedSegmentIndex = 2
        } else if transfer {
            let value = entry.direction ?? entry.kind
            direction.selectedSegmentIndex = value == "income" ? 0 : value == "expense" ? 1 : UISegmentedControl.noSegment
        }
        status.addAction(UIAction { [weak self] _ in
            self?.remember.isOn = false
            self?.rebuild()
        }, for: .valueChanged)
        direction.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            if !ownAccounts && ["本人互转", "内部划转"].contains(purpose.text ?? "") { purpose.text = nil }
            select(nil)
            remember.isOn = false
            rebuild()
        }, for: .valueChanged)
        rebuild()
        loadCategories()
    }

    private func rebuild() {
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        stack.lifeField("入账状态", status)
        if transfer {
            stack.lifeField("资金方向", direction)
            if !ownAccounts { addPresets() }
        }
        if !ownAccounts { stack.lifeField("用途或商品", purpose) }
        if kind != nil {
            stack.addArrangedSubview(categoryPanel)
            renderCategories()
        }
        stack.lifeField(ownAccounts ? "转出账户" : "账户", account)
        if ownAccounts { stack.lifeField("转入账户", destination) }
        if !ownAccounts {
            stack.lifeField("商户", merchant)
            if original.kind != "refund" { stack.lifeField("交易对方（转账时填写）", counterparty) }
        }
        stack.lifeField("交易渠道", channel)
        if let transaction = original.transactionId {
            let label = UILabel()
            label.numberOfLines = 0
            label.text = transaction
            label.font = .preferredFont(forTextStyle: .body)
            label.adjustsFontForContentSizeCategory = true
            stack.lifeField("交易流水号", label)
            label.accessibilityValue = transaction
        }
        if canRemember { stack.lifeField("记住本次对象、方向和用途的分类规则", remember) }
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
                select(root)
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

    private func renderCategories() {
        categoryPanel.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let kind else { return }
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
        var row = UIStackView()
        for (index, category) in roots.enumerated() {
            if index.isMultiple(of: 3) {
                row = UIStackView()
                row.distribution = .fillEqually
                row.spacing = 8
                categoryPanel.addArrangedSubview(row)
            }
            let active = root?.id == category.id
            let action = touchAction(.selection, title: category.name) { [weak self] _ in
                guard let self, !active else { return }
                select(category)
                renderCategories()
            }
            let button = UIButton(configuration: active ? .filled() : .tinted(), primaryAction: action)
            button.titleLabel?.numberOfLines = 0
            if active { button.accessibilityTraits.insert(.selected) }
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
            row.addArrangedSubview(button)
        }
        if roots.count % 3 == 2 { row.addArrangedSubview(UIView()) }
        if let root { addChildren(root, current: current) }
        if root == nil || (current == nil && selected.subcategory != nil) {
            let label = UILabel()
            label.numberOfLines = 0
            label.font = .preferredFont(forTextStyle: .footnote)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .secondaryLabel
            let saved = [selected.category, selected.subcategory].compactMap { $0 }.joined(separator: " · ")
            label.text = saved.nilIfEmpty ?? "按用途和偏好自动归类"
            categoryPanel.addArrangedSubview(label)
        }
        let options = UIButton(configuration: .plain())
        options.setTitle("自动归类或待分类", for: .normal)
        options.enableTouchMenu()
        options.menu = UIMenu(children: [("", "自动归类"), ("待分类", "待分类")].map { value, title in
            touchAction(.selection, title: title, state: selected.category == value.nilIfEmpty ? .on : .off) { [weak self] _ in
                self?.select(nil)
                self?.selected.category = value.nilIfEmpty
                self?.renderCategories()
            }
        })
        categoryPanel.addArrangedSubview(options)
    }

    private func addChildren(_ root: LifeCategory, current: LifeCategory?) {
        let children = categories.filter { $0.parentId == root.id && $0.hidden != true }
        let selectedName = current?.parentId == root.id ? current?.name : selected.subcategory
        let button = UIButton(configuration: .bordered())
        button.setTitle(selectedName ?? "只用一级分类", for: .normal)
        button.enableTouchMenu()
        var choices = ([root] + children).map { child in
            let title = child.id == root.id ? "只用一级分类" : child.name
            return touchAction(.selection, title: title, state: child.id == current?.id ? .on : .off) { [weak self] _ in
                self?.select(child)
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
                    if selected.category == root.name { select(child) }
                    renderCategories()
                }
            }
        })
        button.menu = UIMenu(children: choices)
        categoryPanel.lifeField("二级分类", button)
    }

    func apply(to item: inout LifeEntry) throws {
        let pending = status.selectedSegmentIndex == 0
        if transfer && !ownAccounts && kind == nil && !pending {
            throw ServiceError("请选择转入、转出或本人互转，也可以保留待确认")
        }
        item.pending = pending
        item.account = account.text?.trimmed.nilIfEmpty
        item.channel = channel.text?.trimmed.nilIfEmpty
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
            if !pending { item.kind = kind }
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
