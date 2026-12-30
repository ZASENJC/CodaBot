import UIKit

final class LifeCloudPage: ListPage {
    private typealias Category = (key: String, name: String, detail: String, field: WritableKeyPath<LifeCloudSettings, Bool>)
    private let categories: [Category] = [
        ("preferences", "生活记忆", "固定偏好、商户别名、分类习惯和转账用途规则。学习计数和临时推断留在本机。", \.preferences),
        ("wallets", "钱包配置", "账户、分类、子钱包、历史范围和筛选规则，可能含对方名称。单笔手动归属需同时开启完整账单。", \.wallets),
        ("entries", "完整账单", "主账流水、金额、时间、账户、分类、标签、备注、转账与退款关联、修订及删除状态。原件另行授权。", \.entries),
        ("attachments", "原始截图与附件", "原件和整页识别文本可能含完整交易信息。单独同步附件时等待原账关联。", \.attachments)
    ]
    private static let off = LifeCloudSettings(provider: "off", preferences: false, wallets: false, entries: false, attachments: false)
    private var draft = LifeCloudPage.off
    private var status: LifeCloudStatus?
    private var generation = Native.generation
    private let changed: (_ awaitingSync: Bool) -> Void
    private var previewHint: String {
        status?.settings.provider == "off"
            ? "预览有效期为 5 分钟，过期后请重新预览。"
            : "每次预览最多暂停原渠道同步 5 分钟。到期未确认且原授权仍有效时，原渠道会自动恢复同步。过期后请重新预览。"
    }
    private var needsLogin: Bool {
        draft.provider == "coda" && status?.settings.provider != "icloud" && status?.account?.trimmed.nilIfEmpty == nil
    }

    init(changed: @escaping (_ awaitingSync: Bool) -> Void) {
        self.changed = changed
        super.init("生活云同步")
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.rightBarButtonItem = buttonItem("arrow.clockwise", "刷新同步状态") { [weak self] in self?.refresh() }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        refresh()
    }

    override func didMove(toParent parent: UIViewController?) {
        super.didMove(toParent: parent)
        if parent == nil && generation == Native.generation {
            changed(false)
            Task { await LifeSnapshot.refresh() }
        }
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        if var content = cell.contentConfiguration as? UIListContentConfiguration {
            content.textProperties.numberOfLines = 0
            content.secondaryTextProperties.numberOfLines = 0
            cell.contentConfiguration = content
        }
        let row = sections[indexPath.section].items[indexPath.row]
        cell.accessibilityTraits = row.action == nil ? .staticText : .button
        if row.accessory == .checkmark { cell.accessibilityTraits.insert(.selected) }
        return cell
    }

    private func refresh() {
        if generation != Native.generation {
            request?.cancel()
            status = nil
            sections = []
        }
        guard request == nil else { return }
        generation = Native.generation
        status = nil
        sections = []
        run(LifeCommand(action: "cloudStatus"), progress: "正在读取同步状态")
    }

    private func run(_ command: LifeCommand, progress: String) {
        guard request == nil else { return }
        guard generation == Native.generation else { refresh(); return }
        navigationItem.prompt = progress
        navigationItem.rightBarButtonItem?.isEnabled = false
        tableView.allowsSelection = false
        request = Task { [self] in
            defer {
                request = nil
                navigationItem.rightBarButtonItem?.isEnabled = true
                tableView.allowsSelection = true
            }
            do {
                guard generation == Native.generation else { throw CancellationError() }
                let result = try await Life.run(command)
                guard generation == Native.generation, !Task.isCancelled else { throw CancellationError() }
                try apply(result, for: command)
            } catch {
                navigationItem.prompt = nil
                if command.action != "cloudPreview" || generation != Native.generation { status = nil }
                showSettings()
                let message = error is CancellationError ? "同步状态已变化，请刷新后核对。" : error.localizedDescription
                sections.insert(Section("", [Item("云同步操作失败", message, symbol: "exclamationmark.triangle")]), at: 0)
                if viewIfLoaded?.window != nil {
                    tableView.scrollToRow(at: IndexPath(row: 0, section: 0), at: .top, animated: false)
                    TouchFeedback.play(.error, from: self)
                    UIAccessibility.post(notification: .announcement, argument: message)
                }
            }
            if ["cloudSave", "cloudSync", "cloudResolve"].contains(command.action) && generation == Native.generation {
                changed(command.action == "cloudSave" && command.cloudToken != nil && status != nil && status?.lastSync == nil)
                LifeNotifications.refresh()
            }
        }
    }

    private func apply(_ result: LifeResult, for command: LifeCommand) throws {
        guard let current = result.cloudStatus else { throw ServiceError("未取得云同步状态，请刷新后核对。") }
        navigationItem.prompt = nil
        if command.action == "cloudPreview", let settings = command.cloudSettings, let status {
            try showPreview(current, token: result.cloudToken, settings: settings, previous: status)
        } else {
            status = current
            draft = current.settings
            if let page = current.conflictPage {
                showConflicts(current, page)
            } else {
                showSettings()
            }
            if command.action == "cloudResolve" { navigationItem.prompt = "已处理这项冲突" }
            if command.action == "cloudSave" && current.warning == nil { navigationItem.prompt = "同步设置已保存" }
            if command.action == "cloudSync" && current.warning == nil && current.conflicts == 0 { navigationItem.prompt = "同步完成" }
        }
        guard viewIfLoaded?.window != nil else { return }
        tableView.scrollToRow(at: IndexPath(row: 0, section: 0), at: .top, animated: false)
        if command.action != "cloudStatus" {
            TouchFeedback.play(current.warning == nil && current.conflicts == 0 ? .success : .warning, from: self)
        }
        UIAccessibility.post(notification: .screenChanged, argument: nil)
        if let prompt = navigationItem.prompt { UIAccessibility.post(notification: .announcement, argument: prompt) }
    }

    private func providerName(_ provider: String, visible: Bool) -> String {
        switch provider {
        case "coda": "Coda 云账户"
        case "icloud" where visible: "iCloud"
        case "off": "关闭"
        default: "原渠道"
        }
    }

    private func summary(_ current: LifeCloudStatus, preview: Bool) -> Section {
        let name = providerName(current.settings.provider, visible: current.icloudVisible)
        var rows = [Item(name, current.account ?? "", symbol: "cloud")]
        if !preview, let last = current.lastSync {
            rows.append(Item("上次同步", Life.date(last).formatted(date: .abbreviated, time: .shortened)))
        }
        if let warning = current.warning?.nilIfEmpty {
            rows.append(Item(preview ? "生成预览时的状态" : "上次查询时的状态", warning, symbol: "exclamationmark.triangle"))
        }
        if current.conflicts > 0 && current.conflictPage == nil {
            let title = "有 \(current.conflicts) 项同步冲突待处理"
            if !preview, draft.provider == current.settings.provider,
               categories.allSatisfy({ draft[keyPath: $0.field] == current.settings[keyPath: $0.field] }),
               current.account?.nilIfEmpty != nil {
                rows.append(Item(title, "查看冲突", symbol: "exclamationmark.triangle") { [weak self] in
                    self?.loadConflicts(0)
                })
            } else {
                rows.append(Item(title, symbol: "exclamationmark.triangle"))
            }
        }
        return Section(preview ? "目标渠道与账户" : "当前渠道与账户", rows)
    }

    private func loadConflicts(_ offset: Int) {
        run(LifeCommand(action: "cloudStatus", offset: offset), progress: "正在读取同步冲突")
    }

    private func showConflicts(_ current: LifeCloudStatus, _ page: LifeCloudConflictPage) {
        guard generation == Native.generation else { refresh(); return }
        title = "同步冲突"
        let rows = page.items.map { row in
            let category = categories.first { $0.key == row.scope }?.name ?? row.scope
            let label = category + " · " + row.reference
            let detail = "本机 · \(row.local.summary)\n云端 · \(row.remote.summary)"
            return Item(label, detail, id: row.token) { [weak self] in
                self?.showChoices(row, label: label, detail: detail, current: current, page: page)
            }
        }
        var actions = [Item("返回设置") { [weak self] in self?.refresh() }]
        if page.offset > 0 {
            actions.append(Item("上一页") { [weak self] in self?.loadConflicts(page.offset - page.pageSize) })
        }
        let end = page.offset + rows.count
        if end < current.conflicts {
            actions.append(Item("下一页") { [weak self] in self?.loadConflicts(end) })
        }
        sections = [
            summary(current, preview: false),
            Section("第 \(page.offset + 1) 至 \(end) 项，共 \(current.conflicts) 项", rows,
                    footer: "冲突中的规则已暂停自动套用。"),
            Section("", actions)
        ]
    }

    private func showChoices(_ row: LifeCloudConflict, label: String, detail: String,
                             current: LifeCloudStatus, page: LifeCloudConflictPage) {
        guard generation == Native.generation else { refresh(); return }
        navigationItem.prompt = nil
        let actions = [
            Item("保留本机") { [weak self] in self?.resolve(row, keepLocal: true, offset: page.offset) },
            Item("采用云端") { [weak self] in self?.resolve(row, keepLocal: false, offset: page.offset) },
            Item("返回冲突列表") { [weak self] in self?.showConflicts(current, page) }
        ]
        sections = [summary(current, preview: false), Section("", [Item(label, detail)]), Section("", actions)]
        UIAccessibility.post(notification: .screenChanged, argument: nil)
    }

    private func resolve(_ row: LifeCloudConflict, keepLocal: Bool, offset: Int) {
        guard generation == Native.generation else { refresh(); return }
        let action = keepLocal ? "保留本机" : "采用云端"
        let target = keepLocal ? "云端" : "本机"
        let chosen = keepLocal ? row.local : row.remote
        let effect: String
        if !keepLocal && row.scope == "wallets" && row.remote.deleted && !row.local.deleted {
            effect = "将删除本机的这项钱包配置。若该项是子钱包，还会清除其历史规则、自动匹配结果、手动关联（加入或排除）及相关撤销记录。主账原始账单会保留。"
        } else {
            effect = chosen.deleted ? "将删除\(target)的这一项。" : "将覆盖\(target)的版本。"
        }
        confirm(action + "？", effect, button: "确认" + action, destructive: true) { [weak self] in
            let command = LifeCommand(action: "cloudResolve", requestId: UUID().uuidString.lowercased(),
                                      offset: offset, cloudToken: row.token, cloudChoice: keepLocal ? "local" : "remote")
            self?.run(command, progress: "正在核对两端版本")
        }
    }

    private func showSettings() {
        title = "生活云同步"
        navigationItem.prompt = nil
        guard let status else { sections = []; return }
        let current = status.settings
        var providers = ["off", "coda"]
        if status.icloudVisible { providers.append("icloud") }
        let choices = providers.map { provider -> Item in
            let name = providerName(provider, visible: status.icloudVisible)
            if provider == "icloud" && !status.icloudAvailable { return Item(name, "暂时不可用") }
            let mark: UITableViewCell.AccessoryType = provider == draft.provider ? .checkmark : .none
            return Item(name, accessory: mark) { [weak self] in
                self?.draft.provider = provider
                self?.showSettings()
            }
        }
        var hint: String?
        if current.provider == "icloud" && !status.icloudVisible {
            hint = "原渠道不可用，可关闭云同步或切换渠道。"
        } else if needsLogin {
            hint = "请先登录 Coda 云账户，再刷新状态。"
        }
        var groups = [summary(status, preview: false), Section("云同步渠道", choices, footer: hint)]
        let unavailable = draft.provider == "icloud" && (!status.icloudVisible || !status.icloudAvailable)
        if draft.provider != "off" {
            let rows = categories.map { category -> Item in
                let mark: UITableViewCell.AccessoryType = draft[keyPath: category.field] ? .checkmark : .none
                if unavailable && !current[keyPath: category.field] { return Item(category.name, category.detail, accessory: mark) }
                return Item(category.name, category.detail, accessory: mark) { [weak self] in
                    guard let self else { return }
                    draft[keyPath: category.field].toggle()
                    showSettings()
                }
            }
            groups.append(Section("同步内容", rows))
        }
        let actions = settingsActions(current, unavailable: unavailable)
        groups.append(Section("", actions, footer: "设备直连由双方单独授权，交换全部生活记录与关联原件，含历史记录和后续删除。"))
        sections = groups
    }

    private func removedNames(from current: LifeCloudSettings) -> [String] {
        categories.filter { current[keyPath: $0.field] && !draft[keyPath: $0.field] }.map { $0.name }
    }

    private func settingsActions(_ current: LifeCloudSettings, unavailable: Bool) -> [Item] {
        let selected = categories.filter { draft[keyPath: $0.field] }
        let same = draft.provider == current.provider
        if current.provider != "off" && (draft.provider == "off" || (same && selected.isEmpty)) {
            return [Item("关闭云同步") { [weak self] in self?.revoke(Self.off, scope: "所有类别") }]
        }
        guard draft.provider != "off", !selected.isEmpty else { return [] }
        let expanding = !same || selected.contains(where: { !current[keyPath: $0.field] })
        let removed = removedNames(from: current)
        if !expanding && !removed.isEmpty {
            return [Item("缩小同步范围") { [weak self] in
                guard let self else { return }
                revoke(draft, scope: removed.joined(separator: "、"))
            }]
        }
        guard !unavailable, !needsLogin else { return [] }
        if expanding {
            return [Item("预览同步范围", previewHint, symbol: "list.bullet") { [weak self] in self?.preview() }]
        }
        guard status?.account?.trimmed.nilIfEmpty != nil else { return [] }
        return [Item("立即同步", symbol: "arrow.triangle.2.circlepath") { [weak self] in
            self?.run(LifeCommand(action: "cloudSync", requestId: UUID().uuidString.lowercased()), progress: "正在同步")
        }]
    }

    private func revoke(_ settings: LifeCloudSettings, scope: String) {
        let action = settings.provider == "off" ? "关闭云同步" : "缩小同步范围"
        let target = (status?.account).map { "账户 · " + $0 + "\n" } ?? ""
        confirm(action + "？", target + "停止收发" + scope + "并清除对应待发任务。本机和云端已有的副本都会保留。",
                button: action, destructive: true) { [weak self] in self?.save(settings, token: nil) }
    }

    private func preview() {
        run(LifeCommand(action: "cloudPreview", requestId: UUID().uuidString.lowercased(), cloudSettings: draft),
            progress: "正在核对同步范围")
    }

    private func showPreview(_ target: LifeCloudStatus, token: String?, settings: LifeCloudSettings,
                             previous: LifeCloudStatus) throws {
        guard let token = token?.nilIfEmpty, target.account?.trimmed.nilIfEmpty != nil,
              settings.provider == target.settings.provider,
              categories.allSatisfy({ settings[keyPath: $0.field] == target.settings[keyPath: $0.field] }),
              settings.provider != "icloud" || (target.icloudVisible && target.icloudAvailable) else {
            throw ServiceError(target.warning ?? "未能核实目标账户和同步范围，请刷新后重新预览。")
        }
        var rows = [Item("预览时限", previewHint)]
        for category in categories where settings[keyPath: category.field] {
            guard let scope = target.scopes.first(where: { $0.scope == category.key }) else {
                throw ServiceError("缺少" + category.name + "的预览，请刷新后重新预览。")
            }
            var counts = "本机 \(scope.localCount) 项 · 云端 \(scope.remoteCount) 项"
            if category.key == "attachments" {
                counts += " · 预计传输 " + ByteCountFormatter.string(fromByteCount: Int64(scope.bytes), countStyle: .file)
            }
            rows.append(Item(category.name, ([counts, category.detail] + scope.details).joined(separator: "\n")))
        }
        let switching = previous.settings.provider != "off" && settings.provider != previous.settings.provider
        if switching {
            let old = providerName(previous.settings.provider, visible: previous.icloudVisible)
            rows.append(Item("确认后停止与" + old + "收发", "旧渠道保留已有副本。"))
        }
        let removed = removedNames(from: previous.settings)
        if !removed.isEmpty {
            rows.append(Item("同时停止收发" + removed.joined(separator: "、"), "清除对应待发任务，保留已有副本。"))
        }
        let actions = [
            Item("返回修改") { [weak self] in self?.showSettings() },
            Item("重新预览") { [weak self] in self?.preview() },
            Item(switching ? "确认切换并同步" : "确认并同步") { [weak self] in self?.save(settings, token: token) }
        ]
        title = "确认同步范围"
        sections = [
            summary(target, preview: true),
            Section("双向合并全部历史", rows, footer: "含停用期间的变更和换号前留在本机的内容。已有副本可能同步回来，后续删除也会同步。"),
            Section("", actions)
        ]
    }

    private func save(_ settings: LifeCloudSettings, token: String?) {
        run(LifeCommand(action: "cloudSave", requestId: UUID().uuidString.lowercased(), cloudSettings: settings, cloudToken: token),
            progress: "正在保存同步设置")
    }
}
