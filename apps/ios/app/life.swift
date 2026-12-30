import UIKit
import UniformTypeIdentifiers

enum Life {
    static let kinds = [
        ("expense", "支出"), ("income", "收入"), ("transfer", "转账"), ("refund", "退款"), ("budget", "预算"),
        ("note", "备忘录"), ("reminder", "提醒"), ("event", "日程"), ("later", "稍后处理"),
        ("subscription", "订阅"), ("deadline", "到期管理"), ("shopping", "购物清单"), ("parcel", "快递"),
        ("parking", "停车"), ("place", "地点收藏"), ("belonging", "物品"), ("voice", "语音收集箱"), ("scan", "扫描件")
    ]
    static let cycles = [("", "不重复"), ("daily", "每天"), ("weekly", "每周"), ("monthly", "每月"), ("yearly", "每年")]
    static let destinations = [("desktop", "打开电脑上的 Coda"), ("harness", "进入 Harness"), ("work", "进入 Work")]

    static func label(_ kind: String) -> String { kinds.first { $0.0 == kind }?.1 ?? kind }
    static func date(_ millis: Int) -> Date { Date(timeIntervalSince1970: Double(millis) / 1000) }
    static func millis(_ date: Date) -> Int { Int((date.timeIntervalSince1970 * 1000).rounded()) }
    static func money(_ value: Int) -> String { (Decimal(value) / 100).formatted(.currency(code: "CNY")) }
    static func isBill(_ kind: String) -> Bool { ["expense", "income", "transfer", "refund"].contains(kind) }
    static func run(_ command: LifeCommand) async throws -> LifeResult {
        try await API().typed(.life, body: command.fields())
    }
}

@MainActor
final class LifeWriter {
    private var saving = false
    private var previous: (body: Data, id: String)?

    static func encoded(_ value: some Encodable) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        return try encoder.encode(value)
    }

    func run(_ input: LifeCommand) async throws -> LifeResult {
        guard !saving else { throw ServiceError("正在保存") }
        saving = true
        defer { saving = false }
        var command = input
        let body = try Self.encoded(input)
        if previous?.body != body { previous = (body, input.requestId ?? UUID().uuidString) }
        command.requestId = previous?.id
        let result = try await Life.run(command)
        previous = nil
        return result
    }
}

final class LifePage: ListPage, UIDocumentPickerDelegate {
    var startingAt: LifeDestination?
    var startingRecord: String?
    private var related: LifeEntry?

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if let action = startingAt {
            startingAt = nil
            open(action, id: startingRecord)
            startingRecord = nil
        }
    }

    func open(_ target: LifeDestination, id: String? = nil) {
        if let id {
            performTask { [weak self] in
                let result = try await Life.run(LifeCommand(action: "list", query: id))
                guard let item = result.items.first(where: { $0.id == id }) else { throw ServiceError("记录已移除") }
                self?.edit(item)
            }
            return
        }
        switch target {
        case .overview: reload()
        case .capture:
            category = nil
            keyword = ""
            related = nil
            resetPage()
            capture()
        case .expense, .note, .reminder:
            let at = Date().addingTimeInterval(target == .reminder ? 3600 : 0)
            edit(LifeEntry(kind: target.rawValue, title: "", at: Life.millis(at)))
        }
    }
    private let period = UISegmentedControl(items: ["今日", "本月", "全部"])
    private var category: String?
    private var keyword = ""
    private var offset = 0
    private let writer = LifeWriter()
    private var filterButton = UIBarButtonItem()
    private var cloudRefresh: Task<Void, Never>?

    init() {
        super.init("生活")
        period.selectedSegmentIndex = 0
        source = { [weak self] in
            guard let self else { return [] }
            return try await rows()
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.titleView = period
        period.addAction(UIAction { [weak self] _ in self?.resetPage() }, for: .valueChanged)
        filterButton = UIBarButtonItem(image: icon("line.3.horizontal.decrease.circle"), menu: menu())
        filterButton.accessibilityLabel = "分类与操作"
        navigationItem.rightBarButtonItems = [filterButton]
        NotificationCenter.default.addObserver(self, selector: #selector(refreshInbox), name: UIApplication.didBecomeActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshInbox), name: ReceiptNotice.changed, object: nil)
    }

    @objc private func refreshInbox() {
        if navigationController?.viewIfLoaded?.window != nil { reload() }
    }

    private func refreshAfterCloud(awaitingSync: Bool) {
        reload()
        guard awaitingSync else { return }
        // 保存授权后宿主异步合并。即使马上返回，也在首轮启动后补刷一次。
        cloudRefresh?.cancel()
        cloudRefresh = Task { [weak self, generation = Native.generation] in
            do { try await Task.sleep(for: .seconds(6)) } catch { return }
            guard let self, generation == Native.generation, !Native.clearingHistory,
                  UIApplication.shared.applicationState == .active else { return }
            if navigationController?.topViewController === self && presentedViewController == nil { reload() }
            await LifeSnapshot.refresh()
        }
    }

    private func resetPage() {
        offset = 0
        filterButton.menu = menu()
        reload()
    }

    private func menu() -> UIMenu {
        let filters = ([("", "全部记录")] + Life.kinds).map { key, name in
            touchAction(.selection, title: name, state: key == (category ?? "") ? .on : .off) { [weak self] _ in
                self?.category = key.nilIfEmpty
                if !key.isEmpty && !Life.kinds.prefix(5).contains(where: { $0.0 == key }) { self?.period.selectedSegmentIndex = 2 }
                self?.resetPage()
            }
        }
        let exports = [("csv", "导出 CSV 账本"), ("xlsx", "导出 Excel 账本"), ("ics", "导出日历")].map { format, label in
            touchAction(title: label) { [weak self] _ in self?.download(format) }
        }
        return UIMenu(children: [
            UIMenu(title: "分类", children: filters),
            touchAction(title: "智能记账", image: icon("doc.text.viewfinder")) { [weak self] _ in
                self?.push(ReceiptPage { [weak self] item in self?.edit(item) })
            },
            touchAction(title: "云同步设置", image: icon("cloud")) { [weak self] _ in
                self?.push(LifeCloudPage { [weak self] awaitingSync in
                    self?.refreshAfterCloud(awaitingSync: awaitingSync)
                })
            },
            touchAction(title: "设备直连", image: icon("arrow.triangle.2.circlepath")) { [weak self] _ in self?.configureSync() },
            touchAction(title: "查找记录", image: icon("magnifyingglass")) { [weak self] _ in
                self?.ask("查找记录", value: self?.keyword ?? "", button: "查找") { text in
                    self?.keyword = text
                    self?.period.selectedSegmentIndex = 2
                    self?.resetPage()
                }
            },
            touchAction(title: "系统日历", image: icon("calendar")) { [weak self] _ in self?.push(SystemAgenda(events: true)) },
            touchAction(title: "系统提醒事项", image: icon("checklist")) { [weak self] _ in self?.push(SystemAgenda(events: false)) },
            touchAction(title: "导入账单", image: icon("square.and.arrow.down")) { [weak self] _ in self?.pickFile() },
            touchAction(title: "收纳附件", image: icon("paperclip")) { [weak self] _ in self?.pickAttachment() },
            UIMenu(title: "导出", children: exports)
        ])
    }

    private func rows() async throws -> [Section] {
        var command = LifeCommand(action: related == nil ? "list" : "related", text: related?.id,
                                  kind: category, query: keyword, offset: offset, limit: 50)
        if period.selectedSegmentIndex != 2,
           let interval = Calendar.current.dateInterval(of: period.selectedSegmentIndex == 0 ? .day : .month, for: Date()) {
            command.start = Life.millis(interval.start)
            command.end = Life.millis(interval.end)
        }
        let data = try await Life.run(command)
        try Task.checkCancellation()
        if data.total <= offset && offset > 0 {
            offset = max(0, (data.total - 1) / 50 * 50)
            return try await rows()
        }
        var quick = [
            Item("一句话记录", symbol: "text.bubble") { [weak self] in self?.capture() },
            Item("收纳截图", symbol: "photo") { [weak self] in self?.choosePhoto() },
            Item("语音记录", symbol: "mic") { [weak self] in
                self?.sheet(LifeVoice { [weak self] command in
                    guard let self else { throw CancellationError() }
                    try await self.commit(command)
                })
            },
            Item("扫描文档", symbol: "doc.viewfinder") { [weak self] in self?.scanDocument() },
            Item("新建记录", symbol: "plus") { [weak self] in self?.edit(nil) }
        ]
        quick.append(Item("日报与消费分析", symbol: "chart.bar") { [weak self] in
            self?.push(LifeReportPage { [weak self] item in self?.edit(item) })
        })
        quick.append(Item("账单分类与生活偏好", symbol: "tag") { [weak self] in
            self?.push(LifeCategoryPage { [weak self] in self?.reload() })
        })
        quick.append(Item("主钱包与子钱包", symbol: "wallet.bifold") { [weak self] in
            self?.push(LifeWalletPage { [weak self] entry in self?.edit(entry) })
        })
        if let related {
            quick.append(Item("清除关联筛选", related.title, symbol: "link") { [weak self] in
                self?.related = nil
                self?.resetPage()
            })
        }
        if let id = data.undoId {
            quick.append(Item("撤销上次操作", symbol: "arrow.uturn.backward") { [weak self] in
                self?.confirm("撤销最近一次更改？", "同批次记录、子钱包关联和对应的分类反馈将一起撤销。已开启生活同步的设备会收到记录变更。", button: "撤销") {
                    self?.apply(LifeCommand(action: "undo", text: id))
                }
            })
        }
        if !keyword.isEmpty {
            quick.append(Item("清除搜索", keyword, symbol: "xmark.circle") { [weak self] in
                self?.keyword = ""
                self?.resetPage()
            })
        }
        var summary = "收入 " + Life.money(data.income) + "    净支出 " + Life.money(data.expense)
        if data.budget > 0 { summary += "\n预算剩余 " + Life.money(data.budget - data.expense) }
        func row(_ item: LifeEntry) -> Item {
            let state = item.conflict == true ? "冲突副本 · " : item.pending == true ? "待确认 · " : ""
            let title = state + item.title + (item.cents.map { "    " + Life.money($0) } ?? "")
            let time = Life.date(item.at).formatted(date: .abbreviated, time: .shortened)
            let info = [Life.label(item.kind), item.code, item.address, item.category, item.subcategory,
                        item.counterparty, item.account, time, item.source].compactMap { $0 }.joined(separator: " · ")
            let symbol = item.pinned == true ? "pin.fill" : item.done == true ? "checkmark.circle.fill" : nil
            return Item(title, info, symbol: symbol, id: item.id ?? "") { [weak self] in self?.edit(item) }
        }
        let pendingBills = data.items.filter { $0.pending == true && $0.conflict != true }
        let items = data.items.filter { $0.pending != true || $0.conflict == true }.map(row)
        var pendingItems = pendingBills.map(row)
        if pendingItems.isEmpty && data.pendingCount > 0 {
            command.pending = true
            command.offset = 0
            command.limit = 1
            let pendingCommand = command
            pendingItems.append(Item("核对下一笔") { [weak self] in
                self?.performTask { [weak self] in
                    let next = try await Life.run(pendingCommand)
                    if let item = next.items.first { self?.edit(item) }
                    else { self?.reload() }
                }
            })
        }
        let pendingTitle = "待确认共 \(data.pendingCount) 笔 · \(Life.money(data.pendingCents))"
        var pages: [Item] = []
        if offset > 0 {
            pages.append(Item("上一页") { [weak self] in self?.offset -= 50; self?.reload() })
        }
        if offset + data.items.count < data.total {
            pages.append(Item("下一页") { [weak self] in self?.offset += 50; self?.reload() })
        }
        let pending = (try? LifeQueue.pending()) ?? []
        let shared = pending.enumerated().map { index, url in
            let date = try? url.resourceValues(forKeys: [.creationDateKey]).creationDate
            return Item("分享 \(index + 1)", date?.formatted() ?? "", symbol: "tray", id: url.lastPathComponent) { [weak self] in
                self?.openPending(url)
            }
        }
        return [Section(category.map(Life.label) ?? "生活", quick, footer: summary),
                Section(pendingTitle, pendingItems), Section("待收纳", shared),
                Section("共 \(data.total) 条记录", items), Section("", pages)]
    }

    private func configureSync() {
        performTask { [weak self] in
            let result = try await Life.run(LifeCommand(action: "peers"))
            guard let peer = result.peers?.first else { throw ServiceError("请先绑定主工作机") }
            let action = peer.enabled ? "停止" : "开启"
            let message = peer.enabled ? "两端保留已有记录和原件。" : "主工作机也开启后，前台直连会双向交换全部生活记录和原件，包括换号前留在本机的内容。后续删除也会同步。直连与云同步分别授权。"
            self?.confirm(action + "设备直连？", message, button: action) { [weak self] in
                self?.performTask { [weak self] in
                    _ = try await self?.writer.run(LifeCommand(action: "peers", peer: peer.id, enabled: !peer.enabled))
                    self?.navigationItem.prompt = "手机端已" + action + "设备直连"
                }
            }
        }
    }

    private func capture(_ text: String = "") {
        ask("一句话记录", value: text, button: "继续") { [weak self] input in
            guard let self, !input.trimmed.isEmpty else { return }
            let command = LifeCommand(action: "capture", text: input, kind: category)
            performTask { [weak self] in
                var preview = command
                preview.action = "preview"
                do {
                    let result = try await Life.run(preview)
                    guard let self, viewIfLoaded?.window != nil, presentedViewController == nil else { return }
                    if result.items.count == 1, let item = result.items.first, Life.isBill(item.kind) {
                        edit(item)
                    } else if result.items.contains(where: { Life.isBill($0.kind) }) {
                        let lines = result.items.map { item in
                            let state = item.pending == true ? "待确认" : item.category
                            return [Life.label(item.kind), item.title, item.cents.map(Life.money), state]
                                .compactMap { $0 }.joined(separator: " · ")
                        }
                        confirm("记录 \(result.items.count) 条？", lines.joined(separator: "\n"), button: "记录") { [weak self] in
                            self?.apply(command)
                        }
                    } else {
                        apply(command)
                    }
                } catch {
                    self?.navigationItem.prompt = error.localizedDescription
                    self?.capture(input)
                }
            }
        }
    }

    private func edit(_ item: LifeEntry?) {
        var entry = item ?? LifeEntry(kind: category ?? "expense", title: "", at: Life.millis(Date()))
        if entry.direction == "in" { entry.direction = "income" }
        if entry.direction == "out" { entry.direction = "expense" }
        if entry.pending == true, entry.id != nil,
           entry.imageDigest != nil || entry.receiptPage != nil || entry.receiptIssue != nil {
            let page = ReceiptReview(entry, edit: { [weak self] draft in
                self?.presentEditor(draft)
            }, discard: { [weak self, entry] in
                guard let self else { throw CancellationError() }
                try await commit(LifeCommand(action: "delete", items: [entry]))
            })
            (navigationController?.topViewController ?? self).sheet(page)
            return
        }
        if entry.kind == "subscription" && entry.cycle == nil { entry.cycle = "monthly" }
        presentEditor(entry)
    }

    private func presentEditor(_ entry: LifeEntry) {
        let page = LifeEditor(entry, direct: true) { [weak self] command in
            guard let self else { throw CancellationError() }
            try await commit(command)
        }
        page.related = { [weak self] reference in
            guard let self else { return }
            self.navigationController?.popToViewController(self, animated: true)
            self.category = nil
            self.keyword = ""
            self.related = reference
            self.period.selectedSegmentIndex = 2
            self.resetPage()
        }
        (navigationController?.topViewController ?? self).sheet(page)
    }

    private func commit(_ command: LifeCommand) async throws {
        let response = try await writer.run(command)
        reload()
        (navigationController?.topViewController as? LifeWalletPage)?.reload()
        (navigationController?.topViewController as? ReceiptPage)?.reload()
        LifeNotifications.refresh(request: response.items.contains { $0.alert != nil || $0.kind == "reminder" })
        if !response.conflicts.isEmpty {
            let message = "已保存，时间冲突：" + response.conflicts.joined(separator: "、")
            navigationItem.prompt = message
            UIAccessibility.post(notification: .announcement, argument: message)
        } else {
            navigationItem.prompt = command.action == "capture" ? "已记录 \(response.items.count) 条" : nil
        }
    }

    private func apply(_ command: LifeCommand) {
        performTask { [weak self] in
            do { try await self?.commit(command) }
            catch {
                if command.action == "capture" {
                    self?.navigationItem.prompt = error.localizedDescription
                    self?.capture(command.text ?? "")
                } else { throw error }
            }
        }
    }

    private func pickAttachment() {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.pdf, .jpeg, .png, .plainText, .wav, .mpeg4Audio], asCopy: true)
        picker.delegate = self
        present(picker, animated: true)
    }

    private func pickFile() {
        let types = [UTType.commaSeparatedText, UTType(filenameExtension: "xlsx")].compactMap { $0 }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        picker.delegate = self
        present(picker, animated: true)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first else { return }
        performTask { [weak self] in
            let bill = ["csv","xlsx"].contains(url.pathExtension.lowercased())
            let text = try await Task.detached {
                defer { try? FileManager.default.removeItem(at: url) }
                guard let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
                      size <= (bill ? 3 : 16) * 1024 * 1024 else { throw ServiceError("账单最多 3 MB，附件最多 16 MB") }
                return try Data(contentsOf: url).base64EncodedString()
            }.value
            if !bill {
                self?.review(LifeCommand(action: "suggest", upload: LifeUpload(name: url.lastPathComponent, content: text)))
                return
            }
            let result = try await Life.run(LifeCommand(format: url.pathExtension.lowercased(), action: "importPreview", text: text))
            self?.confirm("导入 \(result.total) 条账单？", "疑似重复 \(result.conflicts.count) 条", button: "全部导入") {
                self?.apply(LifeCommand(action: "save", items: result.items, origin: "import"))
            }
        }
    }

    private func download(_ format: String) {
        shareLifeExport(format, anchor: filterButton)
    }
}

extension UIViewController {
    func shareLifeExport(_ format: String, anchor: UIBarButtonItem? = nil, returned: (() -> Void)? = nil) {
        performTask { [weak self] in
            var presented = false
            defer { if !presented { returned?() } }
            let result = try await Life.run(LifeCommand(format: format, action: "export"))
            guard let self, viewIfLoaded?.window != nil, let file = result.file,
                  let data = Data(base64Encoded: file) else { throw ServiceError("导出失败") }
            let folder = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            let url = folder.appendingPathComponent((format == "ics" ? "日历." : "账本.") + format)
            do { try data.write(to: url, options: [.atomic, .completeFileProtection]) }
            catch { try? FileManager.default.removeItem(at: folder); throw error }
            let share = UIActivityViewController(activityItems: [url], applicationActivities: nil)
            if let anchor { share.popoverPresentationController?.barButtonItem = anchor }
            else {
                share.popoverPresentationController?.sourceView = view
                share.popoverPresentationController?.sourceRect = CGRect(x: view.bounds.midX, y: view.bounds.midY, width: 1, height: 1)
            }
            share.completionWithItemsHandler = { _, _, _, _ in
                try? FileManager.default.removeItem(at: folder)
                Task { @MainActor in returned?() }
            }
            presented = true
            present(share, animated: true)
        }
    }
}
