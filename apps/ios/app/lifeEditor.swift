import UIKit

final class LifeEditor: UIViewController {
    private var entry: LifeEntry
    private let write: (LifeCommand) async throws -> Void
    private let stack = UIStackView()
    private let name = UITextField()
    private let body = UITextView()
    private let amount = UITextField()
    private let account = UITextField()
    private let category = UITextField()
    private let destination = UITextField()
    private let tags = UITextField()
    private let at = UIDatePicker()
    private let until = UIDatePicker()
    private let advance = UITextField()
    private let pin = UISwitch()
    private let type = UIButton(type: .system)
    private let target = UIButton(type: .system)
    private let link = UITextField()
    private let cycle = UIButton(type: .system)
    private var saving = false
    private var ledger: Bool { ["expense", "income", "transfer", "refund", "budget"].contains(entry.kind) }
    private var agenda: Bool { ["event", "reminder"].contains(entry.kind) }

    init(_ entry: LifeEntry, write: @escaping (LifeCommand) async throws -> Void) {
        self.entry = entry
        self.write = write
        super.init(nibName: nil, bundle: nil)
        title = entry.id == nil ? "新建记录" : "编辑记录"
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
        destination.text = entry.destination
        tags.text = entry.tags?.joined(separator: "，")
        amount.text = entry.cents.map { String(format: "%.2f", Double($0) / 100) }
        amount.keyboardType = .decimalPad
        advance.text = String(entry.alert ?? 0)
        advance.keyboardType = .numberPad
        link.text = entry.link
        link.keyboardType = .URL
        for field in [name, category, account, destination, amount, advance, tags, link] {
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
        until.date = Life.date(entry.until ?? entry.at + 3600000)
        type.showsMenuAsPrimaryAction = true
        type.isEnabled = entry.id == nil
        cycle.showsMenuAsPrimaryAction = true
        rebuild()
    }

    private func field(_ title: String, _ control: UIView) {
        let label = UILabel()
        label.text = title
        label.textColor = .secondaryLabel
        label.font = .preferredFont(forTextStyle: .footnote)
        label.adjustsFontForContentSizeCategory = true
        label.isAccessibilityElement = false
        control.accessibilityLabel = title
        stack.addArrangedSubview(label)
        stack.setCustomSpacing(4, after: label)
        stack.addArrangedSubview(control)
    }

    private func rebuild() {
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        type.setTitle(Life.label(entry.kind), for: .normal)
        type.menu = UIMenu(children: Life.kinds.map { key, title in
            touchAction(.selection, title: title, state: key == entry.kind ? .on : .off) { [weak self] _ in
                self?.entry.kind = key
                self?.rebuild()
            }
        })
        stack.addArrangedSubview(type)
        field("标题", name)
        if ledger {
            field("金额（元）", amount)
            field("分类", category)
            field(entry.kind == "transfer" ? "转出账户" : "账户", account)
            if entry.kind == "transfer" { field("转入账户", destination) }
        }
        field("时间", at)
        if entry.kind == "event" { field("结束时间", until) }
        if agenda { field("提前提醒（分钟）", advance) }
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
        } else if entry.kind != "note" {
            cycle.setTitle(Life.cycles.first { $0.0 == (entry.cycle ?? "") }?.1, for: .normal)
            cycle.menu = UIMenu(children: Life.cycles.map { key, title in
                touchAction(title: title, state: key == (entry.cycle ?? "") ? .on : .off) { [weak self] _ in
                    self?.entry.cycle = key.nilIfEmpty
                    self?.rebuild()
                }
            })
            field("重复", cycle)
        }
        field("标签（逗号分隔）", tags)
        field("正文", body)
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
        if agenda || entry.kind == "later" {
            let title = entry.done == true ? "恢复" : entry.cycle == nil ? "完成" : "完成并推进到下一次"
            stack.addArrangedSubview(UIButton(primaryAction: touchAction(title: title) { [weak self] _ in
                guard let self else { return }
                save("complete")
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
            confirm("删除「\(entry.title)」？", button: "删除", destructive: true) { [weak self] in
                guard let self else { return }
                submit("delete", entry)
            }
        })
        delete.tintColor = .systemRed
        stack.addArrangedSubview(delete)
    }

    private func shareText() {
        let text = [name.text, body.text].compactMap { $0?.nilIfEmpty }.joined(separator: "\n")
        let share = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        share.popoverPresentationController?.sourceView = body
        present(share, animated: true)
    }

    private func save(_ action: String = "save") {
        var item = entry
        if !ledger {
            item.cents = nil
            item.account = nil
            item.category = nil
        }
        if item.kind != "transfer" { item.destination = nil }
        if item.kind != "event" { item.until = nil }
        if !agenda { item.alert = nil }
        item.title = name.text?.trimmed ?? ""
        item.body = body.text.nilIfEmpty
        item.pinned = pin.isOn
        item.tags = tags.text?.components(separatedBy: CharacterSet(charactersIn: ",，")).compactMap { $0.trimmed.nilIfEmpty }
        item.at = Life.millis(at.date)
        if ledger {
            let text = (amount.text ?? "").replacingOccurrences(of: ",", with: ".")
            guard text.range(of: #"^[0-9]{1,10}(\.[0-9]{1,2})?$"#, options: .regularExpression) != nil,
                  let value = Decimal(string: text, locale: Locale(identifier: "en_US_POSIX")) else {
                showError(ServiceError("请输入最多两位小数的金额"))
                return
            }
            item.cents = NSDecimalNumber(decimal: value * 100).intValue
            item.account = account.text?.trimmed.nilIfEmpty
            item.category = category.text?.trimmed.nilIfEmpty
            if item.kind == "transfer" { item.destination = destination.text?.trimmed.nilIfEmpty }
        }
        if agenda {
            guard let minutes = Int(advance.text ?? "") else { showError(ServiceError("请填写提前分钟数")); return }
            item.alert = minutes
            if item.kind == "event" { item.until = Life.millis(until.date) }
        }
        if ["note", "later"].contains(entry.kind) { item.cycle = nil }
        item.target = item.kind == "later" ? (entry.target ?? "desktop") : nil
        item.link = link.text?.trimmed.nilIfEmpty
        submit(action, item)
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
            try await write(LifeCommand(action: action, items: [item]))
            dismiss(animated: true)
        }
    }
}
