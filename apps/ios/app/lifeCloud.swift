import UIKit

final class LifeCloudPage: LifeSyncPage {
    private typealias Category = (key: String, name: String, detail: String, field: WritableKeyPath<LifeCloudSettings, Bool>)
    private let categories: [Category] = [
        ("preferences", "生活记忆", "固定偏好、商户别名、分类习惯和转账用途规则。学习计数和临时推断留在本机。", \.preferences),
        ("wallets", "钱包配置", "账户、分类、子钱包、历史范围和筛选规则，可能含对方名称。单笔手动归属需同时开启完整账单。", \.wallets),
        ("entries", "完整账单", "主账流水、金额、时间、账户、分类、标签、备注、转账与退款关联、修订及删除状态。原件另行授权。", \.entries),
        ("attachments", "原始截图与附件", "原件和整页识别文本可能含完整交易信息。单独同步附件时等待原账关联。", \.attachments)
    ]
    private static let off = LifeCloudSettings(provider: "off", preferences: false, wallets: false, entries: false, attachments: false)
    private var draft = LifeCloudPage.off
    private var previewHint: String {
        status?.settings.provider == "off"
            ? "预览有效期为 5 分钟，过期后请重新预览。"
            : "每次预览最多暂停同步 5 分钟。到期未确认且原授权仍有效时会自动恢复。过期后请重新预览。"
    }

    init(changed: @escaping () -> Void) { super.init("iCloud 同步", changed: changed) }
    required init?(coder: NSCoder) { nil }

    override func apply(_ current: LifeCloudStatus, _ result: LifeResult, for command: LifeCommand) throws {
        guard command.action == "cloudPreview", let settings = command.cloudSettings, let status else {
            draft = current.settings
            try super.apply(current, result, for: command)
            if command.action == "cloudSave" && current.warning == nil { navigationItem.prompt = "同步设置已保存" }
            if command.action == "cloudSync" && current.warning == nil && current.conflicts == 0 { navigationItem.prompt = "同步完成" }
            return
        }
        try showPreview(current, token: result.cloudToken, settings: settings, previous: status)
    }

    private func providerName(_ provider: String) -> String { provider == "off" ? "关闭" : "iCloud" }

    override func summary(_ current: LifeCloudStatus) -> Section { summary(current, preview: false) }

    private func summary(_ current: LifeCloudStatus, preview: Bool) -> Section {
        var rows = [Item(providerName(current.settings.provider), current.account ?? "", symbol: "cloud")]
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

    override func showSettings() {
        title = "iCloud 同步"
        navigationItem.prompt = nil
        guard let status else { sections = []; return }
        let current = status.settings
        let choices = (status.icloudVisible ? ["off", "icloud"] : ["off"]).map { provider -> Item in
            let name = providerName(provider)
            if provider == "icloud" && !status.icloudAvailable { return Item(name, "暂时不可用") }
            let mark: UITableViewCell.AccessoryType = provider == draft.provider ? .checkmark : .none
            return Item(name, accessory: mark) { [weak self] in
                self?.draft.provider = provider
                self?.showSettings()
            }
        }
        let hint = current.provider == "icloud" && !status.icloudVisible ? "iCloud 暂时不可用，可关闭同步。" : nil
        var groups = [summary(status, preview: false), Section("同步渠道", choices, footer: hint)]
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
            return [Item("关闭 iCloud 同步") { [weak self] in self?.revoke(Self.off, scope: "所有类别") }]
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
        guard !unavailable else { return [] }
        if expanding {
            return [Item("预览同步范围", previewHint, symbol: "list.bullet") { [weak self] in self?.preview() }]
        }
        guard status?.account?.trimmed.nilIfEmpty != nil else { return [] }
        return [Item("立即同步", symbol: "arrow.triangle.2.circlepath") { [weak self] in
            self?.run(LifeCommand(action: "cloudSync", requestId: UUID().uuidString.lowercased()), progress: "正在同步")
        }]
    }

    private func revoke(_ settings: LifeCloudSettings, scope: String) {
        let action = settings.provider == "off" ? "关闭 iCloud 同步" : "缩小同步范围"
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
        let removed = removedNames(from: previous.settings)
        if !removed.isEmpty {
            rows.append(Item("同时停止收发" + removed.joined(separator: "、"), "清除对应待发任务，保留已有副本。"))
        }
        let actions = [
            Item("返回修改") { [weak self] in self?.showSettings() },
            Item("重新预览") { [weak self] in self?.preview() },
            Item("确认并同步") { [weak self] in self?.save(settings, token: token) }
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
