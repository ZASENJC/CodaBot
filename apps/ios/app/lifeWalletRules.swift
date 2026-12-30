import UIKit

private let walletFields = [
    ("direction", "收支方向"), ("kind", "账单类型"), ("account", "账户"),
    ("category", "一级分类名称"), ("subcategory", "二级分类名称"), ("categoryId", "指定分类（标识）"),
    ("counterparty", "交易对方"), ("merchant", "商户"), ("purpose", "用途"),
    ("tag", "标签"), ("channel", "渠道"), ("cents", "金额"), ("at", "交易时间")
]

extension LifeWalletCondition {
    var fieldTitle: String { walletFields.first { $0.0 == field }?.1 ?? field }

    func description(in categories: [LifeCategory]) -> String {
        if field == "cents" {
            return [min.map { "至少 " + Life.money($0) }, max.map { "至多 " + Life.money($0) }]
                .compactMap { $0 }.joined(separator: " · ")
        }
        if field == "at" {
            let start = min.map { Life.date($0).formatted() + " 起（含）" }
            let end = max.map { Life.date($0).formatted() + " 前（不含）" }
            return [start, end].compactMap { $0 }.joined(separator: "\n")
        }
        guard let value else { return "" }
        let name: String
        switch field {
        case "categoryId": name = Life.categoryName(value, in: categories) ?? value
        case "direction", "kind": name = Life.label(value)
        default: name = value
        }
        return (op == "eq" ? "等于 " : "包含 ") + name
    }
}

extension UIViewController {
    func walletDate(_ title: String, date: Date, select: @escaping (Date) -> Void) {
        let page = UIViewController()
        page.title = title
        page.view.backgroundColor = .systemBackground
        let picker = UIDatePicker()
        picker.datePickerMode = .date
        picker.preferredDatePickerStyle = .wheels
        picker.minimumDate = Life.date(0)
        picker.maximumDate = Life.date(4_102_444_800_000 - 1)
        picker.date = date
        picker.accessibilityLabel = title
        picker.translatesAutoresizingMaskIntoConstraints = false
        page.view.addSubview(picker)
        let area = page.view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            picker.leadingAnchor.constraint(equalTo: area.leadingAnchor),
            picker.trailingAnchor.constraint(equalTo: area.trailingAnchor),
            picker.centerYAnchor.constraint(equalTo: area.centerYAnchor)
        ])
        page.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: touchAction { [weak page] _ in
            let day = Calendar.current.startOfDay(for: picker.date)
            page?.dismiss(animated: true) { select(day) }
        })
        sheet(page, medium: true)
    }

    func walletMode(_ mode: String, change: @escaping (String) -> Void) {
        let rows = [Item("全部满足", id: "all"), Item("任一满足", id: "any")]
        choose("匹配方式", rows: rows, selected: [mode]) { values in
            if let selected = values.first { change(selected) }
        }
    }
}

final class LifeWalletGroupEditor: ListPage {
    private var group: LifeWalletGroup
    private let categories: [LifeCategory]
    private let existing: Bool
    private let apply: (LifeWalletGroup?) -> Void

    init(_ group: LifeWalletGroup?, excluding: Bool, categories: [LifeCategory], apply: @escaping (LifeWalletGroup?) -> Void) {
        existing = group != nil
        self.group = group ?? LifeWalletGroup(mode: "all", conditions: [])
        self.categories = categories
        self.apply = apply
        super.init(excluding ? "排除条件组" : "包含条件组")
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: touchAction { [weak self] _ in
            guard let self else { return }
            apply(self.group)
            dismiss(animated: true)
        })
        rebuild()
    }
    required init?(coder: NSCoder) { nil }

    private func rebuild() {
        navigationItem.rightBarButtonItem?.isEnabled = !group.conditions.isEmpty
        let mode = Item("组内匹配", group.mode == "all" ? "全部满足" : "任一满足") { [weak self] in
            guard let self else { return }
            walletMode(group.mode) { [weak self] mode in
                self?.group.mode = mode
                self?.rebuild()
            }
        }
        var conditions = group.conditions.enumerated().map { index, condition in
            Item(condition.fieldTitle, condition.description(in: categories)) { [weak self] in self?.edit(index) }
        }
        conditions.append(Item("添加条件", symbol: "plus") { [weak self] in self?.edit(nil) })
        sections = [Section("", [mode]), Section("条件", conditions)]
        if existing {
            sections.append(Section("", [Item("移除条件组", symbol: "trash") { [weak self] in
                self?.confirm("移除整组条件？", button: "移除", destructive: true) { [weak self] in
                    self?.apply(nil)
                    self?.dismiss(animated: true)
                }
            }]))
        }
    }

    private func edit(_ index: Int?) {
        let value = index.map { group.conditions[$0] }
        sheet(LifeWalletConditionEditor(value, categories: categories) { [weak self] updated in
            guard let self else { return }
            if let index {
                if let updated { group.conditions[index] = updated }
                else { group.conditions.remove(at: index) }
            } else if let updated { group.conditions.append(updated) }
            rebuild()
        })
    }
}

private final class LifeWalletConditionEditor: ListPage {
    private var condition: LifeWalletCondition
    private let categories: [LifeCategory]
    private let existing: Bool
    private let apply: (LifeWalletCondition?) -> Void

    init(_ condition: LifeWalletCondition?, categories: [LifeCategory], apply: @escaping (LifeWalletCondition?) -> Void) {
        self.condition = condition ?? LifeWalletCondition(field: "direction", op: "eq")
        self.categories = categories
        self.existing = condition != nil
        self.apply = apply
        super.init("钱包条件")
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: touchAction { [weak self] _ in
            guard let self else { return }
            let value = self.condition
            if let low = value.min, let high = value.max, low > high || (value.field == "at" && low == high) {
                showError(ServiceError("请核对区间的起止值"))
                return
            }
            apply(value)
            dismiss(animated: true)
        })
        rebuild()
    }
    required init?(coder: NSCoder) { nil }

    private func rebuild() {
        let range = condition.field == "at" || condition.field == "cents"
        navigationItem.rightBarButtonItem?.isEnabled = range ? condition.min != nil || condition.max != nil : condition.value != nil
        let field = Item("字段", condition.fieldTitle) { [weak self] in
            guard let self else { return }
            choose("选择字段", rows: walletFields.map { Item($0.1, id: $0.0) }, selected: [condition.field]) { [weak self] ids in
                guard let self, let key = ids.first, key != condition.field else { return }
                condition = LifeWalletCondition(field: key, op: key == "cents" || key == "at" ? "range" : "eq")
                rebuild()
            }
        }
        var rows = [field]
        if range {
            rows.append(bound(lower: true))
            rows.append(bound(lower: false))
        } else {
            rows.append(Item("匹配方式", condition.op == "eq" ? "等于" : "包含") { [weak self] in
                guard let self else { return }
                let options = [Item("等于", id: "eq"), Item("包含", id: "contains")]
                choose("匹配方式", rows: options, selected: [condition.op]) { [weak self] values in
                    guard let op = values.first else { return }
                    self?.condition.op = op
                    self?.rebuild()
                }
            })
            rows.append(Item("匹配值", condition.description(in: categories)) { [weak self] in self?.pickValue() })
        }
        sections = [Section("", rows)]
        if existing {
            sections.append(Section("", [Item("移除条件", symbol: "trash") { [weak self] in
                self?.apply(nil)
                self?.dismiss(animated: true)
            }]))
        }
    }

    private func pickValue() {
        let key = condition.field
        var rows: [Item] = []
        if key == "kind" || key == "direction" {
            rows = Life.kinds.filter { Life.isBill($0.0) }.map { Item($0.1, id: $0.0) }
        } else if ["categoryId", "category", "subcategory"].contains(key) {
            let options = categories.filter {
                $0.hidden != true && (key == "categoryId" || ($0.parentId == nil) == (key == "category"))
            }
            if key == "categoryId" {
                rows = options.map { category in
                    Item(Life.categoryName(category.id, in: categories) ?? category.name, id: category.id)
                }
            } else {
                var names = Set<String>()
                rows = options.compactMap { category in
                    guard names.insert(category.name).inserted else { return nil }
                    return Item(category.name, id: category.name)
                }
            }
        }
        guard !rows.isEmpty else { typeValue(); return }
        rows.append(Item("输入匹配值", symbol: "pencil", id: ""))
        choose(condition.fieldTitle, rows: rows, selected: condition.value.map { [$0] } ?? []) { [weak self] ids in
            guard let self, let value = ids.first else { return }
            if value.isEmpty { typeValue(); return }
            condition.value = value
            rebuild()
        }
    }

    private func typeValue() {
        ask(condition.fieldTitle, value: condition.value ?? "") { [weak self] value in
            self?.condition.value = value
            self?.rebuild()
        }
    }

    private func bound(lower: Bool) -> Item {
        let date = condition.field == "at"
        let title = date ? (lower ? "起始日（含）" : "截止日（含）") : (lower ? "最低金额（元）" : "最高金额（元）")
        let value = lower ? condition.min : condition.max
        let detail = value.map { amount in
            guard date else { return Life.money(amount) }
            let instant = Life.date(amount)
            if Calendar.current.startOfDay(for: instant) == instant {
                return Life.date(lower ? amount : amount - 1).formatted(date: .abbreviated, time: .omitted)
            }
            return instant.formatted() + (lower ? " 起" : " 前")
        }
        return Item(title, detail ?? "不限") { [weak self] in
            guard let self else { return }
            let update: (Int?) -> Void = { [weak self] next in
                if lower { self?.condition.min = next } else { self?.condition.max = next }
                self?.rebuild()
            }
            let edit = { [weak self] in
                guard let self else { return }
                if date {
                    let current = value.map { Life.date(lower ? $0 : $0 - 1) } ?? Date()
                    walletDate(title, date: current) { day in
                        guard let interval = Calendar.current.dateInterval(of: .day, for: day) else { return }
                        update(Life.millis(lower ? interval.start : interval.end))
                    }
                } else {
                    let amount = value.map { NSDecimalNumber(decimal: Decimal($0) / 100).stringValue } ?? ""
                    ask(title, value: amount) { [weak self] text in
                        do { update(try Life.cents(text)) }
                        catch { self?.showError(error) }
                    }
                }
            }
            guard value != nil else { edit(); return }
            choose(title, rows: [Item("修改", id: "edit"), Item("不限", id: "clear")]) { ids in
                if ids.first == "edit" { edit() } else { update(nil) }
            }
        }
    }
}
