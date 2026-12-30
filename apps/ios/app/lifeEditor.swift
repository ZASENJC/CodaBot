import UIKit
import MapKit

final class LifeEditor: UIViewController {
    var related: ((LifeEntry) -> Void)?
    private var entry: LifeEntry
    private let direct: Bool
    private var billFields: LifeBillFields?
    private var initialBill: Data?
    private var walletChoices: [LifeWalletChoice] = []
    private let walletButton = UIButton(configuration: .tinted())
    private var refundTitle: String?
    private let write: (LifeCommand) async throws -> Void
    private let stack = UIStackView()
    private let name = UITextField()
    private let body = UITextView()
    private let amount = UITextField()
    private let account = UITextField()
    private let category = UITextField()
    private let tags = UITextField()
    private let at = UIDatePicker()
    private var timeEdited = false
    private let until = UIDatePicker()
    private let advance = UITextField()
    private let pin = UISwitch()
    private let type = UIButton(type: .system)
    private let target = UIButton(type: .system)
    private let link = UITextField()
    private let cycle = UIButton(type: .system)
    private let address = UITextField()
    private let code = UITextField()
    private let expires = UISwitch()
    private let hasDate = UISwitch()
    private var canLocate: Bool { ["place", "parking"].contains(entry.kind) }
    private var hasExpiry: Bool { ["belonging", "parking", "parcel"].contains(entry.kind) }
    private var due: Bool { agenda || ["subscription", "deadline"].contains(entry.kind) }
    private var saving = false
    private var ledger: Bool { ["expense", "income", "transfer", "refund", "budget", "subscription"].contains(entry.kind) }
    private var agenda: Bool { ["event", "reminder"].contains(entry.kind) }

    init(_ entry: LifeEntry, direct: Bool = false, write: @escaping (LifeCommand) async throws -> Void) {
        self.entry = entry
        self.direct = direct
        self.write = write
        super.init(nibName: nil, bundle: nil)
        title = entry.id == nil ? "新建记录" : "编辑记录"
        if entry.pending == true { title = "核对待确认账单" }
        if direct && entry.id != nil && Life.isBill(entry.kind) { navigationItem.prompt = "编辑原账会更新所有引用它的子钱包" }
        if entry.conflict == true { navigationItem.prompt = "保存后将作为独立记录参与统计和提醒" }
        navigationItem.leftBarButtonItem = buttonItem("xmark", "取消") { [weak self] in
            self?.confirm("放弃这次编辑？", button: "放弃", destructive: true) { self?.dismiss(animated: true) }
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        navigationController?.isModalInPresentation = true
        navigationItem.rightBarButtonItem = buttonItem("checkmark", "保存") { [weak self] in self?.save() }
        let scroll = UIScrollView()
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        stack.axis = .vertical
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        let content = scroll.contentLayoutGuide
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            stack.topAnchor.constraint(equalTo: content.topAnchor, constant: 16),
            stack.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -24),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
            stack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -40),
            body.heightAnchor.constraint(greaterThanOrEqualToConstant: 142)
        ])
        name.text = entry.title
        category.text = entry.category
        account.text = entry.account
        tags.text = entry.tags?.joined(separator: "，")
        amount.text = entry.cents.map { String(format: "%.2f", Double($0) / 100) }
        amount.keyboardType = .decimalPad
        advance.text = String(entry.alert ?? 0)
        advance.keyboardType = .numberPad
        link.text = entry.link
        code.text = entry.code
        address.text = entry.address
        hasDate.isOn = entry.until != nil
        hasDate.addAction(UIAction { [weak self] _ in self?.rebuild() }, for: .valueChanged)
        expires.isOn = entry.until == nil || entry.alert != nil
        expires.addAction(UIAction { [weak self] _ in self?.rebuild() }, for: .valueChanged)
        link.keyboardType = .URL
        for field in [name, category, account, amount, advance, tags, link, code, address] {
            field.borderStyle = .roundedRect
            field.font = .preferredFont(forTextStyle: .body)
            field.adjustsFontForContentSizeCategory = true
        }
        body.text = entry.body
        body.font = .preferredFont(forTextStyle: .body)
        body.adjustsFontForContentSizeCategory = true
        body.backgroundColor = .secondarySystemBackground
        body.layer.cornerRadius = 10
        pin.isOn = entry.pinned ?? false
        for picker in [at, until] { picker.datePickerMode = .dateAndTime }
        at.date = Life.date(entry.at)
        at.addAction(UIAction { [weak self] _ in self?.timeEdited = true }, for: .valueChanged)
        until.date = Life.date(entry.until ?? entry.at + 3600000)
        type.showsMenuAsPrimaryAction = true
        type.isEnabled = entry.id == nil
        cycle.showsMenuAsPrimaryAction = true
        walletButton.addAction(touchAction { [weak self] _ in self?.pickWallets() }, for: .touchUpInside)
        if entry.transferPeer != nil {
            for control in [name, amount, tags, at, cycle, pin] as [UIControl] { control.isEnabled = false }
            body.isEditable = false
            navigationItem.rightBarButtonItem?.isEnabled = false
            if entry.conflict != true { navigationItem.prompt = "已合并的本人互转仅可调整子钱包归属" }
        }
        rebuild()
        if direct, entry.id != nil, Life.isBill(entry.kind), entry.pending != true,
           entry.conflict != true, entry.refundOf == nil, entry.transferPeer == nil {
            // 与初次填好的表单比较，避免把默认值或格式化当作主账修改。
            initialBill = try? LifeWriter.encoded(draft())
        }
        if let id = entry.refundOf {
            performTask { [weak self] in
                let expense = try await Life.refundExpense(id)
                guard let self, entry.refundOf == id, refundTitle == nil else { return }
                billFields?.linkRefund(to: expense)
                if expense.cycle != nil {
                    throw ServiceError("原支出按周期重复，无法确定退款对应哪一期。请解除关联，改选单笔支出。")
                }
            }
        }
    }

    private func field(_ title: String, _ control: UIView) {
        stack.lifeField(title, control)
    }

    private func rebuild() {
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        type.setTitle(Life.label(entry.kind), for: .normal)
        type.menu = UIMenu(children: Life.kinds.map { key, title in
            touchAction(.selection, title: title, state: key == entry.kind ? .on : .off) { [weak self] _ in
                guard let self, key != entry.kind else { return }
                if Life.isBill(entry.kind) {
                    entry.category = nil
                    entry.subcategory = nil
                    entry.categoryId = nil
                    entry.direction = nil
                    entry.destination = nil
                    entry.pending = nil
                    entry.refundOf = nil
                    refundTitle = nil
                    walletChoices = []
                    category.text = nil
                }
                billFields = nil
                entry.kind = key
                if key == "subscription" && entry.cycle == nil { entry.cycle = "monthly" }
                rebuild()
            }
        })
        stack.addArrangedSubview(type)
        field("标题", name)
        if ledger {
            field("金额（元）", amount)
            if Life.isBill(entry.kind) {
                if billFields == nil { billFields = LifeBillFields(entry, editor: self, direct: direct) }
                if let billFields { stack.addArrangedSubview(billFields.stack) }
                if direct {
                    if entry.kind == "refund" { refundControls() }
                    if entry.refundOf == nil && (entry.transferPeer == nil || entry.conflict != true) {
                        updateWalletButton()
                        stack.addArrangedSubview(walletButton)
                    }
                }
            } else {
                field("分类", category)
                field("账户", account)
            }
        }
        if entry.kind == "deadline" { field("到期类型", category) }
        if hasExpiry || canLocate { field("位置", address) }
        if entry.kind == "parcel" || entry.kind == "belonging" {
            field(entry.kind == "parcel" ? "取件码" : "型号", code)
        }
        if canLocate { locationControls() }
        field(entry.kind == "subscription" ? "下次续费" : entry.kind == "deadline" ? "到期时间" : "时间", at)
        if entry.kind == "event" { field("结束时间", until) }
        if hasExpiry {
            field("设置期限", hasDate)
            if hasDate.isOn {
                field(entry.kind == "belonging" ? "保修到期" : "到期时间", until)
                field("到期提醒", expires)
            }
        }
        if due || hasExpiry && hasDate.isOn && expires.isOn { field("提前提醒（分钟）", advance) }
        if entry.kind == "later" {
            target.showsMenuAsPrimaryAction = true
            let current = entry.target ?? "desktop"
            target.setTitle(Life.destinations.first { $0.0 == current }?.1, for: .normal)
            target.menu = UIMenu(children: Life.destinations.map { key, label in
                touchAction(title: label, state: current == key ? .on : .off) { [weak self] _ in
                    self?.entry.target = key
                    self?.rebuild()
                }
            })
            field("在电脑上提醒", target)
            field("网页链接", link)
        } else if ledger || due {
            cycle.setTitle(Life.cycles.first { $0.0 == (entry.cycle ?? "") }?.1, for: .normal)
            cycle.menu = UIMenu(children: Life.cycles.map { key, title in
                touchAction(title: title, state: key == (entry.cycle ?? "") ? .on : .off) { [weak self] _ in
                    guard let self else { return }
                    if entry.refundOf != nil && !key.isEmpty {
                        showError(ServiceError("关联退款仅支持单笔。请先解除原支出关联，再设置重复。"))
                        return
                    }
                    entry.cycle = key.nilIfEmpty
                    rebuild()
                }
            })
            field("重复", cycle)
        }
        field("标签（逗号分隔）", tags)
        field("正文", body)
        if entry.kind == "scan" {
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "提取表格为 CSV") { [weak self] _ in
                self?.performTask { [weak self] in
                    let result = try await Life.run(LifeCommand(action: "table", text: self?.body.text))
                    guard let bytes = result.file.flatMap({ Data(base64Encoded: $0) }) else { throw ServiceError("未能提取表格") }
                    let preview = try await Preview.make(bytes, name: "表格.csv")
                    self?.present(preview, animated: true)
                }
            }))
        }
        if let asset = entry.asset, let id = entry.id {
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: asset.name, image: icon("paperclip")) { [weak self] _ in
                self?.performTask { [weak self] in
                    let response = try await Life.run(LifeCommand(action: "attachment", text: id))
                    guard let data = response.file.flatMap({ Data(base64Encoded: $0) }) else { throw ServiceError("无法读取附件") }
                    let preview = try await Preview.make(data, name: asset.name)
                    self?.present(preview, animated: true)
                }
            }))
        }
        field("置顶", pin)
        let share = UIButton(primaryAction: touchAction(title: "分享至备忘录或其他应用", image: icon("square.and.arrow.up")) { [weak self] _ in
            self?.shareText()
        })
        stack.addArrangedSubview(share)
        guard entry.id != nil else { return }
        if let related, entry.group != nil || entry.tags?.isEmpty == false || entry.address != nil || entry.link != nil || entry.asset != nil {
            let original = entry
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "查找关联记录", image: icon("link")) { [weak self] _ in
                self?.confirm("离开编辑并查找关联记录？", "未保存的修改将丢弃。", button: "继续") { [weak self] in
                    self?.dismiss(animated: true) { related(original) }
                }
            }))
        }
        if due || ["later","shopping","parcel","parking"].contains(entry.kind) {
            let title = entry.kind == "subscription" ? "续费记账" : entry.done == true ? "恢复" : entry.cycle == nil ? "完成" : "完成并推进到下一次"
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: title) { [weak self] _ in
                guard let self else { return }
                if entry.kind == "subscription" {
                    confirm("记录本期支出并推进到下次续费？", button: "记账") { [weak self] in self?.save("complete") }
                } else { save("complete") }
            }))
        }
        if agenda {
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "添加到系统" + (entry.kind == "event" ? "日历" : "提醒事项")) { [weak self] _ in
                guard let self else { return }
                performTask { [self] in
                    try await SystemAgenda.copyEntry(self.entry)
                    self.navigationItem.prompt = "已添加到系统"
                }
            }))
        }
        let delete = UIButton(primaryAction: touchAction(title: "删除记录") { [weak self] _ in
            guard let self else { return }
            let message = Life.isBill(entry.kind) ? "将删除主钱包原账、所有子钱包中的引用和关联的分类反馈。已开启生活同步的设备会收到删除。" : nil
            confirm("删除「\(entry.title)」？", message, button: "删除", destructive: true) { [weak self] in
                guard let self else { return }
                submit("delete", entry)
            }
        })
        delete.tintColor = .systemRed
        stack.addArrangedSubview(delete)
    }

    private func updateWalletButton() {
        let detail = walletChoices.isEmpty ? "" : " · 已调整 \(walletChoices.count) 个"
        walletButton.setTitle("同步到子钱包" + detail, for: .normal)
        if entry.transferPeer != nil {
            navigationItem.rightBarButtonItem?.isEnabled = !walletChoices.isEmpty
        }
    }

    private func unchangedBill(_ item: LifeEntry) throws -> Bool {
        if entry.transferPeer != nil { return true }
        guard let initialBill, item.pending != true, billFields?.remembersRule != true else { return false }
        return try LifeWriter.encoded(item) == initialBill
    }

    private func pickWallets() {
        do {
            view.endEditing(true)
            var item = try draft()
            guard item.pending != true else { throw ServiceError("请先选择确认入账，再调整子钱包归属") }
            if try unchangedBill(item) { item = entry }
            item.conflict = nil
            sheet(LifeWalletPicker(entry: item, changes: walletChoices, standalone: false) { [weak self] choices in
                self?.walletChoices = choices
                self?.updateWalletButton()
            })
        } catch { showError(error) }
    }

    private func refundControls() {
        if let id = entry.refundOf {
            let unlink = touchAction(title: "解除原支出关联", image: icon("link.badge.minus")) { [weak self] _ in
                self?.confirm("解除这笔退款的关联？", "保存后按退款自身的信息匹配子钱包。", button: "解除") { [weak self] in
                    self?.entry.refundOf = nil
                    self?.refundTitle = nil
                    self?.billFields?.linkRefund(to: nil)
                    self?.rebuild()
                }
            }
            field("关联原支出 · " + (refundTitle ?? id), UIButton(primaryAction: unlink))
        } else {
            let link = touchAction(title: "关联原支出", image: icon("link")) { [weak self] _ in
                guard let self else { return }
                guard entry.cycle == nil else {
                    showError(ServiceError("周期退款无法对应单笔支出。请先将重复设为「不重复」，再关联原支出。"))
                    return
                }
                sheet(LifeRefundPicker { [weak self] expense in
                    guard let self else { return }
                    let info = expense.title + (expense.cents.map { " · " + Life.money($0) } ?? "")
                    confirm("关联「\(info)」？", "退款将跟随原支出的分类和子钱包归属，替换这笔退款的单独选择。", button: "关联") { [weak self] in
                        self?.entry.refundOf = expense.id
                        self?.refundTitle = info
                        self?.walletChoices = []
                        self?.billFields?.linkRefund(to: expense)
                        self?.rebuild()
                    }
                })
            }
            stack.addArrangedSubview(UIButton(primaryAction: link))
        }
    }

    private func locationControls() {
        stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "记录当前位置", image: icon("location")) { [weak self] _ in
            self?.performTask { [weak self] in
                let point = try await PhoneQuery.savedPlace()
                guard let self, self.canLocate else { return }
                self.entry.latitude = point.latitude
                self.entry.longitude = point.longitude
                self.entry.accuracy = point.accuracy
                if self.address.text?.trimmed.isEmpty != false { self.address.text = point.address }
                self.rebuild()
            }
        }))
        if entry.kind == "parking", entry.id != nil {
            let label = UILabel()
            label.text = "已停 \(max(0, Int(Date().timeIntervalSince(Life.date(entry.at)) / 60))) 分钟"
            stack.addArrangedSubview(label)
        }
        guard let latitude = entry.latitude, let longitude = entry.longitude else { return }
        let accuracy = entry.accuracy.map { " · 定位误差约 \($0) 米" } ?? ""
        stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "查看地图" + accuracy, image: icon("map")) { _ in
            let location = CLLocation(latitude: Double(latitude) / 1e6, longitude: Double(longitude) / 1e6)
            MKMapItem(location: location, address: nil).openInMaps(launchOptions: nil)
        }))
        stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: "移除坐标") { [weak self] _ in
            self?.entry.latitude = nil
            self?.entry.longitude = nil
            self?.entry.accuracy = nil
            self?.rebuild()
        }))
    }

    private func shareText() {
        let text = [name.text, body.text].compactMap { $0?.nilIfEmpty }.joined(separator: "\n")
        let share = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        share.popoverPresentationController?.sourceView = body
        present(share, animated: true)
    }

    private func save(_ action: String = "save") {
        do {
            view.endEditing(true)
            let item = try draft()
            if action == "save", !walletChoices.isEmpty, try unchangedBill(item) {
                submit("walletChoose", entry)
                return
            }
            if item.pending == true && !walletChoices.isEmpty {
                confirm("保留为待确认账单？", "本次未保存的子钱包选择将丢弃。", button: "保留待确认") { [weak self] in
                    self?.submit(action, item)
                }
                return
            }
            if action == "save" && direct && Life.isBill(item.kind) && item.pending != true &&
                (entry.pending == true || entry.conflict == true || billFields?.remembersRule == true) {
                let detail = [Life.label(item.kind), item.cents.map(Life.money), item.counterparty ?? item.merchant,
                              item.account, item.destination, item.purpose, item.category, item.subcategory]
                    .compactMap { $0 }.joined(separator: " · ")
                let rule = billFields?.remembersRule == true ? "\n同时记住本次分类规则。" : ""
                let warning = entry.conflict == true ? "\n冲突副本将单独入账。" : ""
                let wallets = walletChoices.isEmpty ? "" : "\n同时调整 \(walletChoices.count) 个子钱包的归属。"
                confirm("确认这笔账单？", detail + rule + wallets + warning, button: "确认入账") { [weak self] in
                    self?.submit(action, item)
                }
            } else {
                submit(action, item)
            }
        } catch { showError(error) }
    }

    private func draft() throws -> LifeEntry {
        // 保留已合并流水的方向和两侧原文。待确认账单由 applyPair 组装转出主账。
        if entry.transferPeer != nil { return entry }
        if entry.refundOf != nil && entry.cycle != nil {
            throw ServiceError("关联退款仅支持单笔。请将重复设为「不重复」或解除原支出关联。")
        }
        var item = entry
        if !ledger {
            item.cents = nil
            item.account = nil
            item.category = nil
        }
        if !Life.isBill(item.kind) {
            item.merchant = nil
            item.counterparty = nil
            item.purpose = nil
            item.channel = nil
            item.transactionId = nil
        }
        if item.kind != "transfer" { item.destination = nil }
        if item.kind != "event" { item.until = nil }
        if !due { item.alert = nil }
        if !canLocate { item.latitude = nil; item.longitude = nil; item.accuracy = nil }
        item.address = hasExpiry || canLocate ? address.text?.trimmed.nilIfEmpty : nil
        item.code = ["belonging","parcel"].contains(item.kind) ? code.text?.trimmed.nilIfEmpty : nil
        if item.kind == "deadline" { item.category = category.text?.trimmed.nilIfEmpty }
        item.title = name.text?.trimmed ?? ""
        item.body = body.text.nilIfEmpty
        item.pinned = pin.isOn
        if tags.text != (entry.tags ?? []).joined(separator: "，") {
            item.tags = tags.text?.components(separatedBy: CharacterSet(charactersIn: ",，")).compactMap { $0.trimmed.nilIfEmpty }
        }
        if timeEdited { item.at = Life.millis(at.date) }
        if ledger {
            item.cents = try Life.cents(amount.text ?? "")
            if billFields == nil {
                item.account = account.text?.trimmed.nilIfEmpty
                item.category = category.text?.trimmed.nilIfEmpty
            }
        }
        if item.kind == "event" || hasExpiry && hasDate.isOn { item.until = Life.millis(until.date) }
        if due || hasExpiry && hasDate.isOn && expires.isOn {
            guard let minutes = Int(advance.text ?? "") else { throw ServiceError("请填写提前分钟数") }
            item.alert = minutes
        }
        if !ledger && !due { item.cycle = nil }
        item.target = item.kind == "later" ? (entry.target ?? "desktop") : nil
        item.link = link.text?.trimmed.nilIfEmpty
        // 从转入侧配对时会换成转出主账，通用表单字段须先填完。
        try billFields?.apply(to: &item)
        if item.pending != true { item.receiptIssue = nil }
        return item
    }

    private func submit(_ action: String, _ item: LifeEntry) {
        guard !saving else { return }
        saving = true
        view.endEditing(true)
        navigationController?.view.isUserInteractionEnabled = false
        performTask { [self] in
            defer {
                saving = false
                navigationController?.view.isUserInteractionEnabled = true
            }
            var command = LifeCommand(action: action, items: [item])
            billFields?.configure(&command)
            if action == "save" || action == "walletChoose",
               item.pending != true, item.refundOf == nil, !walletChoices.isEmpty {
                command.walletChoices = walletChoices
            }
            try await write(command)
            dismiss(animated: true)
        }
    }
}

extension Life {
    static func cents(_ input: String) throws -> Int {
        let text = input.trimmed.replacingOccurrences(of: ",", with: ".")
        guard text.range(of: #"^[0-9]{1,10}(\.[0-9]{1,2})?$"#, options: .regularExpression) != nil,
              let value = Decimal(string: text, locale: Locale(identifier: "en_US_POSIX")), value > 0 else {
            throw ServiceError("请输入大于零、最多两位小数的金额")
        }
        return NSDecimalNumber(decimal: value * 100).intValue
    }
}
