import UIKit
import WidgetKit

@MainActor
enum LifeLaunch {
    private static var pending: LifeDestination?
    private static var record: String?
    private static var undo: ReceiptNotice?

    static func route(_ url: URL) {
        guard let bundle = Bundle.main.bundleIdentifier, url.scheme == bundle + ".life",
              url.host == "record", url.pathComponents.count == 2, url.query == nil,
              let id = UUID(uuidString: url.lastPathComponent) else { return }
        open(.overview, id: id.uuidString.lowercased())
    }

    static func open(_ target: LifeDestination, id: String? = nil, undo: ReceiptNotice? = nil) {
        self.undo = undo
        record = id
        pending = target
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard let root = scenes.first(where: { $0.activationState == .foregroundActive })?.keyWindow?.rootViewController as? RootTabs
        else { return }
        present(on: root)
    }

    static func present(on root: RootTabs) {
        guard let action = pending, !root.reviewingHistory, root.viewIfLoaded?.window != nil else { return }
        let reference = record
        record = nil
        pending = nil
        if let notice = undo {
            undo = nil
            notice.confirmUndo(on: root)
            return
        }
        if root.presentedViewController == nil {
            if !root.hasCollectionDraft {
                root.showLife(action, id: reference)
                return
            }
            root.showLife()
        }
        // 保留未提交的收纳原件和表单，快捷入口临时呈现在上方。
        var front: UIViewController = root
        while let next = front.presentedViewController { front = next }
        if let navigation = front as? UINavigationController, let page = navigation.topViewController as? LifePage {
            page.open(action, id: reference)
        } else {
            let page = LifePage()
            page.startingAt = action
            page.startingRecord = reference
            front.sheet(page)
        }
    }
}

@MainActor
enum LifeSnapshot {
    private static var version = 0
    // 冷启动时场景可能先于根页面激活，首次取得汇总也要刷新锁屏时留下的空时间线。
    private static var needsReload = true

    static func refresh(force: Bool = false) async {
        guard !Native.clearingHistory else { return }
        needsReload = needsReload || force
        version += 1
        let current = version
        do {
            let token = try LifeQueue.begin()
            let review = try await Life.run(LifeCommand(action: "report", limit: 1))
            guard current == version, let overview = review.report?.overview else { return }
            if try LifeQueue.publish(overview, token: token) || needsReload {
                needsReload = false
                WidgetCenter.shared.reloadTimelines(ofKind: "lifeToday")
            }
        } catch {
            // 锁屏时受保护的共享目录可能不可读，下次进入前台再更新。
        }
    }

    static func clear() {
        version += 1
        WidgetCenter.shared.reloadTimelines(ofKind: "lifeToday")
    }
}

final class LifeReportPage: ListPage {
    let date = UIDatePicker()
    private var offset = 0
    private let select: (LifeEntry) -> Void

    init(select: @escaping (LifeEntry) -> Void) {
        self.select = select
        super.init("个人日报")
        date.datePickerMode = .date
        date.preferredDatePickerStyle = .compact
        date.minimumDate = Life.date(86400000)
        date.maximumDate = Life.date(4102244800000 - 86400000)
        date.accessibilityLabel = "回顾日期"
        date.addAction(UIAction { [weak self] _ in self?.offset = 0; self?.sections = []; self?.reload() }, for: .valueChanged)
        navigationItem.titleView = date
        source = { [weak self] in
            guard let self else { return [] }
            let response = try await Life.run(LifeCommand(action: "report", start: Life.millis(date.date), offset: offset, limit: 50))
            guard let report = response.report else { throw ServiceError("无法生成生活回顾") }
            let day = report.overview
            let summary = [
                Item("收入 " + Life.money(day.income), "净支出 " + Life.money(day.expense), symbol: "wallet.bifold"),
                Item("\(day.count) 条记录", "\(day.pending) 项待办", symbol: "checklist")
            ]
            var month = [
                Item("月收入", Life.money(report.monthlyIncome)),
                Item("月净支出", Life.money(report.monthlyExpense)),
                Item("计划续费", Life.money(report.recurring))
            ]
            if report.budget > 0 { month.append(Item("预算剩余", Life.money(report.budget - report.monthlyExpense))) }
            let rows = response.items.map { entry in
                Item(entry.title, Life.label(entry.kind), id: entry.id ?? "") { [weak self] in self?.select(entry) }
            }
            let categories = report.categories.map { bucket in Item(bucket.label, "\(bucket.count) 笔 · " + Life.money(bucket.cents)) }
            let months = report.months.map { bucket in
                Item(bucket.label, Life.money(bucket.cents)) { [weak self] in
                    guard let self, let start = bucket.start else { return }
                    self.date.date = Life.date(start)
                    self.offset = 0
                    self.sections = []
                    self.reload()
                }
            }
            var pages: [Item] = []
            if offset > 0 { pages.append(Item("上一页") { [weak self] in self?.offset -= 50; self?.reload() }) }
            if offset + rows.count < response.total { pages.append(Item("下一页") { [weak self] in self?.offset += 50; self?.reload() }) }
            return [Section("个人日报", summary), Section("当月收支", month), Section("分类净支出", categories),
                    Section("近六个月净支出", months), Section("当天记录", rows), Section("", pages)]
        }
    }
    required init?(coder: NSCoder) { nil }
}
