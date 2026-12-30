import EventKit
import EventKitUI
import UIKit
import UserNotifications

@MainActor
enum LifeNotifications {
    private static var current: Task<Void, Never>?
    private static let prefix = "life."

    struct Snapshot: Encodable, Equatable {
        let pending: [String]
        let delivered: [String]
    }

    static func snapshot() async -> Snapshot {
        await current?.value
        let center = UNUserNotificationCenter.current()
        let pending = await center.pendingNotificationRequests().map(\.identifier).filter { $0.hasPrefix(prefix) }
        let delivered = await center.deliveredNotifications().map { $0.request.identifier }.filter { $0.hasPrefix(prefix) }
        return Snapshot(pending: pending.sorted(), delivered: delivered.sorted())
    }

    static func clearLocal(_ expected: Snapshot) async throws {
        let center = UNUserNotificationCenter.current()
        let targets = Array(Set(expected.pending + expected.delivered))
        center.removePendingNotificationRequests(withIdentifiers: targets)
        center.removeDeliveredNotifications(withIdentifiers: targets)
        let remaining = await snapshot()
        guard remaining.pending.isEmpty, remaining.delivered.isEmpty else {
            throw ServiceError("仍有生活通知，请重新核对范围")
        }
    }

    static func receipt(_ item: LifeEntry, undoId: String?, showAmount: Bool, token: Data) async -> Bool {
        guard !Native.clearingHistory else { return false }
        let previous = current
        let task = Task {
            await previous?.value
            guard !Native.clearingHistory, (try? LifeQueue.begin()) == token else { return false }
            await LifeSnapshot.refresh()
            guard !Native.clearingHistory else { return false }
            NotificationCenter.default.post(name: ReceiptNotice.changed, object: nil)
            guard let id = item.id, let revision = item.revision else { return false }
            let center = UNUserNotificationCenter.current()
            let status = await center.notificationSettings().authorizationStatus
            guard !Native.clearingHistory, status == .authorized || status == .provisional else { return false }
            let content = UNMutableNotificationContent()
            content.title = item.pending == true ? "账单待确认" : "已记入主钱包"
            if showAmount, let cents = item.cents {
                content.body = item.pending == true ? Life.money(cents) : Life.label(item.kind) + " " + Life.money(cents)
            }
            content.categoryIdentifier = undoId == nil ? ReceiptNotice.editOnly : ReceiptNotice.category
            content.userInfo = ["id": id, "revision": revision, "undoId": undoId ?? ""]
            let request = UNNotificationRequest(identifier: ReceiptNotice.prefix + id, content: content, trigger: nil)
            do {
                try await center.add(request)
                return true
            } catch {
                return false
            }
        }
        current = Task { _ = await task.value }
        return await task.value
    }

    // 等待上一轮完成后再取快照，避免较早的调度覆盖编辑或删除。
    @discardableResult
    static func refresh(request: Bool = false, afterTurn: Bool = false) -> Task<Void, Never> {
        guard !Native.clearingHistory else { return Task {} }
        let previous = current
        let task = Task {
            await previous?.value
            guard !Native.clearingHistory else { return }
            await LifeSnapshot.refresh()
            let center = UNUserNotificationCenter.current()
            do {
                var status = await center.notificationSettings().authorizationStatus
                if status != .authorized && status != .provisional && !request && !afterTurn { return }
                let now = Life.millis(Date())
                let result = try await Life.run(LifeCommand(action: "alerts", start: now, end: now + 365 * 86400000, limit: 60))
                guard !Native.clearingHistory else { return }
                if status == .notDetermined && (request || afterTurn && !result.items.isEmpty) {
                    _ = try await center.requestAuthorization(options: [.alert, .sound])
                    status = await center.notificationSettings().authorizationStatus
                }
                guard status == .authorized || status == .provisional else {
                    if request { presentIssue("提醒已保存，请在系统设置中开启 Coda 通知。") }
                    return
                }
                let existing = await center.pendingNotificationRequests().filter {
                    $0.identifier.hasPrefix(prefix) && !$0.identifier.hasPrefix(ReceiptNotice.prefix)
                }
                var kept = Set<String>()
                let pending = Set(existing.map(\.identifier))
                for item in result.items {
                    guard !Native.clearingHistory else { return }
                    guard let id = item.id, let revision = item.revision else { continue }
                    let fire = item.at - (item.alert ?? 0) * 60000
                    let key = prefix + id + "." + revision + "." + String(fire)
                    kept.insert(key)
                    if pending.contains(key) { continue }
                    let content = UNMutableNotificationContent()
                    content.title = item.title
                    content.body = Life.date(item.at).formatted(date: .abbreviated, time: .shortened)
                    content.sound = .default
                    let interval = max(1, Life.date(fire).timeIntervalSinceNow)
                    let trigger = UNTimeIntervalNotificationTrigger(timeInterval: interval, repeats: false)
                    try await center.add(UNNotificationRequest(identifier: key, content: content, trigger: trigger))
                }
                guard !Native.clearingHistory else { return }
                center.removePendingNotificationRequests(withIdentifiers: Array(pending.subtracting(kept)))
            } catch {
                if request { presentIssue("记录已保存，系统通知安排失败。请在生活页面核对。") }
            }
        }
        current = task
        return task
    }

    private static func presentIssue(_ message: String) {
        guard !Native.clearingHistory else { return }
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
        var page = scene?.keyWindow?.rootViewController
        while let next = page?.presentedViewController { page = next }
        page?.showError(ServiceError(message))
    }
}

final class SystemAgenda: ListPage, EKEventEditViewDelegate {
    private let events: Bool
    private let store = EKEventStore()

    init(events: Bool) {
        self.events = events
        super.init(events ? "系统日历" : "系统提醒事项")
        source = { [weak self] in
            guard let self else { return [] }
            try await Self.authorize(store, events: events)
            if events {
                let start = Calendar.current.startOfDay(for: Date())
                let end = Calendar.current.date(byAdding: .month, value: 1, to: start) ?? start
                let predicate = store.predicateForEvents(withStart: start, end: end, calendars: nil)
                let entries = store.events(matching: predicate).sorted { $0.startDate < $1.startDate }
                return [Section("未来一个月", entries.map { event in
                    Item(event.title ?? "", event.startDate.formatted(), symbol: "calendar") { [weak self] in
                        self?.showEditor(event)
                    }
                })]
            }
            let predicate = store.predicateForReminders(in: nil)
            let rows: [EKReminder] = await withCheckedContinuation { continuation in
                _ = self.store.fetchReminders(matching: predicate) { continuation.resume(returning: $0 ?? []) }
            }
            return [false, true].map { completed in
                let items = rows.filter { $0.isCompleted == completed }.map { reminder in
                    Item(reminder.title ?? "", reminder.dueDateComponents?.date?.formatted() ?? "",
                         symbol: completed ? "checkmark.circle" : "circle") { [weak self] in self?.edit(reminder) }
                }
                return Section(completed ? "已完成" : "待办", items)
            }
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.rightBarButtonItem = buttonItem("plus", "新建") { [weak self] in
            guard let self else { return }
            performTask { [self] in
                try await Self.authorize(self.store, events: self.events)
                if self.events {
                    self.showEditor(EKEvent(eventStore: self.store))
                } else {
                    let reminder = EKReminder(eventStore: self.store)
                    reminder.calendar = self.store.defaultCalendarForNewReminders()
                    self.rename(reminder)
                }
            }
        }
    }

    private static func authorize(_ store: EKEventStore, events: Bool) async throws {
        let allowed: Bool
        if events { allowed = try await store.requestFullAccessToEvents() }
        else { allowed = try await store.requestFullAccessToReminders() }
        if !allowed { throw ServiceError(events ? "请允许访问系统日历" : "请允许访问系统提醒事项") }
    }

    static func copyEntry(_ item: LifeEntry) async throws {
        let store = EKEventStore()
        let event = item.kind == "event"
        try await authorize(store, events: event)
        let target: EKCalendarItem
        if event {
            let value = EKEvent(eventStore: store)
            guard let calendar = store.defaultCalendarForNewEvents, let end = item.until else { throw ServiceError("没有可写日历") }
            value.calendar = calendar
            value.startDate = Life.date(item.at)
            value.endDate = Life.date(end)
            target = value
        } else {
            let value = EKReminder(eventStore: store)
            guard let calendar = store.defaultCalendarForNewReminders() else { throw ServiceError("没有可写清单") }
            value.calendar = calendar
            value.dueDateComponents = Calendar(identifier: .gregorian).dateComponents([.calendar, .timeZone, .year, .month, .day, .hour, .minute], from: Life.date(item.at))
            target = value
        }
        target.title = item.title
        target.notes = item.body
        if let id = item.id, let bundle = Bundle.main.bundleIdentifier {
            target.url = URL(string: bundle + ".life://record/" + id)
        }
        let frequencies: [String: EKRecurrenceFrequency] = ["daily": .daily, "weekly": .weekly, "monthly": .monthly, "yearly": .yearly]
        if item.cycle == "monthly" || item.cycle == "yearly" {
            let day = Calendar(identifier: .gregorian).component(.day, from: Life.date(item.anchor ?? item.at))
            target.addRecurrenceRule(EKRecurrenceRule(recurrenceWith: .monthly, interval: item.cycle == "yearly" ? 12 : 1,
                daysOfTheWeek: nil, daysOfTheMonth: [NSNumber(value: day), -1], monthsOfTheYear: nil,
                weeksOfTheYear: nil, daysOfTheYear: nil, setPositions: [1], end: nil))
        } else if let frequency = frequencies[item.cycle ?? ""] {
            target.addRecurrenceRule(EKRecurrenceRule(recurrenceWith: frequency, interval: 1, end: nil))
        }
        if let value = target as? EKEvent { try store.save(value, span: .thisEvent) }
        if let value = target as? EKReminder { try store.save(value, commit: true) }
    }

    private func showEditor(_ event: EKEvent) {
        let edit = EKEventEditViewController()
        edit.eventStore = store
        edit.event = event
        edit.editViewDelegate = self
        present(edit, animated: true)
    }

    func eventEditViewController(_ controller: EKEventEditViewController, didCompleteWith action: EKEventEditViewAction) {
        controller.dismiss(animated: true)
        reload()
    }

    private func edit(_ reminder: EKReminder) {
        let options = UIAlertController(title: reminder.title, message: reminder.notes, preferredStyle: .alert)
        options.addAction(dialogAction(title: reminder.isCompleted ? "恢复" : "完成", style: .default) { [weak self] _ in
            self?.update(reminder) { reminder.isCompleted.toggle() }
        })
        options.addAction(dialogAction(title: "编辑标题", style: .default) { [weak self] _ in self?.rename(reminder) })
        options.addAction(dialogAction(title: "删除", style: .destructive) { [weak self] _ in
            guard let self else { return }
            confirm("删除系统提醒事项？", button: "删除", destructive: true) { [weak self] in
                guard let self else { return }
                do { try store.remove(reminder, commit: true); reload() } catch { showError(error) }
            }
        })
        options.addAction(dialogAction(title: "取消", style: .cancel))
        present(options, animated: true)
    }

    private func rename(_ reminder: EKReminder) {
        ask("提醒事项", value: reminder.title ?? "", button: "保存") { [weak self] title in
            guard !title.trimmed.isEmpty else { return }
            self?.update(reminder) { reminder.title = title }
        }
    }

    private func update(_ reminder: EKReminder, change: () -> Void) {
        guard reminder.calendar != nil else { showError(ServiceError("没有可写清单")); return }
        change()
        do { try store.save(reminder, commit: true); reload() }
        catch { store.reset(); reload(); showError(error) }
    }
}
