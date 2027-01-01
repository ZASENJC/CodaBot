import Foundation

/// 选择模型时要用到的条目信息。账号目录和内核自己的模型列表各自转成它，分组与命名共用一套规则。
struct ModelEntry {
    let id: String
    let label: String
    /// 所在分组：Coda 账号是网关给的分类名，合作站点是站点的分组名，自定义供应商是供应商名。
    let group: String
    /// 不带供应商前缀和分组后缀的模型 ID。
    let upstream: String
    var provider: String? = nil
    var sourceId: String? = nil
}

/// 与桌面的 `customModel.ts`、`modelCatalog.ts` 同一套规则，改动时两边一起改。
enum ModelCatalog {
    /// 网关没给分组信息时后端填的占位名。
    static let unnamedGroup = "站点模型"

    /// 网关把主分组之外的条目编成 `<模型>@<URL 编码的分组>`。旧版 `@<UUID>` 认不出分组，留空；
    /// 后缀全是数字的（如 `@20240620`）是模型名的一部分；`custom:<供应商>:<模型>` 原样取模型。
    static func split(_ id: String) -> (model: String, group: String) {
        if id.hasPrefix("custom:") {
            let parts = id.split(separator: ":", maxSplits: 2, omittingEmptySubsequences: false)
            return (parts.count == 3 ? String(parts[2]) : id, "")
        }
        guard let at = id.lastIndex(of: "@"), at > id.startIndex else { return (id, "") }
        let suffix = String(id[id.index(after: at)...])
        if suffix.allSatisfy({ $0.isASCII && $0.isNumber }) { return (id, "") }
        let group = UUID(uuidString: suffix) == nil ? (suffix.removingPercentEncoding ?? suffix).trimmed : ""
        return (String(id[..<at]), group)
    }

    /// 目录里查不到名称时的写法：只写模型 ID，带分组的写成「模型 · 分组」。
    static func display(_ id: String) -> String {
        if id.hasPrefix("linked:") {
            let parts = id.split(separator: ":", maxSplits: 3, omittingEmptySubsequences: false)
            return parts.count == 4 ? String(parts[3]) + " · 关联账号" : "关联模型"
        }
        let parts = split(id)
        return [parts.model, parts.group].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// 按分组归类，按首次出现的顺序。自定义供应商和账号分组重名时各列一组，前者注明「自定义」。
    static func groups(_ entries: [ModelEntry]) -> [(title: String, entries: [ModelEntry])] {
        var found: [String: Int] = [:]
        var list: [[ModelEntry]] = []
        for entry in entries {
            let key = (entry.provider.map { "custom:\($0):" } ?? entry.sourceId.map { "linked:\($0):" } ?? "") + entry.group
            if let index = found[key] {
                list[index].append(entry)
            } else {
                found[key] = list.count
                list.append([entry])
            }
        }
        let account = Set(entries.filter { $0.provider == nil }.map(\.group))
        return list.map { group in
            let title = group[0].group
            return (group[0].provider != nil && account.contains(title) ? title + "（自定义）" : title, group)
        }
    }

    /// 同一分组里还有同名模型时，补上模型 ID 才分得清。
    static func hint(_ entry: ModelEntry, in group: [ModelEntry]) -> String? {
        group.filter { $0.label == entry.label }.count > 1 ? entry.upstream : nil
    }

    /// 离开分组标题单独写模型时用：别的分组有同名的才补分组，同一分组里还重名再补模型 ID。
    static func name(_ entry: ModelEntry, among entries: [ModelEntry]) -> String {
        guard let group = groups(entries).first(where: { group in group.entries.contains { $0.id == entry.id } }) else { return entry.label }
        func count(_ list: [ModelEntry]) -> Int { list.filter { $0.label == entry.label }.count }
        let elsewhere = count(entries) > count(group.entries)
        return [entry.label, elsewhere ? group.title : nil, hint(entry, in: group.entries)]
            .compactMap { $0?.nilIfEmpty }.joined(separator: " · ")
    }

    /// 已保存的编号对回目录条目，只在内存里解析：原样命中；旧版 `@<UUID>` 归到主条目；
    /// `<模型>@<分组>` 所在的分组成了主分组时，归到那条主条目。
    static func resolve(_ id: String, in models: [ClientModel]) -> ClientModel? {
        let wanted = id.trimmed
        guard !wanted.isEmpty else { return nil }
        if let exact = models.first(where: { $0.modelId == wanted }) { return exact }
        let (model, group) = split(wanted)
        guard model != wanted, !wanted.hasPrefix("custom:"), !wanted.hasPrefix("linked:") else { return nil }
        let same = models.filter { $0.customProviderId == nil && !$0.modelId.hasPrefix("linked:") && ($0.upstreamModelId == model || $0.modelId == model) }
        if !group.isEmpty { return same.first { $0.isPrimary == true && $0.group?.trimmed == group } }
        return same.first { $0.isPrimary == true } ?? same.first { $0.modelId == model }
    }

    /// 按编号写模型名。查不到时由编号推出，同模型在别的分组还在就用它的正式名称。
    static func name(_ id: String, in models: [ClientModel]) -> String {
        if let model = resolve(id, in: models) { return name(ModelEntry(model), among: models.map(ModelEntry.init)) }
        let wanted = id.trimmed
        let (model, group) = split(wanted)
        guard !wanted.hasPrefix("custom:") else { return model }
        if wanted.hasPrefix("linked:") { return "关联账号或模型不可用" }
        let online = models.filter { $0.customProviderId == nil && !$0.modelId.hasPrefix("linked:") }
        let sibling = online.first { ModelEntry($0).upstream == model }
        let peer = group.isEmpty ? nil : online.first { $0.group?.trimmed == group }
        return [sibling?.label ?? model, peer.map { ModelEntry($0).group } ?? group].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

extension ModelEntry {
    init(_ model: ClientModel) {
        self.init(id: model.modelId, label: model.label.nilIfEmpty ?? ModelCatalog.split(model.modelId).model,
                  group: model.providerLabel.trimmed.nilIfEmpty ?? ModelCatalog.unnamedGroup,
                  upstream: model.upstreamModelId?.nilIfEmpty ?? ModelCatalog.split(model.modelId).model,
                  provider: model.customProviderId?.nilIfEmpty, sourceId: model.sourceId)
    }
}
