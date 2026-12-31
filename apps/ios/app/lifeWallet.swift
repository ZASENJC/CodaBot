import UIKit

extension Life {
    static func wallets() async throws -> [LifeWallet] {
        var wallets: [LifeWallet] = []
        var ids = Set<String>()
        while true {
            let result = try await run(LifeCommand(action: "walletList", offset: wallets.count, limit: 200))
            try Task.checkCancellation()
            let page = result.wallets ?? []
            for wallet in page {
                guard let id = wallet.id, wallet.revision != nil, ids.insert(id).inserted else {
                    throw ServiceError("子钱包已变化，请刷新")
                }
                wallets.append(wallet)
            }
            if wallets.count == result.total { return wallets }
            guard !page.isEmpty, wallets.count < result.total else { throw ServiceError("请重新加载子钱包") }
        }
    }

    static func refundExpense(_ id: String) async throws -> LifeEntry {
        let result = try await run(LifeCommand(action: "list", kind: "expense", query: id))
        guard let item = result.items.first(where: { $0.id == id }) else { throw ServiceError("原支出暂不可用") }
        return item
    }

    static func walletTotals(_ result: LifeResult, _ summary: LifeWalletSummary) -> String {
        "收入 \(money(result.income)) · 净支出 \(money(result.expense))\n净收支 \(money(summary.net))"
    }

    static func walletRow(_ entry: LifeEntry, action: (() -> Void)? = nil) -> Item {
        let title = entry.title + (entry.cents.map { "    " + money($0) } ?? "")
        let time = date(entry.at).formatted(date: .abbreviated, time: .shortened)
        let info = [label(entry.kind), entry.category, entry.subcategory, entry.account, entry.counterparty,
                    entry.purpose, time].compactMap { $0 }.joined(separator: " · ")
        return Item(title, info, id: entry.id ?? "", action: action)
    }

    static func walletPages(_ result: LifeResult, offset: Int, select: @escaping (Int) -> Void) -> Section {
        var pages: [Item] = []
        if offset > 0 { pages.append(Item("上一页") { select(max(0, offset - 50)) }) }
        if offset + result.items.count < result.total { pages.append(Item("下一页") { select(offset + 50) }) }
        return Section("", pages)
    }
}

final class LifeWalletPage: ListPage {
    private let period = UISegmentedControl(items: ["今日", "本月", "全部"])
    private let edit: (LifeEntry) -> Void
    private let writer = LifeWriter()
    private var selected: [String] = []
    private var offset = 0
    private var bills: [String: LifeEntry] = [:]

    init(edit: @escaping (LifeEntry) -> Void) {
        self.edit = edit
        super.init("钱包")
        period.selectedSegmentIndex = 1
        period.addAction(UIAction { [weak self] _ in self?.showPage(0) }, for: .valueChanged)
        navigationItem.titleView = period
        source = { [weak self] in try await self?.rows() ?? [] }
    }
    required init?(coder: NSCoder) { nil }

    private func showPage(_ index: Int) {
        offset = index
        sections = []
        reload()
    }

    private func rows() async throws -> [Section] {
        let wallets = try await Life.wallets()
        let active = wallets.filter { wallet in wallet.id.map { selected.contains($0) } ?? false }
        if active.count != selected.count {
            selected = active.compactMap(\.id)
            offset = 0
            navigationItem.prompt = "已移除失效的子钱包选择"
        }
        var command = LifeCommand(action: "walletView", offset: offset, limit: 50, walletIds: selected)
        if period.selectedSegmentIndex != 2,
           let interval = Calendar.current.dateInterval(of: period.selectedSegmentIndex == 0 ? .day : .month, for: Date()) {
            command.start = Life.millis(interval.start)
            command.end = Life.millis(interval.end)
        }
        let result = try await Life.run(command)
        try Task.checkCancellation()
        guard let summary = result.walletSummary else { throw ServiceError("未能读取钱包汇总") }
        if result.total <= offset && offset > 0 {
            offset = max(0, (result.total - 1) / 50 * 50)
            return try await rows()
        }
        let title = active.isEmpty ? "主钱包" : active.map(\.name).joined(separator: "、")
        var actions = [Item(title, Life.walletTotals(result, summary), symbol: "wallet.bifold")]
        if !wallets.isEmpty {
            actions.append(Item("选择子钱包合并查看", "按原账去重", symbol: "checklist") { [weak self] in
                self?.selectWallets(wallets)
            })
        }
        if !active.isEmpty {
            actions.append(Item("返回主钱包", symbol: "arrow.uturn.backward") { [weak self] in
                self?.selected = []
                self?.showPage(0)
            })
        }
        actions.append(Item("新建子钱包", symbol: "plus") { [weak self] in self?.configure(nil) })
        if !wallets.isEmpty {
            actions.append(Item("管理子钱包与规则", symbol: "slider.horizontal.3") { [weak self] in
                let choices = wallets.map { Item($0.name, $0.enabled ? "自动规则已开启" : "自动规则已停用", id: $0.id ?? "") }
                self?.choose("管理子钱包", rows: choices) { [weak self] ids in
                    guard let wallet = wallets.first(where: { $0.id == ids.first }) else { return }
                    self?.configure(wallet)
                }
            })
        }
        bills = Dictionary(result.items.compactMap { entry in entry.id.map { ($0, entry) } }) { $1 }
        let items = result.items.map { entry in
            Life.walletRow(entry) { [weak self] in self?.open(entry, active: active) }
        }
        let pages = Life.walletPages(result, offset: offset) { [weak self] in self?.showPage($0) }
        return [Section("", actions), Section("已确认 · \(result.total) 笔", items), pages]
    }

    override func viewDidLoad() {
        tableView.register(BillCell.self, forCellReuseIdentifier: "bill")
        super.viewDidLoad()
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        guard let bill = bills[sections[indexPath.section].items[indexPath.row].id],
              let cell = tableView.dequeueReusableCell(withIdentifier: "bill", for: indexPath) as? BillCell else {
            return super.tableView(tableView, cellForRowAt: indexPath)
        }
        cell.row.show(bill)
        return cell
    }

    private func selectWallets(_ wallets: [LifeWallet]) {
        let rows = wallets.map { Item($0.name, id: $0.id ?? "") }
        choose("选择子钱包", rows: rows, multiple: true, selected: selected) { [weak self] ids in
            self?.selected = ids
            self?.showPage(0)
        }
    }

    private func configure(_ wallet: LifeWallet?) {
        sheet(LifeWalletEditor(wallet) { [weak self] in self?.showPage(0) })
    }

    private func open(_ entry: LifeEntry, active: [LifeWallet]) {
        let alert = UIAlertController(title: entry.title, message: entry.cents.map(Life.money), preferredStyle: .alert)
        alert.addAction(dialogAction(title: "编辑原账", style: .default) { [weak self] _ in self?.edit(entry) })
        if let original = entry.refundOf {
            alert.addAction(dialogAction(title: "打开退款关联的原支出", style: .default) { [weak self] _ in
                self?.performTask { [weak self] in
                    let item = try await Life.refundExpense(original)
                    self?.edit(item)
                }
            })
        } else {
            alert.addAction(dialogAction(title: "调整子钱包归属", style: .default) { [weak self] _ in
                self?.sheet(LifeWalletPicker(entry: entry, changes: [], standalone: true) { [weak self] changes in
                    guard let self else { throw CancellationError() }
                    try await assign(entry, choices: changes)
                })
            })
            if active.count == 1, let wallet = active.first, let id = wallet.id, let revision = wallet.revision {
                alert.addAction(dialogAction(title: "从「\(wallet.name)」移除", style: .destructive) { [weak self] _ in
                    self?.confirm("仅从「\(wallet.name)」排除这笔账？", "保留原账和其他子钱包归属，关联退款跟随原支出。", button: "排除", destructive: true) { [weak self] in
                        let choice = LifeWalletChoice(walletId: id, revision: revision, choice: "exclude")
                        self?.performTask { [weak self] in try await self?.assign(entry, choices: [choice]) }
                    }
                })
            }
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        present(alert, animated: true)
    }

    private func assign(_ entry: LifeEntry, choices: [LifeWalletChoice]) async throws {
        guard !choices.isEmpty else { return }
        _ = try await writer.run(LifeCommand(action: "walletChoose", items: [entry], walletChoices: choices))
        reload()
    }
}

private final class BillCell: UITableViewCell {
    let row = LifeRow()

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor), row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            row.topAnchor.constraint(equalTo: contentView.topAnchor), row.bottomAnchor.constraint(equalTo: contentView.bottomAnchor)
        ])
        separatorInset = UIEdgeInsets(top: 0, left: 62, bottom: 0, right: 0)
    }
    required init?(coder: NSCoder) { nil }
}
