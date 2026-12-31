import UIKit

/// 手机与主工作机之间的生活直连。规则冲突在这里选择，结果随下次同步送到电脑。
final class LifeDirectPage: LifeSyncPage {
    private let writer = LifeWriter()
    private var device: LifePeer?
    /// 比较校验码期间定时询问电脑是否已确认。
    private var checking: Task<Void, Never>?
    /// 核对因出错停下后，等本人再点才继续。
    private var halted = false
    override var remoteName: String { "电脑" }

    init(changed: @escaping () -> Void) { super.init("设备直连", changed: changed) }
    required init?(coder: NSCoder) { nil }

    deinit { checking?.cancel() }

    override func viewWillAppear(_ animated: Bool) {
        halted = false
        super.viewWillAppear(animated)
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        checking?.cancel()
        checking = nil
    }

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
        if current.conflicts > 0 && current.conflictPage == nil {
            rows.append(Item("有 \(current.conflicts) 项规则冲突待选择", "查看冲突", symbol: "exclamationmark.triangle") { [weak self] in
                self?.loadConflicts(0)
            })
        }
        return Section("主工作机", rows)
    }

    private func state(_ device: LifePeer) -> String {
        guard device.enabled else { return "未开启" }
        if device.waiting == true { return "请在电脑「设置 → 设备互联」也确认校验码" }
        guard device.verified == true else { return "核对这台电脑后开始同步" }
        let last = device.lastSync.map { "上次同步 " + Life.date($0).formatted(date: .abbreviated, time: .shortened) } ?? "尚未同步"
        return device.pending == true ? "待同步 · " + last : last
    }

    override func showSettings() {
        title = "设备直连"
        guard let status, let device else { sections = []; return }
        var actions = [Item(device.enabled ? "停止设备直连" : "开启设备直连") { [weak self] in self?.toggle(device) }]
        if device.enabled && device.verified == true {
            actions.insert(Item("立即同步", symbol: "arrow.triangle.2.circlepath") { [weak self] in self?.synchronize(device) }, at: 0)
        }
        let steps = device.enabled && device.verified != true ? [comparison(device)] : []
        sections = [summary(status)] + steps + [Section("", actions,
            footer: "数据只在自己的设备上，服务器没有备份。传送时在两台设备上加密，接力只能看到密文。两端都开启后，双向交换全部生活记录、原件、固定偏好、分类、账户和子钱包，包括换号前留在本机的内容。后续删除也会同步。\n有变化且两端都在线时自动同步。电脑离线时只在本机标记待同步。直连与 iCloud 同步分别授权。")]
        // 离开后再回来时，接着等上次没完成的核对。
        if checking == nil && !halted && (device.code != nil || device.waiting == true) { check(device, restart: false) }
    }

    /// 两端比较同一个校验码。电脑也确认后才开始同步。
    private func comparison(_ device: LifePeer) -> Section {
        guard let code = device.code else {
            let title = device.waiting == true ? "重新核对" : "核对这台电脑"
            return Section("核对电脑", [Item(title, symbol: "lock.shield") { [weak self] in self?.check(device, restart: true) }],
                footer: "两端比较同一个校验码，确认对面就是自己的设备。以后每次同步都会验明身份并加密。\n核对后同步的内容除记录和原件外，还包括固定偏好、用途别名、自定义分类、账户名称、子钱包及规则，以及单笔加入或排除。")
        }
        return Section("校验码", [
            Item(code, symbol: "lock.shield"),
            Item("一致") { [weak self] in self?.decide(device, accepted: true) },
            Item("不一致") { [weak self] in self?.decide(device, accepted: false) }
        ], footer: "先和电脑「设置 → 设备互联」显示的数字逐位比较，完全相同再点一致。两边都要确认。")
    }

    private func check(_ device: LifePeer, restart: Bool) {
        checking?.cancel()
        halted = false
        checking = Task { [weak self] in
            var command = LifeCommand(action: "directCheck", peer: device.id, confirmed: restart)
            var ongoing = !restart
            while !Task.isCancelled {
                do {
                    let result = try await Life.run(command)
                    guard let self, let current = result.peers?.first, !Task.isCancelled else { return }
                    self.device = current
                    navigationItem.prompt = nil
                    guard current.code != nil || current.waiting == true else {
                        checking = nil
                        if current.verified == true { TouchFeedback.play(.success, from: self) }
                        refresh()
                        return
                    }
                    showSettings()
                    ongoing = true
                } catch {
                    guard let self, !Task.isCancelled else { return }
                    // 暂时连不上时接着等，宿主保留着这次核对。其他错误停下，由本人重新开始。
                    guard ongoing, let failure = error as? ServiceError, failure.status >= 500 else {
                        checking = nil
                        halted = true
                        showError(error)
                        refresh()
                        return
                    }
                    navigationItem.prompt = "电脑没有连接，正在重试"
                }
                command.confirmed = nil
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func decide(_ device: LifePeer, accepted: Bool) {
        checking?.cancel()
        checking = nil
        performTask { [weak self] in
            // 选定后由刷新带出最新状态，还在等电脑时继续询问。
            defer { self?.refresh() }
            _ = try await Life.run(LifeCommand(action: "directTrust", text: device.code, peer: device.id, enabled: accepted))
            guard accepted else {
                throw ServiceError("校验码不一致，可能有人在中间冒充，已停止核对。如果电脑上已经确认，请在那里撤销这台手机。")
            }
        }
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
        let message = device.enabled ? "两端保留已有数据。请在电脑上也停止，尚未选择的规则冲突以各自本机的版本为准。"
            : "主工作机也开启后开始交换，已有的历史内容会一起合并。"
        confirm(action + "设备直连？", message, button: action, destructive: device.enabled) { [weak self] in
            self?.performTask { [weak self] in
                _ = try await self?.writer.run(LifeCommand(action: "peers", peer: device.id, enabled: !device.enabled))
                self?.refresh()
            }
        }
    }
}
