import UIKit

/// 系统菜单沿用原按钮的玻璃、图标和尺寸。弹出后保留工具栏按钮，收起时回到原控件。
@MainActor
final class ModelPicker: UpperMenuAnchor {
    private weak var source: UIButton?
    private(set) var presentation = UUID()

    func align(above button: UIButton) {
        isHidden = true
        source = button
        setContentHuggingPriority(.fittingSizeLevel, for: .horizontal)
        setContentCompressionResistancePriority(.fittingSizeLevel, for: .horizontal)
        translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            centerXAnchor.constraint(equalTo: button.centerXAnchor),
            bottomAnchor.constraint(equalTo: button.topAnchor, constant: -8),
            widthAnchor.constraint(equalTo: button.widthAnchor),
            heightAnchor.constraint(equalTo: button.heightAnchor)
        ])
        onClose = { [weak self] in self?.reset() }
    }

    func reveal() {
        guard let source, source.window != nil, source.isEnabled, isHidden else { return }
        configuration = source.configuration
        transform = .identity
        isHidden = false
        // 由 UIKit 负责菜单的弹出过渡。锚点不再和源按钮同时做位移及透明度动画，
        // 避免品牌图标在两层之间重叠时产生放大和错位。
        performPrimaryAction()
    }

    private func reset() {
        presentation = UUID()
        isHidden = true
        transform = .identity
    }

    override func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                         previewForDismissingMenuWithConfiguration configuration: UIContextMenuConfiguration) -> UITargetedPreview? {
        if let source, source.window != nil {
            return UITargetedPreview(view: source)
        }
        return super.contextMenuInteraction(interaction, previewForDismissingMenuWithConfiguration: configuration)
    }
}

/// 菜单动作按当前执行端和会话创建，不复用旧页面的回调。
@MainActor
enum ModelMenu {
    static func deferred(_ load: @escaping @MainActor () async throws -> [UIMenuElement]) -> UIDeferredMenuElement {
        UIDeferredMenuElement.uncached { complete in
            Task { @MainActor in complete(await resolved(load)) }
        }
    }

    static func resolved(_ load: @MainActor () async throws -> [UIMenuElement]) async -> [UIMenuElement] {
        do { return try await load() }
        catch is CancellationError { return [] }
        catch {
            return [UIAction(title: error.localizedDescription, image: icon("exclamationmark.circle"),
                             attributes: .disabled) { _ in }]
        }
    }

    /// 菜单里的一个分组。`source` 是分组的来源，只在同时列出几个来源时写。
    struct Group {
        let title: String
        var source = ""
        let selected: Bool
        let rows: [UIAction]
    }

    /// 所有模型菜单都按分组列，行里只写模型名。模型不多时直接列在分组标题下，多了每组一个子菜单。
    static func grouped(_ groups: [Group]) -> [UIMenuElement] {
        if groups.count < 2 || groups.reduce(0, { $0 + $1.rows.count }) <= 12 {
            return groups.map { group in
                UIMenu(title: [group.source, group.title].filter { !$0.isEmpty }.joined(separator: " · "),
                       options: [.displayInline, .singleSelection], children: group.rows)
            }
        }
        return groups.map { group in
            UIMenu(title: group.title.nilIfEmpty ?? group.source, subtitle: group.title.isEmpty ? nil : group.source.nilIfEmpty,
                   image: group.selected ? icon("checkmark") : nil, options: .singleSelection, children: group.rows)
        }
    }

    /// 同名账号的关联短码固定在副标题。展示文字不参与选择和计费。
    private static func accountCaption(_ value: String?) -> (name: String, code: String?) {
        guard let text = value?.nilIfEmpty else { return ("站点账号", nil) }
        guard let divider = text.range(of: " · ", options: .backwards) else { return (text, nil) }
        let code = text[divider.upperBound...]
        guard (6...32).contains(code.count), code.allSatisfy({ $0.isASCII && $0.isHexDigit }) else { return (text, nil) }
        return (String(text[..<divider.lowerBound]), String(code))
    }

    static func choices(_ models: [ClientModel], selected: String = "",
                        choose: @escaping (String) -> Void) -> [UIMenuElement] {
        let current = ModelCatalog.resolve(selected, in: models)
        guard models.contains(where: { $0.sourceId != nil }) else {
            return modelGroups(models, current: current?.modelId, choose: choose)
        }
        // 同款模型的快捷入口只列出明确匹配的条目。点击时直接保存目标账号的完整编号。
        var menu: [UIMenuElement] = []
        if let current, current.customProviderId == nil, let upstream = current.upstreamModelId?.nilIfEmpty {
            var seen = Set<String>()
            let alternatives = models.compactMap { item -> UIAction? in
                guard item.customProviderId == nil, item.sourceId != current.sourceId,
                      item.upstreamModelId == upstream, item.isPrimary == true,
                      seen.insert(item.sourceId ?? "coda").inserted else { return nil }
                let account = accountCaption(item.sourceAccount)
                let title = item.sourceId == nil ? "Coda 官方" : [item.sourceLabel ?? "合作站点", account.name].joined(separator: " · ")
                let group = item.sourceId == nil ? item.providerLabel : item.group?.nilIfEmpty
                let action = touchAction(.selection, title: title, image: icon(item.sourceId == nil ? "person.crop.circle" : "person")) { _ in
                    choose(item.modelId)
                }
                action.subtitle = [account.code, group].compactMap { $0?.nilIfEmpty }.joined(separator: " · ").nilIfEmpty
                return action
            }
            if !alternatives.isEmpty {
                menu.append(UIMenu(title: "切换同款模型的账号", subtitle: current.sourceModelLabel ?? current.label,
                                   image: icon("arrow.left.arrow.right"), children: alternatives))
            }
        }
        let online = models.filter { $0.sourceId == nil && $0.customProviderId == nil }
        if !online.isEmpty {
            menu.append(sourceMenu("Coda 官方", online, current: current, choose: choose))
        }
        let linked = models.filter { $0.sourceId != nil }
        let sites = Dictionary(grouping: linked) { $0.sourceTenant ?? $0.sourceLabel ?? "合作站点" }
        var shown = Set<String>()
        for model in linked {
            let key = model.sourceTenant ?? model.sourceLabel ?? "合作站点"
            guard shown.insert(key).inserted, let entries = sites[key] else { continue }
            let byAccount = Dictionary(grouping: entries) { $0.sourceId ?? "" }
            var added = Set<String>()
            let accounts = entries.compactMap { first -> UIMenuElement? in
                guard let id = first.sourceId, added.insert(id).inserted, let rows = byAccount[id] else { return nil }
                let account = accountCaption(first.sourceAccount)
                return sourceMenu(account.name, rows, subtitle: account.code, current: current, choose: choose)
            }
            let title = model.sourceLabel ?? "合作站点"
            let selectedHere = current?.sourceId.flatMap { byAccount[$0] } != nil
            menu.append(UIMenu(title: title, subtitle: selectedHere ? current?.sourceAccount : "\(accounts.count) 个账号",
                               image: icon(selectedHere ? "checkmark" : "globe"), children: accounts))
        }
        let custom = models.filter { $0.customProviderId != nil }
        if !custom.isEmpty {
            menu.append(sourceMenu("自定义供应商", custom, current: current, choose: choose))
        }
        return menu
    }

    private static func sourceMenu(_ title: String, _ models: [ClientModel], subtitle: String? = nil, current: ClientModel?,
                                   choose: @escaping (String) -> Void) -> UIMenu {
        let selected = models.contains { $0.modelId == current?.modelId }
        var rows = models
        for i in rows.indices where rows[i].sourceId != nil {
            rows[i].label = rows[i].sourceModelLabel ?? rows[i].label
            rows[i].providerLabel = rows[i].group?.nilIfEmpty ?? rows[i].providerLabel
        }
        return UIMenu(title: title, subtitle: subtitle, image: selected ? icon("checkmark") : nil,
                      children: modelGroups(rows, current: current?.modelId, choose: choose))
    }

    private static func modelGroups(_ models: [ClientModel], current: String?,
                                    choose: @escaping (String) -> Void) -> [UIMenuElement] {
        grouped(ModelCatalog.groups(models.map(ModelEntry.init)).map { group in
            Group(title: group.title, selected: group.entries.contains { $0.id == current }, rows: group.entries.map { entry in
                let item = touchAction(.selection, title: entry.label,
                                       image: ModelIcon.image(for: entry.upstream) ?? ModelIcon.image(for: entry.label),
                                       state: entry.id == current ? .on : .off) { _ in choose(entry.id) }
                item.subtitle = ModelCatalog.hint(entry, in: group.entries)
                return item
            })
        })
    }

    /// 勾选只修改本次菜单的草稿。点外部取消，点完成后才交给各页面保存。
    static func multiple(_ groups: [(title: String, rows: [Item])], selected: [String], title: String,
                         apply: @escaping ([String]) -> Void) -> [UIMenuElement] {
        var picked = selected
        let items = groups.map { group in
            UIMenu(title: group.title, options: .displayInline, children: group.rows.map { row in
                let action = touchAction(.selection, title: row.title, attributes: .keepsMenuPresented,
                                      state: selected.contains(row.id) ? .on : .off) { item in
                    if picked.contains(row.id) {
                        picked.removeAll { $0 == row.id }
                        item.state = .off
                    } else {
                        picked.append(row.id)
                        item.state = .on
                    }
                }
                if row.detail != row.title { action.subtitle = row.detail.nilIfEmpty }
                return action
            })
        }
        let done = touchAction(.press, title: "完成", image: icon("checkmark")) { _ in apply(picked) }
        return [UIMenu(title: title, options: .displayInline, children: items), done]
    }
}
