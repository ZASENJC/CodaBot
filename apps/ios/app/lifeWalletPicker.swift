import UIKit

final class LifeWalletPicker: ListPage {
    private let entry: LifeEntry
    private let apply: ([LifeWalletChoice]) async throws -> Void
    private var changes: [LifeWalletChoice]
    private var matches: [LifeWalletMatch] = []
    private var automatic: [String: LifeWalletMatch] = [:]
    private var names: [String: String] = [:]
    private let choices = [("auto", "跟随规则"), ("include", "手动加入"), ("exclude", "手动排除")]

    init(entry: LifeEntry, changes: [LifeWalletChoice], standalone: Bool,
         apply: @escaping ([LifeWalletChoice]) async throws -> Void) {
        self.entry = entry
        self.changes = changes
        self.apply = apply
        super.init("同步到子钱包")
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: standalone ? "保存" : "完成", primaryAction: touchAction { [weak self] _ in
            self?.finish()
        })
        navigationItem.rightBarButtonItem?.isEnabled = false
        source = { [weak self] in try await self?.loadMatches() ?? [] }
    }
    required init?(coder: NSCoder) { nil }

    private func loadMatches() async throws -> [Section] {
        navigationItem.rightBarButtonItem?.isEnabled = false
        let wallets = try await Life.wallets()
        let response = try await Life.run(LifeCommand(action: "walletMatch", items: [entry]))
        try Task.checkCancellation()
        let saved = response.walletMatches ?? []
        var definitions: [String: LifeWallet] = [:]
        for wallet in wallets {
            if let id = wallet.id { definitions[id] = wallet }
        }
        var titles: [String: String] = [:]
        for match in saved {
            guard let wallet = definitions[match.walletId], wallet.revision == match.revision else {
                throw ServiceError("子钱包已变化，请刷新后重新选择")
            }
            titles[match.walletId] = wallet.name
        }
        guard titles.count == saved.count, titles.count == wallets.count else {
            throw ServiceError("子钱包已变化，请刷新后重新选择")
        }

        // 已有手动归属会遮住自动结果。仅用无原账标识的草稿向宿主询问跟随规则的结果。
        var rules: [String: LifeWalletMatch] = [:]
        if saved.contains(where: { $0.choice != "auto" }) {
            var draft = entry
            draft.id = nil
            draft.revision = nil
            let result = try await Life.run(LifeCommand(action: "walletMatch", items: [draft]))
            try Task.checkCancellation()
            for match in result.walletMatches ?? [] { rules[match.walletId] = match }
            guard saved.allSatisfy({ $0.choice == "auto" || rules[$0.walletId]?.revision == $0.revision }) else {
                throw ServiceError("子钱包已变化，请刷新后重新选择")
            }
        }
        matches = saved
        names = titles
        automatic = rules
        if changes.contains(where: { change in
            !saved.contains { $0.walletId == change.walletId && $0.revision == change.revision }
        }) {
            let reset = Item("放弃旧选择，重新核对", symbol: "arrow.clockwise") { [weak self] in
                self?.changes = []
                self?.reload()
            }
            return [Section("子钱包或归属已变更", [reset])]
        }
        navigationItem.rightBarButtonItem?.isEnabled = true
        return rows()
    }

    private func rows() -> [Section] {
        let items = matches.map { match in
            let id = match.walletId
            let selected = changes.first { $0.walletId == id }?.choice ?? match.choice
            let rule = match.choice == "auto" ? match : automatic[id]
            let included: Bool
            let detail: String
            if selected == "auto" {
                included = rule?.included == true
                detail = "跟随规则 · " + (rule?.reason ?? match.reason)
            } else {
                included = selected == "include"
                detail = included ? "手动加入" : "手动排除"
            }
            return Item(names[id] ?? id, detail, symbol: included ? "checkmark.circle.fill" : "circle", id: id) { [weak self] in
                self?.select(match, current: selected)
            }
        }
        let add = Item("新建子钱包", symbol: "plus") { [weak self] in
            self?.sheet(LifeWalletEditor(nil) { [weak self] in self?.reload() })
        }
        let note = !items.isEmpty && entry.category == nil && entry.kind != "transfer" ? "按当前草稿预览，保存时将按实际归类重新匹配。" : nil
        return [Section("可多选", items, footer: note), Section("", [add])]
    }

    private func select(_ match: LifeWalletMatch, current: String) {
        choose(names[match.walletId] ?? "", rows: choices.map { Item($0.1, id: $0.0) }, selected: [current]) { [weak self] ids in
            guard let self, let selection = ids.first else { return }
            changes.removeAll { $0.walletId == match.walletId }
            if selection != match.choice {
                changes.append(LifeWalletChoice(walletId: match.walletId, revision: match.revision, choice: selection))
            }
            sections = rows()
        }
    }

    private func finish() {
        navigationItem.rightBarButtonItem?.isEnabled = false
        performTask { [self] in
            navigationController?.view.isUserInteractionEnabled = false
            navigationController?.isModalInPresentation = true
            defer {
                navigationController?.view.isUserInteractionEnabled = true
                navigationController?.isModalInPresentation = false
                navigationItem.rightBarButtonItem?.isEnabled = true
            }
            try await apply(changes.sorted { $0.walletId < $1.walletId })
            dismiss(animated: true)
        }
    }
}

final class LifeRefundPicker: ListPage {
    private let select: (LifeEntry) -> Void
    private var keyword = ""
    private var offset = 0

    init(select: @escaping (LifeEntry) -> Void) {
        self.select = select
        super.init("关联原支出")
        source = { [weak self] in
            guard let self else { return [] }
            let result = try await Life.run(LifeCommand(action: "list", kind: "expense", query: keyword, offset: offset, limit: 50))
            try Task.checkCancellation()
            var filters = [Item("查找支出", keyword, symbol: "magnifyingglass") { [weak self] in
                self?.ask("查找支出", value: self?.keyword ?? "", button: "查找") { [weak self] text in
                    self?.keyword = text
                    self?.showPage(0)
                }
            }]
            if !keyword.isEmpty {
                filters.append(Item("清除搜索", symbol: "xmark.circle") { [weak self] in
                    self?.keyword = ""
                    self?.showPage(0)
                })
            }
            let expenses = result.items.filter { $0.pending != true && $0.conflict != true && $0.id != nil && $0.cycle == nil }
            let selectExpense = self.select
            let items = expenses.map { entry in
                Life.walletRow(entry) { [weak self] in
                    self?.dismiss(animated: true) { selectExpense(entry) }
                }
            }
            let pages = Life.walletPages(result, offset: offset) { [weak self] in self?.showPage($0) }
            let note = "周期支出无法确定退款对应哪一期。请先拆分为单笔支出，再关联退款。"
            return [Section("", filters, footer: note), Section("已确认的单笔支出", items), pages]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func showPage(_ index: Int) {
        offset = index
        reload()
    }
}
