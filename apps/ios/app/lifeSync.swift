import UIKit

/// 生活同步设置的公共页。查询状态并逐项核对冲突，子类给出自己的设置分组。
class LifeSyncPage: ListPage {
    private static let scopes = ["preferences": "生活记忆", "wallets": "钱包配置", "entries": "完整账单", "attachments": "原始截图与附件"]
    var status: LifeCloudStatus?
    private var generation = Native.generation
    private let changed: () -> Void
    /// 冲突另一侧的称呼。
    var remoteName: String { "云端" }

    init(_ title: String, changed: @escaping () -> Void) {
        self.changed = changed
        super.init(title)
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
            changed()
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

    // MARK: 由子类给出

    func fetch(_ command: LifeCommand) async throws -> LifeResult { try await Life.run(command) }
    func summary(_ current: LifeCloudStatus) -> Section { Section("", []) }
    func showSettings() {}

    // MARK: 查询

    func refresh() {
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

    func run(_ command: LifeCommand, progress: String) {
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
                let result = try await fetch(command)
                guard generation == Native.generation, !Task.isCancelled else { throw CancellationError() }
                guard let current = result.cloudStatus else { throw ServiceError("未取得同步状态，请刷新后核对。") }
                navigationItem.prompt = nil
                try apply(current, result, for: command)
                announce(current, for: command)
            } catch {
                navigationItem.prompt = nil
                if command.action != "cloudPreview" || generation != Native.generation { status = nil }
                showSettings()
                let message = error is CancellationError ? "同步状态已变化，请刷新后核对。" : error.localizedDescription
                sections.insert(Section("", [Item("同步操作失败", message, symbol: "exclamationmark.triangle")]), at: 0)
                if viewIfLoaded?.window != nil {
                    tableView.scrollToRow(at: IndexPath(row: 0, section: 0), at: .top, animated: false)
                    TouchFeedback.play(.error, from: self)
                    UIAccessibility.post(notification: .announcement, argument: message)
                }
            }
            if ["cloudSave", "cloudSync", "cloudResolve"].contains(command.action) && generation == Native.generation {
                changed()
                LifeNotifications.refresh()
            }
        }
    }

    func apply(_ current: LifeCloudStatus, _ result: LifeResult, for command: LifeCommand) throws {
        status = current
        if let page = current.conflictPage {
            showConflicts(current, page)
        } else {
            showSettings()
        }
        if command.action == "cloudResolve" { navigationItem.prompt = "已处理这项冲突" }
    }

    private func announce(_ current: LifeCloudStatus, for command: LifeCommand) {
        guard viewIfLoaded?.window != nil, !sections.isEmpty, !sections[0].items.isEmpty else { return }
        tableView.scrollToRow(at: IndexPath(row: 0, section: 0), at: .top, animated: false)
        if command.action != "cloudStatus" {
            TouchFeedback.play(current.warning == nil && current.conflicts == 0 ? .success : .warning, from: self)
        }
        UIAccessibility.post(notification: .screenChanged, argument: nil)
        if let prompt = navigationItem.prompt { UIAccessibility.post(notification: .announcement, argument: prompt) }
    }

    // MARK: 冲突

    func loadConflicts(_ offset: Int) {
        run(LifeCommand(action: "cloudStatus", offset: offset), progress: "正在读取同步冲突")
    }

    private func showConflicts(_ current: LifeCloudStatus, _ page: LifeCloudConflictPage) {
        guard generation == Native.generation else { refresh(); return }
        title = "同步冲突"
        let rows = page.items.map { row in
            let label = (Self.scopes[row.scope] ?? row.scope) + " · " + row.reference
            let detail = "本机 · \(row.local.summary)\n\(remoteName) · \(row.remote.summary)"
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
            summary(current),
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
            Item("采用" + remoteName) { [weak self] in self?.resolve(row, keepLocal: false, offset: page.offset) },
            Item("返回冲突列表") { [weak self] in self?.showConflicts(current, page) }
        ]
        sections = [summary(current), Section("", [Item(label, detail)]), Section("", actions)]
        UIAccessibility.post(notification: .screenChanged, argument: nil)
    }

    private func resolve(_ row: LifeCloudConflict, keepLocal: Bool, offset: Int) {
        guard generation == Native.generation else { refresh(); return }
        let action = keepLocal ? "保留本机" : "采用" + remoteName
        let target = keepLocal ? remoteName : "本机"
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
}
