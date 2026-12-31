import UIKit

/// 手机与主工作机之间的生活直连。规则冲突在这里选择，结果随下次同步送到电脑。
final class LifeDirectPage: LifeSyncPage {
    private let writer = LifeWriter()
    private var device: LifePeer?
    override var remoteName: String { "电脑" }

    init(changed: @escaping () -> Void) { super.init("设备直连", changed: changed) }
    required init?(coder: NSCoder) { nil }

    /// 每次先核对绑定和开关。没有开启时宿主不返回直连状态。
    override func fetch(_ command: LifeCommand) async throws -> LifeResult {
        var result = try await Life.run(LifeCommand(action: "peers"))
        guard let device = result.peers?.first else { throw ServiceError("请先绑定主工作机") }
        self.device = device
        guard device.enabled else {
            let off = LifeCloudSettings(provider: "off", preferences: false, wallets: false, entries: false, attachments: false)
            result.cloudStatus = LifeCloudStatus(settings: off, icloudVisible: false, icloudAvailable: false, scopes: [], conflicts: 0)
            return result
        }
        var command = command
        command.peer = device.id
        return try await Life.run(command)
    }

    override func summary(_ current: LifeCloudStatus) -> Section {
        guard let device else { return Section("", []) }
        var rows = [Item(device.name, state(device), symbol: "desktopcomputer")]
        if let note = device.note { rows.append(Item(note, symbol: "exclamationmark.triangle")) }
        if device.enabled && !current.settings.preferences {
            rows.append(Item("固定偏好已停止直连", "清空本机偏好后停止。重新开启直连后恢复同步。", symbol: "exclamationmark.triangle"))
        }
        if current.conflicts > 0 && current.conflictPage == nil {
            rows.append(Item("有 \(current.conflicts) 项规则冲突待选择", "查看冲突", symbol: "exclamationmark.triangle") { [weak self] in
                self?.loadConflicts(0)
            })
        }
        return Section("主工作机", rows)
    }

    private func state(_ device: LifePeer) -> String {
        guard device.enabled else { return "未开启" }
        let last = device.lastSync.map { "上次同步 " + Life.date($0).formatted(date: .abbreviated, time: .shortened) } ?? "尚未同步"
        return device.pending == true ? "待同步 · " + last : last
    }

    override func showSettings() {
        title = "设备直连"
        guard let status, let device else { sections = []; return }
        var actions = [Item(device.enabled ? "停止设备直连" : "开启设备直连") { [weak self] in self?.toggle(device) }]
        if device.enabled {
            actions.insert(Item("立即同步", symbol: "arrow.triangle.2.circlepath") { [weak self] in self?.synchronize(device) }, at: 0)
        }
        sections = [summary(status), Section("", actions,
            footer: "数据只在自己的设备上，服务器没有备份。两端都开启后，双向交换全部生活记录、原件、固定偏好、分类、账户和子钱包，包括换号前留在本机的内容。后续删除也会同步。\n有变化且两端都在线时自动同步。电脑离线时只在本机标记待同步。直连与 iCloud 同步分别授权。")]
    }

    private func synchronize(_ device: LifePeer) {
        navigationItem.prompt = "正在同步"
        performTask { [weak self] in
            defer { self?.navigationItem.prompt = nil; self?.refresh() }
            _ = try await Life.run(LifeCommand(action: "directSync", peer: device.id))
            if let page = self { TouchFeedback.play(.success, from: page) }
        }
    }

    private func toggle(_ device: LifePeer) {
        let action = device.enabled ? "停止" : "开启"
        let message = device.enabled ? "两端保留已有数据。尚未选择的规则冲突以各自本机的版本为准。"
            : "主工作机也开启后开始交换，已有的历史内容会一起合并。"
        confirm(action + "设备直连？", message, button: action, destructive: device.enabled) { [weak self] in
            self?.performTask { [weak self] in
                _ = try await self?.writer.run(LifeCommand(action: "peers", peer: device.id, enabled: !device.enabled))
                self?.refresh()
            }
        }
    }
}
