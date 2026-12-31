import UIKit

private let domains = [("ledger", "记账"), ("transfer", "转账"), ("reminder", "提醒"),
                       ("shopping", "购物"), ("belonging", "物品")]

final class LifePreferences: ListPage {
    private var domain = "ledger"
    private var offset = 0
    private let categories: [LifeCategory]
    private let writer = LifeWriter()

    init(categories: [LifeCategory]) {
        self.categories = categories
        super.init("生活偏好")
        navigationItem.rightBarButtonItem = buttonItem("plus", "新建固定规则") { [weak self] in
            guard let self else { return }
            edit(LifePreference(domain: domain, subject: "", scene: ""))
        }
        source = { [weak self] in try await self?.rows() ?? [] }
    }
    required init?(coder: NSCoder) { nil }

    private func rows() async throws -> [Section] {
        let result = try await Life.run(LifeCommand(action: "preferences", offset: offset, limit: 50, domain: domain))
        try Task.checkCancellation()
        let entries = result.preferences ?? []
        if entries.isEmpty && offset > 0 {
            offset -= 50
            return try await rows()
        }
        let name = domains.first { $0.0 == domain }?.1 ?? domain
        let field = Item("领域", name) { [weak self] in
            guard let self else { return }
            choose("生活偏好", rows: domains.map { Item($0.1, id: $0.0) }, selected: [domain]) { [weak self] ids in
                guard let self, let selected = ids.first else { return }
                domain = selected
                offset = 0
                sections = []
                reload()
            }
        }
        var controls = [field]
        if let enabled = result.learningEnabled {
            controls.append(Item("自动学习", enabled ? "已开启" : "已关闭", symbol: enabled ? "checkmark.circle" : "circle") { [weak self] in
                guard let self else { return }
                let action = enabled ? "关闭" : "开启"
                let command = LifeCommand(action: "setLearning", enabled: !enabled, domain: domain)
                confirm("\(action)「\(name)」自动学习？", "已有偏好、固定规则、分类和账单会保留。", button: action) { [weak self] in
                    self?.performTask { [weak self] in
                        _ = try await self?.writer.run(command)
                        self?.reload()
                    }
                }
            })
        }
        let items = entries.map { pref in
            let category = Life.categoryName(pref.categoryId, in: categories) ?? pref.value ?? pref.categoryId
            let count = pref.fixed == true ? "已固定" : "学习 \(pref.count ?? 0) 次"
            let date = pref.lastUsed.map { Life.date($0).formatted(date: .abbreviated, time: .omitted) }
            let detail = [category, count, date].compactMap { $0 }.joined(separator: " · ")
            return Item(pref.subject + " · " + pref.scene, detail, id: pref.id ?? "") { [weak self] in self?.edit(pref) }
        }
        var pages: [Item] = []
        if offset > 0 {
            pages.append(Item("上一页") { [weak self] in self?.offset -= 50; self?.reload() })
        }
        if offset + entries.count < result.total {
            pages.append(Item("下一页") { [weak self] in self?.offset += 50; self?.reload() })
        }
        let clear = Item("清空生活偏好", name, symbol: "trash") { [weak self] in
            guard let self else { return }
            previewClear(domain) { [weak self] command in
                self?.clear(command)
            }
        }
        return [Section("", controls), Section("\(name)偏好 · \(result.total) 条", items),
                Section("", pages), Section("", [clear])]
    }

    private func clear(_ command: LifeCommand) {
        performTask { [self] in
            navigationController?.view.isUserInteractionEnabled = false
            defer { navigationController?.view.isUserInteractionEnabled = true }
            _ = try await writer.run(command)
            offset = 0
            refreshPreferences()
        }
    }

    private func refreshPreferences() {
        sections = []
        reload()
        navigationController?.viewControllers.compactMap { $0 as? LifeCategoryPage }.last?.reload()
    }

    private func edit(_ preference: LifePreference) {
        sheet(LifePreferenceEditor(preference, categories: categories) { [weak self] in self?.refreshPreferences() })
    }
}

private final class LifePreferenceEditor: ListPage {
    private let original: LifePreference
    private var preference: LifePreference
    private let categories: [LifeCategory]
    private let changed: () -> Void
    private let writer = LifeWriter()
    private var bill: Bool { ["ledger", "transfer"].contains(preference.domain) }

    init(_ preference: LifePreference, categories: [LifeCategory], changed: @escaping () -> Void) {
        original = preference
        self.preference = preference
        self.categories = categories
        self.changed = changed
        super.init(preference.id == nil ? "新建固定规则" : "编辑偏好")
        rebuild()
    }
    required init?(coder: NSCoder) { nil }

    private func rebuild() {
        let subject = preference.domain == "transfer" ? "交易对方" : bill ? "商户" : "对象"
        var fields = [text(subject, \.subject), text(bill ? "用途" : "场景", \.scene)]
        if bill {
            let selected = Life.categoryName(preference.categoryId, in: categories) ?? preference.categoryId
            fields.append(Item("方向与分类", selected ?? "") { [weak self] in
                guard let self else { return }
                let rows = categories.filter { $0.hidden != true }.map {
                    Item(Life.categoryName($0.id, in: self.categories) ?? $0.name, id: $0.id)
                }
                choose("方向与分类", rows: rows, selected: [preference.categoryId ?? ""]) { [weak self] ids in
                    guard let self, let category = categories.first(where: { $0.id == ids.first }) else { return }
                    preference.direction = category.kind
                    preference.categoryId = category.id
                    rebuild()
                }
            })
        } else {
            fields.append(Item("偏好值", preference.value ?? "") { [weak self] in
                guard let self else { return }
                ask("偏好值", value: preference.value ?? "") { [weak self] text in
                    self?.preference.value = text
                    self?.rebuild()
                }
            })
        }
        let title = original.fixed == true ? "保存规则" : "保存为固定规则"
        var actions = [Item(title, symbol: "pin") { [weak self] in
            guard let self else { return }
            var update = preference
            update.fixed = true
            update.count = nil
            update.lastUsed = nil
            submit(LifeCommand(action: "savePreference", preference: update))
        }]
        if original.id != nil {
            actions.append(Item("遗忘这条偏好", symbol: "trash") { [weak self] in
                guard let self else { return }
                let value = Life.categoryName(original.categoryId, in: categories) ?? original.value ?? original.categoryId
                let target = [original.subject, original.scene, value].compactMap { $0 }.joined(separator: " · ")
                previewClear(original.domain, preference: original, target: target) { [weak self] command in
                    self?.submit(command)
                }
            })
        }
        sections = [Section("", fields), Section("", actions)]
    }

    private func text(_ title: String, _ key: WritableKeyPath<LifePreference, String>) -> Item {
        Item(title, preference[keyPath: key]) { [weak self] in
            guard let self else { return }
            ask(title, value: preference[keyPath: key]) { [weak self] value in
                self?.preference[keyPath: key] = value
                self?.rebuild()
            }
        }
    }

    private func submit(_ command: LifeCommand) {
        performTask { [self] in
            navigationController?.view.isUserInteractionEnabled = false
            defer { navigationController?.view.isUserInteractionEnabled = true }
            _ = try await writer.run(command)
            changed()
            dismiss(animated: true)
        }
    }
}

private extension ListPage {
    func previewClear(_ domain: String, preference: LifePreference? = nil, target: String = "整个领域",
                      includeFixed: Bool = false, submit: @escaping (LifeCommand) -> Void) {
        performTask { [weak self] in
            guard let self else { return }
            let navigation = navigationController
            navigation?.view.isUserInteractionEnabled = false
            defer { navigation?.view.isUserInteractionEnabled = true }
            let removeFixed = preference?.fixed ?? includeFixed
            let request = LifeCommand(action: "previewClearPreferences", enabled: removeFixed,
                                      preference: preference, domain: domain)
            let result = try await Life.run(request)
            try Task.checkCancellation()
            guard viewIfLoaded?.window != nil, presentedViewController == nil else { return }
            guard let counts = result.preferencePreview, !counts.token.isEmpty else {
                throw ServiceError("请重新预览清理范围")
            }
            let name = domains.first { $0.0 == domain }?.1 ?? domain
            let summary = """
            本机 · \(name) · \(target)
            学习偏好 \(counts.learned) 条，学习反馈 \(counts.feedback) 条
            历史反馈 \(counts.undoFeedback) 条，移除分类建议 \(counts.suggestions) 项
            \(removeFixed ? "清除" : "保留")固定规则 \(counts.fixed) 条
            保留账本、分类及用途关联、标签、原件和自动学习设置。
            如已开启「生活记忆」的 iCloud 同步，清理会关闭本机整项同步。iCloud 保留已有规则，重新开启后可能同步回来。
            """
            let alert = UIAlertController(title: "核对清理范围", message: summary, preferredStyle: .alert)
            let cancel = dialogAction(title: "取消", style: .cancel)
            alert.addAction(cancel)
            alert.preferredAction = cancel
            if preference == nil && counts.fixed > 0 {
                let title = includeFixed ? "改为保留固定规则" : "同时清除固定规则"
                alert.addAction(dialogAction(title: title, style: .default) { [weak self] _ in
                    self?.previewClear(domain, includeFixed: !includeFixed, submit: submit)
                })
            }
            if result.total > 0 {
                alert.addAction(dialogAction(title: "继续", style: .default) { [weak self] _ in
                    let message = summary + "\n\n清理后无法撤销，撤销旧账也无法恢复这些偏好。"
                    let button = preference == nil ? "清空本机偏好" : "确认遗忘"
                    self?.confirm("确认清理本机偏好", message, button: button, destructive: true) {
                        var command = request
                        command.action = preference == nil ? "clearPreferences" : "forgetPreference"
                        command.text = counts.token
                        command.confirmed = true
                        submit(command)
                    }
                })
            }
            present(alert, animated: true)
        }
    }
}
