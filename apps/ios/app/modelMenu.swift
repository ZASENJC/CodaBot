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

    static func choices(_ models: [ClientModel], selected: String = "",
                        choose: @escaping (String) -> Void) -> [UIMenuElement] {
        let current = ModelCatalog.resolve(selected, in: models)?.modelId
        return grouped(ModelCatalog.groups(models.map(ModelEntry.init)).map { group in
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
