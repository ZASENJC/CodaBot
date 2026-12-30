import UIKit

final class LifeWalletEditor: ListPage {
    private var original: LifeWallet?
    private var wallet: LifeWallet
    private var categories: [LifeCategory] = []
    private let writer = LifeWriter()
    private let changed: () -> Void
    private var offset = 0
    private var removed = false
    private var preview: LifeResult?
    private var previewTask: Task<Void, Never>?
    private var previewError: String?

    init(_ wallet: LifeWallet?, changed: @escaping () -> Void) {
        original = wallet
        self.wallet = wallet ?? LifeWallet(name: "", enabled: true, scope: "all", mode: "any", include: [])
        self.changed = changed
        super.init(wallet == nil ? "新建子钱包" : "编辑子钱包")
        navigationItem.leftBarButtonItem = buttonItem("xmark", "取消") { [weak self] in
            self?.dismiss(animated: true)
        }
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: "确认保存", primaryAction: touchAction { [weak self] _ in
            self?.confirmSave()
        })
        navigationItem.rightBarButtonItem?.isEnabled = false
        source = { [weak self] in
            let result = try await Life.run(LifeCommand(action: "categories"))
            try Task.checkCancellation()
            guard let self else { return [] }
            categories = result.categories ?? []
            refreshPreview()
            return rows()
        }
    }
    required init?(coder: NSCoder) { nil }

    deinit { previewTask?.cancel() }

    private func refreshPreview(offset: Int = 0, removed: Bool = false, expectedToken: String? = nil) {
        previewTask?.cancel()
        preview = nil
        previewError = nil
        self.offset = offset
        self.removed = removed
        navigationItem.rightBarButtonItem?.isEnabled = false
        navigationItem.prompt = nil
        sections = rows()
        guard !wallet.name.trimmed.isEmpty else { return }
        let command = LifeCommand(action: "walletPreview", offset: offset, limit: 50, wallet: wallet, walletRemoved: removed)
        navigationItem.prompt = "正在预览账单"
        previewTask = Task { [weak self] in
            do {
                let result = try await Life.run(command)
                try Task.checkCancellation()
                guard let self else { return }
                guard let token = result.walletToken, !token.isEmpty, result.walletSummary != nil, result.wallets?.first != nil else {
                    throw ServiceError("钱包预览不完整，请重新预览")
                }
                if let expectedToken, token != expectedToken {
                    throw ServiceError("账单预览已变化，请点「重新预览」从第一页重新核对")
                }
                if offset > 0 && offset >= result.total {
                    refreshPreview(removed: removed, expectedToken: token)
                    return
                }
                preview = result
                navigationItem.prompt = nil
                navigationItem.rightBarButtonItem?.isEnabled = !removed
                sections = rows()
            } catch {
                guard !Task.isCancelled else { return }
                guard let self else { return }
                previewError = error.localizedDescription
                navigationItem.prompt = "请核对钱包预览"
                sections = rows()
            }
        }
    }

    private func rows() -> [Section] {
        let name = Item("钱包名称", wallet.name) { [weak self] in
            self?.ask("钱包名称", value: self?.wallet.name ?? "") { [weak self] name in
                self?.wallet.name = name
                self?.refreshPreview()
            }
        }
        let enabled = Item("自动匹配", wallet.enabled ? "已开启" : "已停用", symbol: wallet.enabled ? "checkmark.circle" : "circle") { [weak self] in
            self?.wallet.enabled.toggle()
            self?.refreshPreview()
        }
        let scope = Item("自动关联范围", scopeText) { [weak self] in self?.selectScope() }
        let mode = Item("包含组之间", wallet.mode == "all" ? "全部满足" : "任一满足") { [weak self] in
            guard let self else { return }
            walletMode(wallet.mode) { [weak self] value in
                self?.wallet.mode = value
                self?.refreshPreview()
            }
        }
        var result = [Section("", [name, enabled, scope]), Section("包含条件", [mode])]
        result += groupRows(excluding: false)
        result += groupRows(excluding: true)
        result += previewRows()
        if let original {
            result.append(Section("", [Item("删除子钱包", symbol: "trash") { [weak self] in
                self?.confirm("删除「\(original.name)」？", "将移除这个子钱包、规则和账单关联，保留主账、原件和其他子钱包。", button: "删除子钱包", destructive: true) { [weak self] in
                    self?.submit(LifeCommand(action: "walletDelete", wallet: original))
                }
            }]))
        }
        return result
    }

    private var scopeText: String {
        if wallet.scope == "all" { return "全部历史" }
        let normalized = preview?.wallets?.first ?? wallet
        let zone = normalized.timeZone ?? TimeZone.current.identifier
        if wallet.scope == "now" && wallet.start == nil { return "仅从确认时刻开始 · \(zone)" }
        guard let start = normalized.start else { return "指定日期起" }
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .medium
        formatter.timeZone = TimeZone(identifier: zone) ?? .current
        return formatter.string(from: Life.date(start)) + " 起 · " + zone
    }

    private func selectScope() {
        let scopes = [Item("全部历史", id: "all"), Item("指定日期起", id: "date"), Item("仅从现在开始", id: "now")]
        choose("自动关联范围", rows: scopes, selected: [wallet.scope]) { [weak self] ids in
            guard let self, let scope = ids.first else { return }
            if scope == "date" {
                walletDate("从所选日期零点开始", date: wallet.start.map(Life.date) ?? Date()) { [weak self] date in
                    guard let self else { return }
                    wallet.scope = scope
                    wallet.start = Life.millis(date)
                    wallet.timeZone = TimeZone.current.identifier
                    refreshPreview()
                }
            } else {
                wallet.scope = scope
                // 已保存的「现在」在编辑规则时仍沿用原确认时刻。
                let restore = original?.scope == scope
                wallet.start = restore ? original?.start : nil
                wallet.timeZone = restore ? original?.timeZone : nil
                refreshPreview()
            }
        }
    }

    private func groupRows(excluding: Bool) -> [Section] {
        let groups = excluding ? wallet.exclude ?? [] : wallet.include
        let name = excluding ? "排除" : "包含"
        var result = groups.enumerated().map { index, group in
            let mode = group.mode == "all" ? "全部满足" : "任一满足"
            let header = Item("编辑\(name)组 \(index + 1)", mode, symbol: "slider.horizontal.3") { [weak self] in
                self?.editGroup(index, excluding: excluding)
            }
            let conditions = group.conditions.map { Item($0.fieldTitle, $0.description(in: categories)) }
            return Section("", [header] + conditions)
        }
        let add = Item("添加\(name)条件组", symbol: "plus") { [weak self] in self?.editGroup(nil, excluding: excluding) }
        let detail = excluding ? "任一排除组命中时优先排除。单笔手动选择优先于自动规则。" :
            groups.isEmpty ? "未设置包含条件时只能手动加入。" : nil
        result.append(Section("", [add], footer: detail))
        return result
    }

    private func editGroup(_ index: Int?, excluding: Bool) {
        var groups = excluding ? wallet.exclude ?? [] : wallet.include
        let group = index.map { groups[$0] }
        sheet(LifeWalletGroupEditor(group, excluding: excluding, categories: categories) { [weak self] update in
            guard let self else { return }
            if let index {
                if let update { groups[index] = update }
                else { groups.remove(at: index) }
            } else if let update { groups.append(update) }
            if excluding { wallet.exclude = groups }
            else { wallet.include = groups }
            refreshPreview()
        })
    }

    private func previewRows() -> [Section] {
        let refresh = Item("重新预览", symbol: "arrow.clockwise") { [weak self] in self?.refreshPreview() }
        guard let preview, let summary = preview.walletSummary, let token = preview.walletToken else {
            guard !wallet.name.isEmpty else { return [] }
            var actions = [refresh]
            if previewError != nil, let id = original?.id {
                actions.append(Item("读取最新规则", symbol: "arrow.triangle.2.circlepath") { [weak self] in
                    self?.reloadWallet(id)
                })
            }
            return [Section("账单预览", actions, footer: previewError)]
        }
        let range: String
        if let first = summary.firstAt, let last = summary.lastAt {
            range = Life.dates(first, last) + " · "
        } else { range = "" }
        let title = removed ? "将移出" : "匹配结果"
        let changes = "新增 \(summary.added ?? 0) 笔 · 移出 \(summary.removed ?? 0) 笔"
        var actions = [Item("\(range)\(preview.total) 笔", Life.walletTotals(preview, summary)),
                       Item(changes), refresh]
        if removed || (summary.removed ?? 0) > 0 {
            actions.append(Item(removed ? "返回匹配结果" : "查看将移出的账单", symbol: "list.bullet") { [weak self] in
                guard let self else { return }
                refreshPreview(removed: !removed, expectedToken: token)
            })
        }
        let details = preview.items.map { Life.walletRow($0) }
        let pages = Life.walletPages(preview, offset: offset) { [weak self] index in
            guard let self else { return }
            refreshPreview(offset: index, removed: removed, expectedToken: token)
        }
        return [Section(title, actions), Section("预览明细", details), pages].filter { !$0.items.isEmpty }
    }

    private func reloadWallet(_ id: String) {
        confirm("放弃本次编辑并重新读取规则？", button: "重新读取", destructive: true) { [weak self] in
            self?.performTask { [weak self] in
                guard let self else { return }
                navigationController?.view.isUserInteractionEnabled = false
                defer { navigationController?.view.isUserInteractionEnabled = true }
                let wallets = try await Life.wallets()
                guard let current = wallets.first(where: { $0.id == id }) else { throw ServiceError("子钱包已移除") }
                original = current
                wallet = current
                refreshPreview()
            }
        }
    }

    private func confirmSave() {
        guard !removed, let preview, let summary = preview.walletSummary, let token = preview.walletToken else { return }
        let mode = wallet.enabled ? "自动匹配已开启" : "自动匹配已停用"
        let groups = "包含 \(wallet.include.count) 组 · 排除 \(wallet.exclude?.count ?? 0) 组"
        let range = summary.firstAt.flatMap { start in summary.lastAt.map { Life.dates(start, $0) } }
        let total = "\(preview.total) 笔 · 新增 \(summary.added ?? 0) 笔 · 移出 \(summary.removed ?? 0) 笔"
        let text = [mode, groups, scopeText, range, total, Life.walletTotals(preview, summary)].compactMap { $0 }.joined(separator: "\n")
        let action = original == nil ? "创建" : "保存"
        let command = LifeCommand(action: "walletSave", wallet: wallet, walletToken: token)
        confirm("\(action)「\(wallet.name)」？", text, button: "确认" + action) { [weak self] in
            self?.submit(command)
        }
    }

    private func submit(_ command: LifeCommand) {
        performTask { [self] in
            navigationController?.view.isUserInteractionEnabled = false
            navigationController?.isModalInPresentation = true
            defer {
                navigationController?.view.isUserInteractionEnabled = true
                navigationController?.isModalInPresentation = false
            }
            do {
                _ = try await writer.run(command)
                changed()
                dismiss(animated: true)
            } catch {
                if command.action == "walletSave", (error as? ServiceError)?.status == 409 { refreshPreview() }
                throw error
            }
        }
    }
}
