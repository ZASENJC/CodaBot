import CryptoKit
import UIKit

struct HistoryDraft: Encodable {
    let file: String
    let text: String
    let attachments: [String]
}

struct HistoryDrafts: Encodable {
    let local: [HistoryDraft]
    let remote: [HistoryDraft]
    let collection: [[LifeEntry]]
}

extension ClientClearResult {
    var summary: String {
        let done = completed.isEmpty ? "尚无已确认完成的步骤" : "已完成「" + completed.joined(separator: "、") + "」"
        return done + "\n待处理或复核「" + pending.joined(separator: "、") + "」"
    }
}

private struct PhoneHistory: Encodable {
    let device: String
    let drafts: HistoryDrafts
    let queue: LifeQueue.Snapshot?
    let notices: LifeNotifications.Snapshot

    // 只有摘要随请求发往进程内宿主，草稿和通知内容留在 UIKit。
    func stamp() throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        return SHA256.hash(data: try encoder.encode(self)).map { String(format: "%02x", $0) }.joined()
    }
}

final class HistoryClearPage: ListPage {
    private let root: RootTabs
    private let close: (Bool) -> Void
    private let generation = Native.generation
    private var ticket: String?
    private var operation = UUID()
    private enum Execution { case idle, checking, committing, committed }
    private var execution = Execution.idle
    private var unresolvedCommit: String?
    private var exporting = false
    private var closed = false
    private weak var finalAlert: UIAlertController?

    init(root: RootTabs, close: @escaping (Bool) -> Void) {
        self.root = root
        self.close = close
        super.init("核对本机清理范围")
        navigationItem.leftBarButtonItem = UIBarButtonItem(title: "取消", primaryAction: touchAction { [weak self] _ in
            self?.leave()
        })
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationController?.isModalInPresentation = true
        NotificationCenter.default.addObserver(self, selector: #selector(interrupt),
                                               name: UIApplication.willResignActiveNotification, object: nil)
        root.reviewHistory(true)
        preview()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if !closed && (isBeingDismissed || navigationController?.isBeingDismissed == true) {
            closed = true
            if execution != .idle {
                operation = UUID()
                return
            }
            abandon()
            endReview(finished: false)
        }
    }

    private func abandon() {
        operation = UUID()
        if let ticket {
            self.ticket = nil
            Task { _ = try? await BotContinuity.localHistory("cancel", ticket: ticket) }
        }
    }

    @objc private func interrupt() {
        guard !exporting, !closed, unresolvedCommit == nil else { return }
        if execution != .idle {
            operation = UUID()
            return
        }
        abandon()
        finalAlert?.dismiss(animated: false)
        retry("确认已中断，请重新核对本机内容。")
    }

    private func leave(finished: Bool = false) {
        guard !closed, execution == .idle, unresolvedCommit == nil else { return }
        closed = true
        abandon()
        guard let presenter = navigationController?.presentingViewController else {
            endReview(finished: finished)
            return
        }
        presenter.dismiss(animated: true) { [self] in endReview(finished: finished) }
    }

    private func endReview(finished: Bool) {
        root.reviewHistory(false)
        // 预览会打断自动同步，取消后重新读取此前已提交的部分。
        if !finished, unresolvedCommit == nil, generation == Native.generation {
            Life.refreshAfterMerge()
        }
        close(finished)
    }

    private func retry(_ message: String) {
        sections = [Section("清理未完成", [Item("重新预览", symbol: "arrow.clockwise") { [weak self] in
            self?.preview()
        }], footer: message)]
        navigationItem.prompt = nil
        tableView.isUserInteractionEnabled = true
    }

    private func send(_ action: String, stamp: String, id: UUID) async throws -> ClientClearResult {
        try Task.checkCancellation()
        guard id == operation, UIApplication.shared.applicationState == .active else { throw CancellationError() }
        if action == "commit" { execution = .committing }
        let result = try await BotContinuity.localHistory(action, ticket: ticket, stamp: stamp)
        if action == "commit" { execution = .committed }
        if id != operation, action == "preview" || action == "confirm" {
            if let late = result.ticket { _ = try? await BotContinuity.localHistory("cancel", ticket: late) }
            throw CancellationError()
        }
        // 提交后即使已中断，也要用轮换后的票据解锁，由执行任务统一收尾。
        ticket = result.ticket
        if action != "finish" {
            guard id == operation, UIApplication.shared.applicationState == .active else { throw CancellationError() }
            guard ticket != nil else { throw ServiceError("请重新核对清理范围") }
        }
        return result
    }

    private func snapshot(queue: LifeQueue.Snapshot?) async throws -> PhoneHistory {
        let notices = await LifeNotifications.snapshot()
        guard let device = UserDefaults.standard.string(forKey: "device") else { throw ServiceError("无法核对本机标识") }
        return try PhoneHistory(device: device, drafts: root.historyDrafts(), queue: queue, notices: notices)
    }

    private func preview() {
        abandon()
        let id = operation
        sections = []
        navigationItem.prompt = "正在核对本机内容…"
        Task { [self] in
            do {
                let queue = try? await Task.detached { try LifeQueue.snapshot() }.value
                let phone = try await snapshot(queue: queue)
                let stamp = try phone.stamp()
                let result = try await send("preview", stamp: stamp, id: id)
                guard let scope = result.scope else { throw ServiceError("无法核对清理范围") }
                show(scope, phone: phone, progress: result, stamp: stamp)
            } catch {
                guard id == operation else { return }
                abandon()
                retry(error.localizedDescription)
            }
        }
    }

    private func cloudSection(_ scope: ClientClearScope) -> Section {
        let settings = scope.cloudSettings
        let channel = switch settings?.provider {
        case "coda": "Coda 云账户"
        case "icloud": "iCloud"
        case "off": "已关闭"
        default: "未知"
        }
        func authorization(_ enabled: Bool?) -> String {
            enabled.map { $0 ? "已授权" : "未授权" } ?? "未知"
        }
        let pending = scope.unsyncedCloudItems.map { "\($0) 项" } ?? "未知"
        return Section("生活云同步 · 本机记录", [
            Item("同步渠道", channel, symbol: "cloud"),
            Item("生活记忆", authorization(settings?.preferences)),
            Item("钱包配置", authorization(settings?.wallets)),
            Item("完整账单", authorization(settings?.entries)),
            Item("原始截图与附件", authorization(settings?.attachments)),
            Item("本机尚未确认上传的变更", pending, symbol: "exclamationmark.triangle")
        ], footer: "仅按本机回执统计已授权类别，含删除标记。未联网核对当前云账户和云端副本。")
    }

    private func show(_ scope: ClientClearScope, phone: PhoneHistory, progress: ClientClearResult, stamp: String) {
        navigationItem.prompt = nil
        let drafts = phone.drafts
        let draftFiles = (drafts.local + drafts.remote).reduce(0) { $0 + $1.attachments.count }
        let pending = scope.unsyncedRecords.map { "\($0) 条" } ?? "未知"
        let records: String
        if let total = scope.records, let ledger = scope.ledgerRecords {
            records = "账本 \(ledger) 条，其他生活记录 \(total - ledger) 条"
        } else {
            records = scope.records.map { "共 \($0) 条，账本与其他生活记录各自数量未知" }
                ?? "旧快照无法完整读取，记录数量未知"
        }
        let attachments = scope.attachments.map { "\($0) 个不同附件" } ?? "附件数量未知"
        let primary = scope.primary.map { "主工作机 · \($0.prefix(8))" } ?? "未绑定主工作机"
        let queue = phone.queue
        var groups = [
            Section("当前账号与设备", [
                Item(scope.account, scope.device),
                Item(primary, "生活直连同步" + (scope.lifeSync ? "已开启" : "已关闭"))
            ]),
            cloudSection(scope),
            Section("仅存本机或未同步的内容", [
                Item("本机未获主工作机确认的生活记录", pending, symbol: "exclamationmark.triangle"),
                Item("未同步会话、附件和仅存本机的副本", "数量未知，清理后可能无法找回"),
                Item("未发送的对话草稿", "本机 \(drafts.local.count) 份，电脑会话在本机的草稿 \(drafts.remote.count) 份，草稿附件 \(draftFiles) 个"),
                Item("待收纳", queue.map { "共享队列 \($0.pending) 项" } ?? "共享队列数量未知"),
                Item("未保存的收纳记录", "\(drafts.collection.reduce(0) { $0 + $1.count }) 条，其他未保存内容数量未知")
            ]),
            Section("本机删除范围", [
                Item("会话与聊天附件", "\(scope.sessions) 个会话文件，\(scope.chatAttachments) 个聊天附件"),
                Item("角色登记与 Bot 私有数据", "\(scope.roles) 项登记，\(scope.privateStores) 个私有目录"),
                Item("Bot 私有记忆", "清理 \(scope.privateMemories) 条，保留主人的通用记忆（owner）"),
                Item("主账及其他生活记录", records + "，" + attachments),
                Item("子钱包、规则与账单关联", "子钱包 \(scope.wallets.map(String.init) ?? "未知") 个，规则版本 \(scope.walletVersions.map(String.init) ?? "未知") 个，关联 \(scope.walletLinks.map(String.init) ?? "未知") 条"),
                Item("自定义分类与生活偏好", "分类 \(scope.categories.map(String.init) ?? "未知") 项，偏好 \(scope.preferences.map(String.init) ?? "未知") 项"),
                Item("学习反馈和可撤销记录", "反馈 \(scope.feedback.map(String.init) ?? "未知") 条，撤销 \(scope.undoRecords.map(String.init) ?? "未知") 条"),
                Item("生活通知", "待发送 \(phone.notices.pending.count) 条，已送达 \(phone.notices.delivered.count) 条"),
                Item("组件汇总", queue.map { "\($0.overview) 份" } ?? "数量未知"),
                Item("接力绑定、同步游标与列表缓存", "\(scope.bindings) 份绑定，\(scope.cursors) 份对话同步游标")
            ], footer: "电脑历史、其他设备原件、云端副本和已复制到系统应用的内容保留。重新授权后，对端副本可能再次同步到本机。")
        ]
        if !progress.pending.isEmpty {
            groups.insert(Section("上次清理中断", [], footer: progress.summary), at: 0)
        }
        groups.append(Section("先保存账单", [
            Item("导出 CSV 账单", symbol: "square.and.arrow.up") { [weak self] in self?.exportBills() }
        ], footer: "导出无冲突的账单及其表格字段，包含待确认交易。原始附件、规则、偏好、其他生活记录和对话需另行保存。返回后重新核对范围。"))
        var actions = [Item("返回并保留本机内容", symbol: "arrow.backward") { [weak self] in self?.leave() }]
        if let queue {
            actions.append(Item("已核对以上范围，继续", symbol: "chevron.forward") { [weak self] in
                self?.confirmScope(scope, stamp: stamp, queue: queue)
            })
        } else {
            actions.append(Item("共享目录不可读，重新核对", symbol: "arrow.clockwise") { [weak self] in self?.preview() })
        }
        groups.append(Section("", actions))
        sections = groups
        tableView.isUserInteractionEnabled = true
    }

    private func exportBills() {
        abandon()
        exporting = true
        tableView.isUserInteractionEnabled = false
        shareLifeExport("csv") { [weak self] in
            guard let self, !closed else { return }
            exporting = false
            preview()
        }
    }

    private func confirmScope(_ scope: ClientClearScope, stamp: String, queue: LifeQueue.Snapshot) {
        let id = operation
        tableView.isUserInteractionEnabled = false
        Task { [self] in
            do {
                _ = try await send("confirm", stamp: stamp, id: id)
                let records = scope.records.map { "\($0) 条生活记录" } ?? "生活记录（数量未知）"
                let attachments = scope.attachments.map { "\($0) 个生活附件" } ?? "生活附件（数量未知）"
                let message = """
                \(scope.account)
                \(scope.device)

                将删除本机的 \(scope.sessions) 个会话文件、\(scope.privateMemories) 条 Bot 私有记忆、\(records)、\(attachments)，以及聊天附件、角色登记、Bot 私有目录、钱包规则和偏好、草稿、共享队列、生活通知、组件汇总和接力数据。主人的通用记忆（owner）会保留。仅存本机的内容无法从应用恢复。
                """
                let alert = UIAlertController(title: "清理不可撤销", message: message, preferredStyle: .alert)
                let cancel = dialogAction(title: "取消", style: .cancel) { [weak self] _ in self?.leave() }
                alert.addAction(cancel)
                alert.addAction(dialogAction(title: "清理本机历史并退出", style: .destructive) { [weak self] _ in
                    self?.execute(queue, stamp: stamp, id: id)
                })
                alert.preferredAction = cancel
                finalAlert = alert
                present(alert, animated: true)
            } catch {
                guard id == operation else { return }
                abandon()
                retry(error.localizedDescription)
            }
        }
    }

    private func cancelAndReadProgress() async -> ClientClearResult? {
        let current = ticket
        ticket = nil
        let commit = execution == .committing ? current : nil
        // 请求层会拒绝已取消的任务。独立收尾，先归还票据再读进度。
        return await Task {
            if let current { _ = try? await BotContinuity.localHistory("cancel", ticket: current) }
            return try? await BotContinuity.localHistory("status", ticket: commit)
        }.value
    }

    private func checkCommit() {
        guard let commit = unresolvedCommit, execution == .idle else { return }
        execution = .checking
        Task { [self] in
            defer { execution = .idle }
            guard let result = try? await BotContinuity.localHistory("status", ticket: commit) else {
                navigationItem.prompt = "本机进度暂时不可用，请稍后核对"
                return
            }
            unresolvedCommit = nil
            if !result.completed.isEmpty { root.resetAfterHistoryClear() }
            navigationItem.leftBarButtonItem?.isEnabled = true
            retry(result.pending.isEmpty ? "本次清理未提交，草稿已保留。" : result.summary)
        }
    }

    private func execute(_ queue: LifeQueue.Snapshot, stamp: String, id: UUID) {
        guard operation == id, execution == .idle else { return }
        execution = .checking
        navigationItem.leftBarButtonItem?.isEnabled = false
        Task { [self] in
            var failure: String?
            var progress: ClientClearResult?
            do {
                try Native.beginHistoryClear()
                defer { Native.clearingHistory = false }
                navigationItem.prompt = "正在复核本机内容…"
                let lock: LifeQueue.Reservation
                do { lock = try await Task.detached { try LifeQueue.reserve(queue) }.value }
                catch { throw ServiceError("共享队列已变化或暂时不可用，请重新预览") }
                defer { withExtendedLifetime(lock) {} }
                let phone = try await snapshot(queue: queue)
                guard try phone.stamp() == stamp else { throw ServiceError("草稿或通知已变化，请重新预览") }
                navigationItem.prompt = "正在清理本机记录和附件…"
                _ = try await send("commit", stamp: stamp, id: id)
                navigationItem.prompt = "正在清理共享队列与组件…"
                try lock.clear()
                LifeSnapshot.clear()
                _ = try await send("queue", stamp: stamp, id: id)
                navigationItem.prompt = "正在清理生活通知…"
                try await LifeNotifications.clearLocal(phone.notices)
                navigationItem.prompt = "正在退出登录…"
                _ = try await send("finish", stamp: stamp, id: id)
            } catch {
                let commit = execution == .committing ? ticket : nil
                progress = await cancelAndReadProgress()
                if progress == nil { unresolvedCommit = commit }
                var message = error is CancellationError ? "操作已中断，请重新核对。" : error.localizedDescription
                if let progress, !progress.pending.isEmpty { message += "\n" + progress.summary }
                if progress == nil { message += "\n进度未知，请回到设置重新核对。" }
                failure = message
            }
            // 仅使用本次确认的进度。状态未知时，保留草稿并遮住旧页面，等本人核对。
            if execution == .committed || (execution == .committing && progress?.completed.isEmpty == false) {
                root.resetAfterHistoryClear()
            }
            execution = .idle
            if unresolvedCommit != nil && !closed {
                navigationItem.prompt = "尚未取得本次清理结果"
                sections = [Section("核对清理进度", [
                    Item("查询本次清理结果", symbol: "arrow.clockwise") { [weak self] in self?.checkCommit() }
                ], footer: "核对后返回。查询只读取本次进度。")]
                tableView.isUserInteractionEnabled = true
                return
            }
            navigationItem.leftBarButtonItem?.isEnabled = true
            if closed {
                endReview(finished: failure == nil)
            } else if let failure {
                retry(failure)
            } else {
                leave(finished: true)
            }
        }
    }
}
