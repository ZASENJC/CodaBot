import AppIntents
import CryptoKit
import Foundation

struct LifeCaptureIntent: AppIntent {
    static let title: LocalizedStringResource = "一句话记录"
    static let description = IntentDescription("把文字直接记到本机生活账本、备忘录或提醒。")
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication
    @Parameter(title: "内容", requestValueDialog: "要记下什么？")
    var text: String

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        try await Native.start()
        let request = LifeCommand(action: "capture", requestId: UUID().uuidString, text: text, origin: "shortcut")
        let result = try await Life.run(request)
        await LifeNotifications.refresh(request: result.items.contains { $0.kind == "reminder" }).value
        return .result(dialog: "已记录 \(result.total) 条")
    }
}

struct LifeExpenseIntent: AppIntent {
    static let title: LocalizedStringResource = "快速记账"
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication
    @Parameter(title: "项目", requestValueDialog: "买了什么？")
    var subject: String
    @Parameter(title: "支出金额", requestValueDialog: "花了多少钱？")
    var amount: Double
    @Parameter(title: "账户")
    var account: String?
    @Parameter(title: "交易标识")
    var transaction: String?
    @Parameter(title: "交易渠道")
    var channel: String?

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        try await Native.start()
        guard amount.isFinite, amount > 0, amount <= 9_999_999_999.99,
              abs(amount * 100 - (amount * 100).rounded()) < 0.001 else {
            throw ServiceError("请输入有效金额，最多两位小数。")
        }
        var item = LifeEntry(kind: "expense", title: subject, at: Life.millis(Date()))
        item.cents = Int((amount * 100).rounded())
        item.account = account?.trimmed.nilIfEmpty
        item.transactionId = transaction?.trimmed.nilIfEmpty
        item.channel = channel?.trimmed.nilIfEmpty
        if item.channel == nil, let name = item.account, ["微信", "微信支付", "支付宝"].contains(name) {
            item.channel = name
        }
        var key = item.transactionId ?? UUID().uuidString
        if let source = item.channel { key = source + "\u{0}" + key }
        let id = SHA256.hash(data: Data(key.utf8)).map { String(format: "%02x", $0) }.joined()
        let result = try await Life.run(LifeCommand(action: "save", items: [item], requestId: "shortcut-" + id, origin: "shortcut"))
        await LifeSnapshot.refresh()
        let message: IntentDialog = result.items.isEmpty ? "已经记录过这笔支出"
            : result.items.first?.pending == true ? "已保存为待确认账单" : "已记入本机账本"
        return .result(dialog: message)
    }
}

struct LifeShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: LifeCaptureIntent(), phrases: ["用 \(.applicationName) 记一下", "在 \(.applicationName) 添加提醒"],
                    shortTitle: "一句话记录", systemImageName: "square.and.pencil")
        AppShortcut(intent: LifeExpenseIntent(), phrases: ["用 \(.applicationName) 记账"],
                    shortTitle: "快速记账", systemImageName: "creditcard")
    }
}
