import UIKit
import MapKit

final class LifeEditor: UIViewController {
    var related: ((LifeEntry) -> Void)?
    private var entry: LifeEntry
    private let direct: Bool
    private var billFields: LifeBillFields?
    private var initialBill: Data?
    private var walletChoices: [LifeWalletChoice] = []
    private let walletButton = LifeEditor.picker()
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
    private let type = LifeEditor.picker()
    private let target = LifeEditor.picker()
    private let link = UITextField()
    private let cycle = LifeEditor.picker()
    private let address = UITextField()
    private let code = UITextField()
    private let expires = UISwitch()
    private let hasDate = UISwitch()
    private var canLocate: Bool { ["place", "parking"].contains(entry.kind) }
    private var hasExpiry: Bool { ["belonging", "parking", "parcel"].contains(entry.kind) }
    private var due: Bool { agenda || ["subscription", "deadline"].contains(entry.kind) }
    private var saving = false
    /// 只有新记一笔才能说。
    private lazy var voice = direct && entry.id == nil ? BillVoice() : nil
    private let speaking: Bool
    /// 最近一次由语音填入的内容。再说一次时只换掉这些，手填的留着。
    private var spoken: LifeEntry?
    private var kindChosen = false
    /// 低频项默认收起。编辑已有记录时直接展开，避免漏看已填的内容。
    private var showsMore: Bool
    private var ledger: Bool { ["expense", "income", "transfer", "refund", "budget", "subscription"].contains(entry.kind) }
    private var agenda: Bool { ["event", "reminder"].contains(entry.kind) }

    init(_ entry: LifeEntry, direct: Bool = false, speaking: Bool = false, write: @escaping (LifeCommand) async throws -> Void) {
        self.entry = entry
        self.direct = direct
        self.speaking = speaking
        self.write = write
        showsMore = entry.id != nil
        super.init(nibName: nil, bundle: nil)
        title = entry.id == nil ? (entry.kind == "expense" ? "记一笔" : "新建" + Life.label(entry.kind)) : "编辑" + Life.label(entry.kind)
        if entry.pending == true { title = "核对待确认账单" }
        if direct && entry.id != nil && Life.isBill(entry.kind) { navigationItem.prompt = "编辑原账会更新所有引用它的子钱包" }
        if entry.conflict == true { navigationItem.prompt = "保存后将作为独立记录参与统计和提醒" }
        navigationItem.leftBarButtonItem = buttonItem("xmark", "取消") { [weak self] in
            self?.confirm("放弃这次编辑？", button: "放弃", destructive: true) { self?.dismiss(animated: true) }
        }
    }
    required init?(coder: NSCoder) { nil }

    /// 右对齐的下拉选项，样式与系统表单一致。
    private static func picker() -> UIButton {
        let button = UIButton(configuration: .plain())
        button.configuration?.image = icon("chevron.up.chevron.down")
        button.configuration?.imagePlacement = .trailing
        button.configuration?.imagePadding = 4
        button.configuration?.contentInsets = .zero
        button.configuration?.baseForegroundColor = .secondaryLabel
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 12, weight: .medium)
        return button
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard entry.id == nil, !focused else { return }
        focused = true
        if speaking { voice?.start() } else { (ledger ? amount : name).becomeFirstResponder() }
    }
    private var focused = false

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        voice?.cancel()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        navigationController?.isModalInPresentation = true
        navigationItem.rightBarButtonItem = buttonItem("checkmark", "保存") { [weak self] in self?.save() }
        let scroll = UIScrollView()
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        stack.axis = .vertical
        stack.spacing = 16
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        let content = scroll.contentLayoutGuide
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            stack.topAnchor.constraint(equalTo: content.topAnchor, constant: 8),
            stack.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -40),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),
            stack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -32),
            body.heightAnchor.constraint(greaterThanOrEqualToConstant: 110)
        ])
        // 标题只是照抄用途时留空，保存时跟着改过的用途走。
        name.text = entry.id == nil && [entry.purpose, Life.label(entry.kind)].contains(entry.title) ? nil : entry.title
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
            field.adjustsFontForContentSizeCategory = true
        }
        name.placeholder = ledger ? "可不填" : "标题"
        tags.placeholder = "逗号分隔"
        link.placeholder = "https://"
        body.text = entry.body
        body.font = .preferredFont(forTextStyle: .body)
        body.adjustsFontForContentSizeCategory = true
        body.backgroundColor = .clear
        body.isScrollEnabled = false
        body.textContainerInset = .zero
        body.textContainer.lineFragmentPadding = 0
        pin.isOn = entry.pinned ?? false
        for picker in [at, until] { picker.datePickerMode = .dateAndTime }
        at.date = Life.date(entry.at)
        at.addAction(UIAction { [weak self] _ in
            self?.timeEdited = true
            self?.touched()
        }, for: .valueChanged)
        until.date = Life.date(entry.until ?? entry.at + 3600000)
        type.showsMenuAsPrimaryAction = true
        type.isEnabled = entry.id == nil
        cycle.showsMenuAsPrimaryAction = true
        walletButton.addAction(touchAction { [weak self] _ in self?.pickWallets() }, for: .touchUpInside)
        voice?.starting = { [weak self] in self?.view.endEditing(true) }
        voice?.heard = { [weak self] in self?.fill($0, fresh: $1, ended: $2) }
        for name in [UITextField.textDidBeginEditingNotification, UITextView.textDidBeginEditingNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(typed), name: name, object: nil)
        }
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

    /// 动手改任何一项就不再听，后到的结果不能盖掉手填的内容。
    func touched() { voice?.cancel() }

    @objc private func typed(_ note: Notification) {
        if let field = note.object as? UIView, field.isDescendant(of: view) { touched() }
    }

    private func fill(_ items: [LifeEntry], fresh: Bool, ended: Bool) {
        guard entry.id == nil, let item = items.first else { return }
        if items.count > 1 {
            if ended { navigationController?.pushViewController(SpokenBills(items, write: write), animated: true) }
            return
        }
        if fresh { take(item) }
        if ended { TouchFeedback.play(.success, from: self) }
    }

    /// 把听到的账填进表单。说到的用新内容，没说到的保留手填的。
    private func take(_ item: LifeEntry) {
        let last = spoken
        spoken = item
        if !kindChosen {
            entry.kind = item.kind
            (entry.pending, entry.direction) = (item.pending, item.direction)
        }
        amount.text = item.cents.map { String(format: "%.2f", Double($0) / 100) }
        // 没说时间时宿主给的就是现在，手选过的日期不动。
        if !timeEdited || abs(item.at - Life.millis(Date())) > 120_000 {
            entry.at = item.at
            at.date = Life.date(item.at)
            timeEdited = false
        }
        if body.text.trimmed.isEmpty || body.text == last?.body { body.text = item.body }
        UIView.transition(with: stack, duration: 0.24, options: [.transitionCrossDissolve, .allowUserInteraction]) {
            self.billFields?.fill(item, base: self.entry, last: last)
            self.rebuild()
        }
    }

    private func rebuild() {
        defer { stack.groupRows() }
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        type.configuration?.title = Life.label(entry.kind)
        type.menu = kindMenu()
        if ledger { stack.addArrangedSubview(LifeAmountHead(amount)) }
        if let voice, Life.isBill(entry.kind) { stack.addArrangedSubview(voice) }
        // 新建时类型就在标题下面，编辑已有记录不能改类型。
        if entry.id == nil { field("类型", type) }
        if Life.isBill(entry.kind) {
            if billFields == nil { billFields = LifeBillFields(entry, editor: self, direct: direct) }
            if let billFields { stack.addArrangedSubview(billFields.stack) }
        }
        // 新记一笔时标题取自用途，放进「更多信息」。
        let quick = billFields?.brief == true
        if quick, let billFields { field("用途", billFields.purpose) }
        if !quick || showsMore { field("标题", name) }
        if entry.kind == "deadline" { field("到期类型", category) }
        if hasExpiry || canLocate { field("位置", address) }
        if entry.kind == "parcel" || entry.kind == "belonging" { field(entry.kind == "parcel" ? "取件码" : "型号", code) }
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
        if due || hasExpiry && hasDate.isOn && expires.isOn { field("提前几分钟提醒", advance) }
        if entry.kind == "later" { laterControls() }
        if !ledger && due { cycleControl() }
        if ledger && !Life.isBill(entry.kind) {
            field("分类", category)
            field("账户", account)
            cycleControl()
        }
        if direct && entry.kind == "refund" { refundControls() }
        stack.breakRows()
        field(entry.kind == "scan" ? "识别文字" : "备注", body)
        if entry.kind == "scan" {
            stack.lifeAction("导出表格", "tablecells") { [weak self] in self?.exportTable() }
        }
        attachmentControl()
        stack.breakRows()
        if showsMore { moreControls() } else {
            stack.lifeAction("更多信息", "chevron.down") { [weak self] in
                self?.showsMore = true
                self?.rebuild()
            }
        }
        if entry.id != nil { recordActions() }
    }

    private func kindMenu() -> UIMenu {
        UIMenu(children: Life.kinds.map { key, title in
            touchAction(.selection, title: title, image: icon(Life.symbol(key)), state: key == entry.kind ? .on : .off) { [weak self] _ in
                guard let self, key != entry.kind else { return }
                touched()
                kindChosen = true
                // 听错方向时常要改类型，已填的用途、商户和账户带过去。
                billFields?.keep(in: &entry)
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
                name.placeholder = ledger ? "可不填" : "标题"
                rebuild()
            }
        })
    }

    private func cycleControl() {
        cycle.configuration?.title = Life.cycles.first { $0.0 == (entry.cycle ?? "") }?.1
        cycle.menu = UIMenu(children: Life.cycles.map { key, title in
            touchAction(title: title, state: key == (entry.cycle ?? "") ? .on : .off) { [weak self] _ in
                guard let self else { return }
                if entry.refundOf != nil && !key.isEmpty {
                    showError(ServiceError("关联退款仅支持单笔。请先解除原支出关联，再设置重复。"))
                    return
                }
                touched()
                entry.cycle = key.nilIfEmpty
                rebuild()
            }
        })
        field("重复", cycle)
    }

    private func laterControls() {
        target.showsMenuAsPrimaryAction = true
        let current = entry.target ?? "desktop"
        target.configuration?.title = Life.destinations.first { $0.0 == current }?.1
        target.menu = UIMenu(children: Life.destinations.map { key, label in
            touchAction(title: label, state: current == key ? .on : .off) { [weak self] _ in
                self?.entry.target = key
                self?.rebuild()
            }
        })
        field("在电脑上提醒", target)
        field("网页链接", link)
    }

    private func exportTable() {
        performTask { [weak self] in
            let result = try await Life.run(LifeCommand(action: "table", text: self?.body.text))
            guard let bytes = result.file.flatMap({ Data(base64Encoded: $0) }) else { throw ServiceError("未能提取表格") }
            let preview = try await Preview.make(bytes, name: "表格.csv")
            self?.present(preview, animated: true)
        }
    }

    private func attachmentControl() {
        guard let asset = entry.asset, let id = entry.id else { return }
        stack.lifeAction(asset.name, "paperclip") { [weak self] in
            self?.performTask { [weak self] in
                let preview = try await Preview.make(try await Life.attachment(id), name: asset.name)
                self?.present(preview, animated: true)
            }
        }
    }

    private func moreControls() {
        if Life.isBill(entry.kind) {
            if let billFields, billFields.brief { stack.addArrangedSubview(billFields.extra) }
            if direct, entry.refundOf == nil && (entry.transferPeer == nil || entry.conflict != true) {
                updateWalletButton()
                field("子钱包", walletButton)
            }
            cycleControl()
        }
        field("标签", tags)
        field("置顶", pin)
        stack.lifeAction("分享文字", "square.and.arrow.up") { [weak self] in self?.shareText() }
    }

    /// 只对已保存的记录可用的操作。
    private func recordActions() {
        if let related, entry.group != nil || entry.tags?.isEmpty == false || entry.address != nil || entry.link != nil || entry.asset != nil {
            let original = entry
            stack.lifeAction("查找关联记录", "link") { [weak self] in
                self?.confirm("离开编辑并查找关联记录？", "未保存的修改将丢弃。", button: "继续") { [weak self] in
                    self?.dismiss(animated: true) { related(original) }
                }
            }
        }
        if agenda {
            stack.lifeAction("添加到系统" + (entry.kind == "event" ? "日历" : "提醒事项"), "calendar.badge.plus") { [weak self] in
                guard let self else { return }
                performTask { [self] in
                    try await SystemAgenda.copyEntry(self.entry)
                    LifeToast.show("已添加到系统", in: self.view)
                }
            }
        }
        stack.breakRows()
        if due || ["later", "shopping", "parcel", "parking"].contains(entry.kind) {
            let title = entry.kind == "subscription" ? "续费记账" : entry.done == true ? "恢复" : entry.cycle == nil ? "完成" : "完成并推进到下一次"
            stack.lifeAction(title, entry.done == true ? "arrow.uturn.backward" : "checkmark.circle") { [weak self] in
                guard let self else { return }
                if entry.kind == "subscription" {
                    confirm("记录本期支出并推进到下次续费？", button: "记账") { [weak self] in self?.save("complete") }
                } else { save("complete") }
            }
        }
        stack.lifeAction("删除记录", "trash", destructive: true) { [weak self] in
            guard let self else { return }
            let message = Life.isBill(entry.kind) ? "将删除主钱包原账、所有子钱包中的引用和关联的分类反馈。已开启生活同步的设备会收到删除。" : nil
            confirm("删除「\(entry.title)」？", message, button: "删除", destructive: true) { [weak self] in
                guard let self else { return }
                submit("delete", entry)
            }
        }
    }

    private func updateWalletButton() {
        walletButton.configuration?.title = walletChoices.isEmpty ? "按规则匹配" : "已调整 \(walletChoices.count) 个"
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
            field("关联原支出 · " + (refundTitle ?? id), UIButton(configuration: .plain(), primaryAction: unlink))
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
            stack.addArrangedSubview(LifeFormRow(nil, UIButton(configuration: .plain(), primaryAction: link)))
        }
    }

    private func locationControls() {
        stack.lifeAction("记录当前位置", "location") { [weak self] in
            self?.performTask { [weak self] in
                let point = try await PhoneQuery.savedPlace()
                guard let self, self.canLocate else { return }
                self.entry.latitude = point.latitude
                self.entry.longitude = point.longitude
                self.entry.accuracy = point.accuracy
                if self.address.text?.trimmed.isEmpty != false { self.address.text = point.address }
                self.rebuild()
            }
        }
        if entry.kind == "parking", entry.id != nil {
            let label = lifeLabel(.body)
            label.text = "\(max(0, Int(Date().timeIntervalSince(Life.date(entry.at)) / 60))) 分钟"
            field("已停", label)
        }
        guard let latitude = entry.latitude, let longitude = entry.longitude else { return }
        let accuracy = entry.accuracy.map { " · 误差约 \($0) 米" } ?? ""
        stack.lifeAction("查看地图" + accuracy, "map") {
            let location = CLLocation(latitude: Double(latitude) / 1e6, longitude: Double(longitude) / 1e6)
            MKMapItem(location: location, address: nil).openInMaps(launchOptions: nil)
        }
        stack.lifeAction("移除坐标", "mappin.slash") { [weak self] in
            self?.entry.latitude = nil
            self?.entry.longitude = nil
            self?.entry.accuracy = nil
            self?.rebuild()
        }
    }

    private func shareText() {
        let text = [name.text, body.text].compactMap { $0?.nilIfEmpty }.joined(separator: "\n")
        let share = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        share.popoverPresentationController?.sourceView = body
        present(share, animated: true)
    }

    private func save(_ action: String = "save") {
        // 还在说的时候点保存，先当作说完，看清结果再存。
        if let voice, voice.busy { voice.stop(); return }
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
        // 快速记账常常只填金额，标题取用途、商户或分类。
        if item.title.isEmpty, ledger {
            item.title = [item.purpose, item.merchant, item.subcategory, item.category].compactMap { $0?.nilIfEmpty }.first ?? Life.label(item.kind)
        }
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
            var command = LifeCommand(action: action, items: [item], origin: spoken == nil ? nil : "voice")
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
