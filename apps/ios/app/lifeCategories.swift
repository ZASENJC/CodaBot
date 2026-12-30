import UIKit

extension Life {
    static func categoryName(_ id: String?, in categories: [LifeCategory]) -> String? {
        guard let category = categories.first(where: { $0.id == id }) else { return nil }
        let parent = categories.first { $0.id == category.parentId }
        return [label(category.kind), parent?.name, category.name].compactMap { $0 }.joined(separator: " · ")
    }

    static func dates(_ start: Int, _ end: Int) -> String {
        let first = date(start).formatted(date: .abbreviated, time: .omitted)
        let last = date(end).formatted(date: .abbreviated, time: .omitted)
        return first == last ? first : first + " 至 " + last
    }
}

final class LifeCategoryPage: ListPage {
    private var categories: [LifeCategory] = []
    private let writer = LifeWriter()
    private let changed: () -> Void

    init(changed: @escaping () -> Void) {
        self.changed = changed
        super.init("账单分类与生活偏好")
        source = { [weak self] in
            let result = try await Life.run(LifeCommand(action: "categories"))
            try Task.checkCancellation()
            guard let self else { return [] }
            categories = result.categories ?? []
            let preferences = Item("生活偏好与自动学习", symbol: "slider.horizontal.3") { [weak self] in
                guard let self else { return }
                push(LifePreferences(categories: categories))
            }
            let suggestions = (result.categorySuggestions ?? []).map { suggestion in
                let parent = Life.categoryName(suggestion.parentId, in: self.categories) ?? suggestion.parentId
                let range = Life.dates(suggestion.start, suggestion.end)
                let summary = "\(range) · \(suggestion.count) 笔 · \(Life.money(suggestion.cents))"
                return Item(suggestion.name, "\(parent)\n\(summary)", symbol: "sparkles") { [weak self] in
                    self?.review(suggestion, parent: parent, summary: summary)
                }
            }
            var groups = [Section("", [preferences]), Section("二级分类建议", suggestions)]
            for kind in ["expense", "income"] {
                let roots = categories.filter { $0.kind == kind && $0.parentId == nil }
                groups.append(Section(Life.label(kind), roots.map { root in
                    let children = self.categories.filter { $0.parentId == root.id }
                    let names = children.map { $0.name + ($0.hidden == true ? "（隐藏）" : "") }
                    return Item(root.name, names.joined(separator: "、"), id: root.id) { [weak self] in
                        self?.manage(root, children: children)
                    }
                }))
            }
            return groups
        }
    }
    required init?(coder: NSCoder) { nil }

    private func manage(_ root: LifeCategory, children: [LifeCategory]) {
        let rows = [Item("新建二级分类", symbol: "plus", id: "new")] + children.map {
            Item($0.name, $0.hidden == true ? "已隐藏" : "", id: $0.id)
        }
        choose(root.name, rows: rows) { [weak self] ids in
            guard let self, let id = ids.first else { return }
            if id == "new" {
                ask("在「\(root.name)」下新建二级分类", button: "创建") { [weak self] name in
                    self?.save(LifeCategoryChange(parentId: root.id, name: name))
                }
            } else if let child = children.first(where: { $0.id == id }) {
                edit(child, parent: root)
            }
        }
    }

    private func edit(_ child: LifeCategory, parent: LifeCategory) {
        let hidden = child.hidden == true
        var rows = [Item("重命名", id: "rename"), Item("设置排序", id: "sort"),
                    Item(hidden ? "恢复显示" : "隐藏分类", id: "hidden")]
        if !hidden { rows.append(Item("预览按用途回填历史账单", id: "preview")) }
        let change = LifeCategoryChange(parentId: parent.id, name: child.name, id: child.id)
        choose(parent.name + " · " + child.name, rows: rows) { [weak self] ids in
            guard let self else { return }
            switch ids.first {
            case "rename":
                ask("重命名二级分类", value: child.name, button: "保存") { [weak self] name in
                    var update = change
                    update.name = name
                    self?.save(update)
                }
            case "sort":
                ask("排序值越小越靠前", value: String(child.sort ?? 0), button: "保存") { [weak self] text in
                    guard let order = Int32(text) else {
                        self?.showError(ServiceError("请填写有效整数"))
                        return
                    }
                    var update = change
                    update.sort = Int(order)
                    self?.save(update)
                }
            case "hidden":
                var update = change
                update.hidden = !hidden
                save(update)
            case "preview":
                ask("回填已关联的用途", value: child.name, button: "预览") { [weak self] purpose in
                    var target = change
                    target.purpose = purpose
                    self?.preview(target)
                }
            default: break
            }
        }
    }

    private func review(_ suggestion: LifeCategorySuggestion, parent: String, summary: String) {
        let name = suggestion.name
        let children = categories.filter { $0.parentId == suggestion.parentId && $0.hidden != true }
        let alert = UIAlertController(title: parent + " · " + name, message: summary, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "创建二级分类", style: .default) { [weak self] _ in
            self?.ask("创建二级分类", value: name, button: "创建") { [weak self] title in
                self?.save(LifeCategoryChange(parentId: suggestion.parentId, name: title, purpose: name))
            }
        })
        if !children.isEmpty {
            alert.addAction(dialogAction(title: "并入已有分类", style: .default) { [weak self] _ in
                let rows = children.map { Item($0.name, id: $0.id) }
                self?.choose("将「\(name)」并入", rows: rows) { [weak self] ids in
                    guard let target = children.first(where: { $0.id == ids.first }) else { return }
                    let change = LifeCategoryChange(parentId: suggestion.parentId, name: target.name, id: target.id, purpose: name)
                    self?.save(change, action: "mergeCategory")
                }
            })
        }
        alert.addAction(dialogAction(title: "忽略此用途", style: .destructive) { [weak self] _ in
            self?.save(LifeCategoryChange(parentId: suggestion.parentId, name: name), action: "ignoreCategory")
        })
        alert.addAction(dialogAction(title: "稍后处理", style: .cancel))
        present(alert, animated: true)
    }

    private func save(_ change: LifeCategoryChange, action: String = "saveCategory") {
        performTask { [self] in
            let response = try await writer.run(LifeCommand(action: action, categoryChange: change))
            reload()
            changed()
            if change.purpose != nil, let target = response.categories?.first {
                var saved = change
                saved.id = target.id
                preview(saved)
            }
        }
    }

    private func preview(_ change: LifeCategoryChange) {
        performTask { [self] in
            let response = try await Life.run(LifeCommand(action: "previewCategory", categoryChange: change))
            guard let batch = response.categoryPreview, viewIfLoaded?.window != nil else { return }
            guard batch.count > 0 else {
                navigationItem.prompt = "当前用途没有需要回填的账单"
                return
            }
            navigationItem.prompt = nil
            let range = Life.dates(batch.start, batch.end)
            let purpose = change.purpose ?? change.name
            let message = "用途「\(purpose)」· \(range)\n本批 \(batch.count) 笔，合计 \(Life.money(batch.cents))。每批最多 1,000 笔，可在生活页撤销最近一批。"
            confirm("回填到「\(change.name)」？", message, button: "确认回填") { [weak self] in
                self?.performTask { [weak self] in
                    guard let self else { return }
                    let command = LifeCommand(action: "backfillCategory", text: batch.token, categoryChange: change)
                    _ = try await writer.run(command)
                    navigationItem.prompt = "已回填 \(batch.count) 笔"
                    changed()
                    reload()
                }
            }
        }
    }
}
