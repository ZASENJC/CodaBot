import UIKit
import UserNotifications

struct ReceiptNotice {
    static let prefix = "life.receipt."
    static let category = "lifeReceipt"
    static let editOnly = "lifeReceiptEdit"
    static let changed = Notification.Name("lifeReceiptChanged")
    private static let edit = "editReceipt"
    private static let undo = "undoReceipt"

    static var categories: Set<UNNotificationCategory> {
        let editAction = UNNotificationAction(identifier: edit, title: "编辑账单",
                                              options: [.authenticationRequired, .foreground])
        let undoAction = UNNotificationAction(identifier: undo, title: "撤销本次记账",
                                              options: [.authenticationRequired, .foreground, .destructive])
        return [
            UNNotificationCategory(identifier: category, actions: [editAction, undoAction], intentIdentifiers: [], options: []),
            UNNotificationCategory(identifier: editOnly, actions: [editAction], intentIdentifiers: [], options: [])
        ]
    }

    private let id: String
    private let revision: String
    private let batch: String?
    @MainActor private static var opened: String?

    init?(_ response: UNNotificationResponse) {
        let request = response.notification.request
        let content = request.content
        guard request.trigger == nil, [Self.category, Self.editOnly].contains(content.categoryIdentifier),
              [UNNotificationDefaultActionIdentifier, Self.edit, Self.undo].contains(response.actionIdentifier),
              let id = content.userInfo["id"] as? String, UUID(uuidString: id) != nil,
              request.identifier == Self.prefix + id,
              let revision = content.userInfo["revision"] as? String, !revision.isEmpty else { return nil }
        self.id = id
        self.revision = revision
        batch = response.actionIdentifier == Self.undo ? (content.userInfo["undoId"] as? String)?.nilIfEmpty : nil
    }

    @MainActor
    func open() {
        // 新建场景和通知代理都可能收到同一个响应。
        let key = id + "." + revision
        guard !Native.clearingHistory, Self.opened != key else { return }
        Self.opened = key
        LifeLaunch.open(.overview, id: id, undo: batch == nil ? nil : self)
    }

    @MainActor
    func confirmUndo(on root: RootTabs) {
        guard let batch else { return }
        root.performTask { [weak root] in
            let result = try await Life.run(LifeCommand(action: "list", query: id))
            guard let item = result.items.first(where: { $0.id == id && $0.revision == revision }) else {
                LifeLaunch.open(.overview, id: id)
                return
            }
            guard let root else { return }
            var front: UIViewController = root
            while let next = front.presentedViewController { front = next }
            let detail = [item.title, item.cents.map(Life.money)].compactMap { $0 }.joined(separator: " · ")
            front.confirm("撤销本次记账？", detail + "\n将一起撤销本批次的关联，开启同步后会同步到其他设备。",
                          button: "撤销", destructive: true) { [weak front] in
                front?.performTask {
                    do {
                        let command = LifeCommand(action: "undo", items: [item], requestId: UUID().uuidString, text: batch)
                        _ = try await Life.run(command)
                        LifeNotifications.refresh()
                        NotificationCenter.default.post(name: Self.changed, object: nil)
                    } catch let error as ServiceError where error.status == 409 || error.status == 404 {
                        LifeLaunch.open(.overview, id: id)
                    }
                }
            }
        }
    }
}
