import UIKit

typealias RelayScope = HarnessSessionAddress

extension HarnessSessionAddress {
    static let global = Self(vendor: "", directory: "", sessionId: "")

    func envelope(_ ticket: String, _ action: RelayAction, _ input: Record = [:], _ epoch: String? = nil) throws -> Record {
        var fields = try self.fields()
        fields["ticket"] = ticket
        fields["action"] = action.rawValue
        fields["input"] = input
        fields["epoch"] = epoch
        return fields
    }
}

/// 接力凭据只存在电脑内存里，电脑重启或闲置一阵就作废；设备仍获批准时重新领取即可，各页面共用同一份。
@MainActor
final class RelayTicket {
    private(set) var value: String
    /// 设备已不在获批名单里：不再自动申请，由用户回到首页重新发起。
    private var revoked = false
    private var renewing: Task<Bool, Error>?
    init(_ value: String) { self.value = value }

    static func pair(_ api: API) async throws -> RelayPair {
        let name = UIDevice.current.userInterfaceIdiom == .pad ? "iPad · Coda Bot" : "iPhone · Coda Bot"
        return try await api.typed(.harnessRelayPair, body: HarnessPairInput(name: name).fields())
    }

    /// `used` 是刚被拒绝的凭据。返回是否换到了新的，凭据没变说明拒绝另有原因。
    func renew(_ api: API, used: String) async throws -> Bool {
        if value != used { return true }
        if revoked { return false }
        if let renewing { return try await renewing.value }
        let request = Task { [weak self] () async throws -> Bool in
            defer { self?.renewing = nil }
            let result = try await Self.pair(api)
            guard let self else { return false }
            guard let next = result.ticket?.nilIfEmpty else { revoked = true; return false }
            value = next
            return next != used
        }
        renewing = request
        return try await request.value
    }
}

@MainActor
struct HarnessRelay {
    let api: API
    let pass: RelayTicket
    var ticket: String { pass.value }
    init(api: API, ticket: String) {
        self.api = api
        pass = RelayTicket(ticket)
    }

    func call(_ scope: RelayScope, _ action: RelayAction, _ input: Record = [:], epoch: String? = nil) async throws -> Record {
        try await renewing { try await api.json(.harnessRelayCommand, scope.envelope($0, action, input, epoch)) }
    }
    func watch(_ scope: RelayScope, event: @escaping (Record) throws -> Void) async throws {
        try await renewing { try await api.stream(.harnessRelayEvents, scope.envelope($0, .events), event: event) }
    }

    /// Science 单聊同样按设备签名，与接力共用凭据（externalKernelDesign §7）。
    func signed(_ endpoint: Endpoint, _ body: Record) async throws -> Record {
        try await renewing { try await api.json(endpoint, Self.stamped(body, $0)) }
    }
    func signedStream(_ endpoint: Endpoint, _ body: Record, event: @escaping (Record) throws -> Void) async throws {
        try await renewing { try await api.stream(endpoint, Self.stamped(body, $0), event: event) }
    }
    private static func stamped(_ body: Record, _ ticket: String) -> Record {
        var fields = body
        fields["ticket"] = ticket
        return fields
    }

    /// 凭据失效时电脑在执行前就拒绝，换新后重试一次不会重复操作。
    private func renewing<T>(_ run: (String) async throws -> T) async throws -> T {
        let used = pass.value
        do { return try await run(used) } catch let error as ServiceError where error.status == 403 {
            guard (try? await pass.renew(api, used: used)) == true else { throw error }
            return try await run(pass.value)
        }
    }
}

/// 工程会话的内核（HD-D4）：电脑上的本机内核，以及在远程主机终端里运行的 TUI（HD2）。
/// `coda` 只用来列出以前的会话，能查看和整理，不能再选（externalKernelDesign §4.1）。
enum HarnessKernel: String, CaseIterable {
    case coda, agy, dsh, codex, grok, claude, claudeCode, tuiCodex, tuiAgy

    static let science: [HarnessKernel] = [.agy, .dsh, .codex]
    static let local = science + [.grok, .claude]
    static let remote: [HarnessKernel] = [.claudeCode, .tuiCodex, .tuiAgy]
    var isRemote: Bool { Self.remote.contains(self) }
    /// 接力请求里的 `vendor`：远程 TUI 统一为 `tui`。
    var vendor: String { isRemote ? "tui" : rawValue }
    /// 远程 TUI 的 CLI 适配器名。
    var adapter: String {
        switch self {
        case .claudeCode: "claudeCode"
        case .tuiCodex: "codex"
        case .tuiAgy: "agy"
        default: rawValue
        }
    }

    var name: String {
        switch self {
        case .coda: "Coda"
        case .agy, .tuiAgy: "Antigravity"
        case .dsh: "DeepSeek Harness"
        case .grok: "Grok Build"
        case .codex, .tuiCodex: "Codex"
        case .claude, .claudeCode: "Claude Code"
        }
    }

    var logoName: String {
        switch self {
        case .coda: "moduleBot"
        case .agy, .tuiAgy: "modelAntigravity"
        case .dsh: "modelDeepseek"
        case .grok: "modelGrok"
        case .codex, .tuiCodex: "kernelCodex"
        case .claude, .claudeCode: "kernelClaudeCode"
        }
    }

    var shortName: String {
        switch self {
        case .dsh: "DeepSeek"
        case .grok: "Grok"
        default: name
        }
    }
}

/// 电脑上的内核状态与默认选择，Harness 新建窗口与 Science 单聊共用。
struct KernelList {
    enum Problem: String {
        case missing = "未安装", signedOut = "需登录", incompatible = "版本不兼容"
    }
    private let rows: [String: Record]
    /// 电脑上 Harness 与 Science 的默认内核，没设过或电脑版本较旧时为空。
    let harness: HarnessKernel?
    let science: HarnessKernel?

    @MainActor
    static func load(_ relay: HarnessRelay, forScience: Bool = false) async throws -> KernelList {
        KernelList(try await relay.call(.global, .kernels), forScience: forScience)
    }

    private init(_ reply: Record, forScience: Bool) {
        let items = reply.rows("kernels").filter { row in
            guard forScience else { return true }
            return HarnessKernel.science.contains { $0.rawValue == row.text("vendor") }
        }
        rows = Dictionary(items.map { ($0.text("vendor"), $0) }, uniquingKeysWith: { a, _ in a })
        harness = HarnessKernel(rawValue: reply.text("default"))
        science = HarnessKernel(rawValue: reply.text("science"))
    }

    func compatibility(_ kernel: HarnessKernel) -> ClientKernelCompatibility? {
        guard !kernel.isRemote, let row = rows[kernel.rawValue],
              let raw = row["compatibility"], JSONSerialization.isValidJSONObject(raw),
              let data = try? JSONSerialization.data(withJSONObject: raw) else { return nil }
        return try? JSONDecoder().decode(ClientKernelCompatibility.self, from: data)
    }

    /// 本机内核不可用时说明原因；远程 TUI 始终可选（远端 CLI 是否装好在开始时才知道）。
    func problem(_ kernel: HarnessKernel) -> Problem? {
        if kernel.isRemote { return nil }
        if compatibility(kernel)?.level == "blocked" { return .incompatible }
        guard kernel != .coda, let info = rows[kernel.rawValue], info.flag("available") else { return .missing }
        return info.text("auth") == "authRequired" ? .signedOut : nil
    }

    func supportsCoda(_ item: HarnessKernel) -> Bool { rows[item.rawValue]?.flag("grokCodaModels") == true }
    var usable: [HarnessKernel] { HarnessKernel.local.filter { problem($0) == nil } }

    /// 依次看给出的选择；都不能用时，只有一个可用内核就用它，否则由用户点选。
    func pick(_ wanted: [HarnessKernel?]) -> HarnessKernel? {
        if let found = wanted.compactMap({ $0 }).first(where: { problem($0) == nil }) { return found }
        return usable.count == 1 ? usable[0] : nil
    }

    func methods(_ kernel: HarnessKernel) -> [Record] { rows[kernel.rawValue]?.rows("authMethods") ?? [] }
    func supports(_ kernel: HarnessKernel, _ feature: String) -> Bool { rows[kernel.rawValue]?.flag(feature) == true }

    /// 电脑已移除 Coda 内核：以前的会话可以换内核继续。旧版电脑接不上旧对话，不提供。
    var codaRemoved: Bool { rows[HarnessKernel.coda.rawValue]?.flag("available") == false }
}

/// 换内核继续时接着的那段以前的 Coda 会话。
struct OldSession {
    let file: String
    let title: String
}

/// 把矢量品牌图缩到按钮里用的尺寸，保留模板着色。
func fittedImage(_ image: UIImage?, _ side: CGFloat) -> UIImage? {
    guard let image, image.size.width > 0, image.size.height > 0 else { return image }
    let scale = min(side / image.size.width, side / image.size.height)
    let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
    return UIGraphicsImageRenderer(size: size).image { _ in image.draw(in: CGRect(origin: .zero, size: size)) }
        .withRenderingMode(image.renderingMode)
}

/// 对话页标题：会话名在上，「内核 · 模型 · 强度」在下，点按弹出会话设置。
@MainActor
func applyHeading(_ button: UIButton, title: String, subtitle: String) {
    var config = UIButton.Configuration.plain()
    config.title = title
    config.subtitle = subtitle
    config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
        var output = input
        output.font = UIFontMetrics(forTextStyle: .headline).scaledFont(for: .systemFont(ofSize: 16, weight: .semibold), maximumPointSize: 18)
        return output
    }
    config.subtitleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
        var output = input
        output.font = UIFontMetrics(forTextStyle: .caption1).scaledFont(for: .systemFont(ofSize: 12), maximumPointSize: 13)
        output.foregroundColor = .secondaryLabel
        return output
    }
    config.baseForegroundColor = .label
    config.titleAlignment = .leading
    config.titleLineBreakMode = .byTruncatingTail
    config.subtitleLineBreakMode = .byTruncatingTail
    config.contentInsets = headingInsets
    button.configuration = config
    button.accessibilityLabel = title
    button.accessibilityValue = subtitle
    button.accessibilityHint = "模型、思考强度与权限"
    button.invalidateIntrinsicContentSize()
}

/// 标题按钮的宽度与菜单：菜单内容在点开时按当前状态生成。
@MainActor
func prepareHeading(_ button: HeadingButton, in page: UIViewController, load: @escaping @MainActor () async throws -> [UIMenuElement]) {
    button.enableTouchMenu()
    button.menu = UIMenu(children: [ModelMenu.deferred(load)])
    placeHeading(button, in: page, width: 280)
}

/// 导航栏按按钮自身的内容宽度排版，外加的宽度约束不起作用，所以由按钮自己封顶。
final class HeadingButton: UIButton {
    var limit: CGFloat = 190 { didSet { if limit != oldValue { invalidateIntrinsicContentSize() } } }
    override var intrinsicContentSize: CGSize { cap(super.intrinsicContentSize) }
    override func sizeThatFits(_ size: CGSize) -> CGSize { cap(super.sizeThatFits(size)) }
    override func systemLayoutSizeFitting(_ target: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                          verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        cap(super.systemLayoutSizeFitting(target, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical))
    }
    private func cap(_ size: CGSize) -> CGSize { CGSize(width: min(size.width, limit), height: size.height) }
}

/// 标题只用右侧按钮剩下的宽度：放不下时系统会把标题整个收走。`icons` 是图标按钮个数，`handBack` 表示还有「交还」。
@MainActor
func headingLimit(in page: UIViewController, icons: Int, handBack: Bool) -> CGFloat {
    let taken = 144 + CGFloat(icons) * 48 + (handBack ? 76 : 0)
    return min(280, max(80, page.view.bounds.width - taken))
}

/// 导航栏会把自定义视图按胶囊形裁边，文字要离开两端。
let headingInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)

/// 标题左对齐，紧跟返回或侧栏按钮，宽度随文字、不超过上限。
@MainActor
@discardableResult
func placeHeading(_ button: UIButton, in page: UIViewController, width: CGFloat) -> NSLayoutConstraint {
    let limit = button.widthAnchor.constraint(lessThanOrEqualToConstant: width)
    limit.isActive = true
    button.contentHorizontalAlignment = .leading
    button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    let item = UIBarButtonItem(customView: button)
    item.hidesSharedBackground = true
    page.navigationItem.leftItemsSupplementBackButton = true
    page.navigationItem.leftBarButtonItems = (page.navigationItem.leftBarButtonItems ?? []) + [item]
    // 页面仍有 title 供返回菜单使用，不在中间重复显示。
    page.navigationItem.titleView = UIView()
    return limit
}

/// 外部内核的权限相关设置：模式、内核另给的选项，以及 agy 的终端沙盒与完全访问（HD-D11）。
@MainActor
func kernelSettingsMenu(_ kernel: HarnessKernel, options: [AcpOption], settings: Record, from page: UIViewController, modeNote: String? = nil,
                        configure: @escaping (Record) -> Void) -> [UIMenuElement] {
    let choose: (String, String) -> Void = { [weak page] id, value in
        let input: Record = ["configId": id, "value": value]
        guard value == AcpOption.fullAccess else { configure(input); return }
        page?.confirm("开启完全访问？", "越界写文件与运行命令都不再询问，只作用于当前会话。", button: "开启", destructive: true) { configure(input) }
    }
    var rows: [UIMenuElement] = []
    if let full = settings["codaToolsFull"] as? Bool {
        let choices = [false, true].map { enabled in
            UIAction(title: enabled ? "完全访问" : "智能允许", state: enabled == full ? .on : .off) { [weak page] _ in
                guard enabled != full else { return }
                let input: Record = ["configId": "codaToolAccess", "value": enabled ? "full" : "auto"]
                if enabled {
                    page?.confirm("开启工具完全访问？", "本会话使用已开放的 Coda 工具时将跳过普通审批。", button: "开启", destructive: true) { configure(input) }
                } else {
                    configure(input)
                }
            }
        }
        rows.append(UIMenu(title: "Coda 工具授权", subtitle: full ? "完全访问" : "智能允许", image: icon("shield"),
                           options: .singleSelection, children: choices))
    }
    if let mode = options.first(where: \.isMode) {
        let subtitle = [mode.currentName.nilIfEmpty, modeNote].compactMap { $0 }.joined(separator: " · ")
        rows.append(UIMenu(title: mode.name.nilIfEmpty ?? "模式", subtitle: subtitle.nilIfEmpty, image: icon("checkmark.shield"),
                           options: .singleSelection, children: mode.menu(choose: choose)))
    }
    for extra in options where !extra.isModel && !extra.isEffort && !extra.isMode {
        rows.append(UIMenu(title: extra.name, subtitle: extra.currentName.nilIfEmpty,
                           image: icon(extra.id == KernelDesk.planOption ? "list.bullet.clipboard" : "slider.horizontal.3"),
                           options: .singleSelection, children: extra.menu(choose: choose)))
    }
    if kernel == .agy, settings["sandbox"] != nil {
        let sandbox = settings.flag("sandbox"), full = settings.flag("fullAccess")
        rows.append(UIMenu(options: .displayInline, children: [
            touchAction(.selection, title: "终端沙盒", image: icon("shippingbox"), state: sandbox ? .on : .off) { [weak page] _ in
                page?.confirm(sandbox ? "关闭终端沙盒？" : "开启终端沙盒？", "切换会重启 agy，进行中的回复会中断。", button: sandbox ? "关闭" : "开启") {
                    configure(["settings": ["sandbox": !sandbox]])
                }
            },
            touchAction(.selection, title: "完全访问", image: icon("exclamationmark.shield"),
                        attributes: full ? [] : .destructive, state: full ? .on : .off) { [weak page] _ in
                if full { configure(["settings": ["fullAccess": false]]); return }
                page?.confirm("开启完全访问？", "对所有 agy 会话生效，不再逐项请求授权。切换会重启 agy，进行中的回复会中断。", button: "开启", destructive: true) {
                    configure(["settings": ["fullAccess": true]])
                }
            }
        ]))
    }
    return rows
}

/// 新建窗口里的内核选项：图标、名称与不可用原因。
private final class KernelTile: UIControl {
    let kernel: HarnessKernel
    private let logo = UIImageView()
    private let name = UILabel()
    private let note = UILabel()
    private var chosen = false

    init(_ kernel: HarnessKernel) {
        self.kernel = kernel
        super.init(frame: .zero)
        logo.image = UIImage(named: kernel.logoName)
        logo.contentMode = .scaleAspectFit
        logo.tintColor = .label
        logo.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([logo.widthAnchor.constraint(equalToConstant: 30), logo.heightAnchor.constraint(equalToConstant: 30)])
        name.text = kernel.shortName
        name.font = .preferredFont(forTextStyle: .caption1)
        name.adjustsFontForContentSizeCategory = true
        name.textAlignment = .center
        name.lineBreakMode = .byTruncatingTail
        note.font = .preferredFont(forTextStyle: .caption2)
        note.adjustsFontForContentSizeCategory = true
        note.textColor = .secondaryLabel
        note.isHidden = true
        let stack = UIStackView(arrangedSubviews: [logo, name, note])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 4
        stack.isUserInteractionEnabled = false
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 4),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            stack.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 8),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 78)
        ])
        layer.cornerRadius = 16
        layer.cornerCurve = .continuous
        isAccessibilityElement = true
        accessibilityLabel = kernel.name
    }
    required init?(coder: NSCoder) { nil }

    func show(selected: Bool, problem: String?, enabled: Bool) {
        chosen = selected
        backgroundColor = selected ? .secondarySystemFill : .clear
        note.text = problem
        note.isHidden = problem == nil
        isEnabled = enabled
        alpha = enabled || selected ? 1 : 0.45
        accessibilityTraits = selected ? [.button, .selected] : enabled ? .button : [.button, .notEnabled]
        accessibilityValue = problem
    }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.12) { self.alpha = self.isHighlighted ? 0.6 : (self.isEnabled || self.chosen ? 1 : 0.45) } }
    }
}

/// 外部内核的会话配置项：模型、思考强度、模式以及内核另给的选项。
struct AcpOption {
    /// Codex 与 dsh 的完全访问预设：只作用于当前会话，不记住。
    static let fullAccess = "danger-full-access"
    struct Choice {
        let value: String
        let name: String
        let detail: String
        let group: String
        /// 模型从哪条路来：`coda`、`coda-custom`，其余是内核自带。
        let route: String

        var isCoda: Bool { route == "coda" || route == "coda-custom" }
        /// 所在分组。Coda 的模型把站点分组或供应商名放在说明里，内核自带的用它自己的分组名。
        var part: String { isCoda ? (detail == ModelCatalog.unnamedGroup ? "" : detail) : group }
    }
    let id: String
    let name: String
    let category: String
    let current: String
    let choices: [Choice]

    init(_ record: Record) {
        id = record.text("id")
        name = record.text("name")
        category = record.text("category")
        current = record.text("currentValue")
        choices = record.rows("options").map {
            Choice(value: $0.text("value"), name: $0.text("name", $0.text("value")), detail: $0.text("description"),
                   group: $0.text("groupName", $0.text("group")), route: $0.text("group"))
        }
    }
    var isModel: Bool { id == "model" || category == "model" }
    var isEffort: Bool { id == "thought_level" || id == "reasoning_effort" || category == "thought_level" }
    var isMode: Bool { id == "mode" || (category == "mode" && id != "collaborationMode") }
    var currentName: String {
        let selected = choices.first { $0.value == current }
        guard isModel else { return selected?.name ?? "" }
        guard let model = selected else { return ModelCatalog.display(Self.modelId(current)) }
        // 内核自带的分组可能和站点分组重名（如都叫 Codex），注明是自带的。
        let coda = Set(choices.filter(\.isCoda).map(\.part))
        func entry(_ choice: Choice) -> ModelEntry {
            let part = choice.part.nilIfEmpty ?? choice.group
            return ModelEntry(id: choice.value, label: choice.name,
                              group: !choice.isCoda && coda.contains(part) ? part + "（自带）" : part,
                              upstream: ModelCatalog.split(Self.modelId(choice.value)).model,
                              provider: choice.route == "coda-custom" ? part : nil)
        }
        return ModelCatalog.name(entry(model), among: choices.map(entry))
    }

    /// `dsh` 的模型值是 JSON 编码的 `["路由","模型"]`，图标按真实模型取。
    static func modelId(_ value: String) -> String {
        guard value.hasPrefix("["), let data = value.data(using: .utf8),
              let pair = try? JSONSerialization.jsonObject(with: data) as? [String], pair.count == 2 else { return value }
        return pair[1]
    }

    @MainActor
    func menu(icons: Bool = false, choose: @escaping (String, String) -> Void) -> [UIMenuElement] {
        let option = self
        func action(_ choice: Choice) -> UIAction {
            let item = touchAction(.selection, title: choice.name,
                                   image: icons ? ModelIcon.image(for: Self.modelId(choice.value)) : nil,
                                   state: choice.value == option.current ? .on : .off) { _ in
                if choice.value != option.current { choose(option.id, choice.value) }
            }
            item.subtitle = choice.isCoda ? nil : choice.detail.nilIfEmpty
            return item
        }
        guard isModel else { return choices.map(action) }
        // 先分来源，来源里再分组；只有一个来源时不写来源。
        let sources = Set(choices.map(\.group))
        var found: [String: Int] = [:]
        var parts: [[Choice]] = []
        for choice in choices {
            let key = choice.group + "\n" + choice.part
            if let index = found[key] {
                parts[index].append(choice)
            } else {
                found[key] = parts.count
                parts.append([choice])
            }
        }
        return ModelMenu.grouped(parts.map { list in
            let first = list[0], coda = first.isCoda && !first.part.isEmpty
            return ModelMenu.Group(title: coda ? first.part : first.group, source: coda && sources.count > 1 ? first.group : "",
                                   selected: list.contains { $0.value == option.current }, rows: list.map(action))
        })
    }
}

/// 思考强度的档位与名称，与桌面滑块同一份。
enum HarnessEffort {
    static let order = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"]
    private static let labels = ["off": "关闭", "minimal": "最小", "low": "低", "medium": "中", "high": "高",
                                 "xhigh": "极高", "max": "最大", "ultra": "极致"]

    static func label(_ level: String) -> String { level.isEmpty ? "默认" : labels[level] ?? level }

    /// 模型没声明时用通用档位；只有 `off` 表示不支持调节。
    static func levels(_ declared: [String]?) -> [String] {
        let list = (declared?.isEmpty == false ? declared! : ["low", "medium", "high"]).filter { order.contains($0) }
        if list == ["off"] { return [] }
        return order.filter { list.contains($0) }
    }
}

/// 按电脑、工程和内核记住上次的模型、强度与模式，新建时作为默认值。
enum HarnessMemory {
    private static func key(_ api: API, _ directory: String, _ suffix: String) -> String {
        "coda.harness." + (api.device ?? "") + "." + directory + "." + suffix
    }
    static func kernel(_ api: API, _ directory: String) -> HarnessKernel? {
        UserDefaults.standard.string(forKey: key(api, directory, "kernel")).flatMap { HarnessKernel(rawValue: $0) }
    }
    static func setKernel(_ kernel: HarnessKernel, _ api: API, _ directory: String) {
        UserDefaults.standard.set(kernel.rawValue, forKey: key(api, directory, "kernel"))
    }
    static func choices(_ kernel: HarnessKernel, _ api: API, _ directory: String) -> [String: String] {
        UserDefaults.standard.dictionary(forKey: key(api, directory, kernel.rawValue)) as? [String: String] ?? [:]
    }
    static func save(_ values: [String: String], _ kernel: HarnessKernel, _ api: API, _ directory: String) {
        UserDefaults.standard.set(values, forKey: key(api, directory, kernel.rawValue))
    }
    /// 远程位置：上次用的主机与远端目录。
    static func place(_ api: API, _ directory: String) -> (host: String, cwd: String) {
        let saved = UserDefaults.standard.dictionary(forKey: key(api, directory, "place")) as? [String: String] ?? [:]
        return (saved["host"] ?? "", saved["cwd"] ?? "")
    }
    static func setPlace(host: String, cwd: String, _ api: API, _ directory: String) {
        UserDefaults.standard.set(["host": host, "cwd": cwd], forKey: key(api, directory, "place"))
    }
}

@MainActor
final class SessionControl {
    let relay: HarnessRelay
    let scope: RelayScope
    private(set) var epoch: String?
    private var heartbeat: Task<Void, Never>?
    private var acquiring: Task<String, Error>?
    private var version = UUID()
    /// 控制权变化：本机是否控制、原因（空串表示无需提示）。
    var changed: ((Bool, String) -> Void)?
    var active: Bool { epoch != nil }

    init(_ relay: HarnessRelay, _ scope: RelayScope) {
        self.relay = relay
        self.scope = scope
        NotificationCenter.default.addObserver(self, selector: #selector(background), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    deinit { heartbeat?.cancel() }
    @objc private func background() { release() }

    /// 发送即接管（HD-D7）：写操作前自动申请这一会话的控制权，同时发起的写操作共用一次申请。
    /// 登记在申请任务里完成，等待者拿到结果时控制权已经生效。
    @discardableResult
    func ensure() async throws -> String {
        if let epoch { return epoch }
        if let acquiring { return try await acquiring.value }
        let token = version
        let request = Task { [weak self, relay, scope] () async throws -> String in
            let id: String
            do {
                let response = try await relay.call(scope, .take)
                guard let value = response.text("epoch").nilIfEmpty else { throw ServiceError("电脑未授予控制权") }
                id = value
            } catch {
                if let self, token == self.version { self.acquiring = nil }
                throw error
            }
            if let self, token == self.version { self.acquiring = nil }
            guard let self, token == self.version, UIApplication.shared.applicationState == .active else {
                Task { _ = try? await relay.call(scope, .release, epoch: id) }
                throw CancellationError()
            }
            self.granted(id)
            return id
        }
        acquiring = request
        return try await request.value
    }

    private func granted(_ id: String) {
        epoch = id
        heartbeat = Task { [weak self, relay, scope] in
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(7))
                    _ = try await relay.call(scope, .heartbeat, epoch: id)
                } catch {
                    if self?.epoch == id { self?.release(error.localizedDescription) }
                    return
                }
            }
        }
        changed?(true, "")
    }

    func release(_ reason: String = "") {
        version = UUID()
        acquiring = nil
        let old = epoch
        epoch = nil
        heartbeat?.cancel()
        heartbeat = nil
        guard let old else { return }
        changed?(false, reason)
        Task { [relay, scope] in _ = try? await relay.call(scope, .release, epoch: old) }
    }

    /// `expected` 用于终端这类必须沿用同一代控制权的连续输入，其余写操作按需自动接管。
    @discardableResult
    func send(_ action: RelayAction, _ input: Record = [:], expected: String? = nil) async throws -> Record {
        let id: String
        if let expected {
            guard expected == epoch else { throw ServiceError("控制权已变化，请重试") }
            id = expected
        } else {
            id = try await ensure()
        }
        do {
            // 电脑已按这一代控制权执行：途中交还（如切到后台）也照常返回，免得已送达的消息被当成没发出而重发。
            return try await relay.call(scope, action, input, epoch: id)
        } catch let err as ServiceError {
            if epoch == id && [401, 403, 409, 502, 503, 504].contains(err.status) { release(err.localizedDescription) }
            throw err
        }
    }

    func toggle(from page: UIViewController) {
        if active { TouchFeedback.play(.stop); release(); return }
        TouchFeedback.play(.tap)
        page.performTask { [weak self, weak page] in
            guard let self else { return }
            try await ensure()
            if let page { TouchFeedback.play(.success, from: page) }
        }
    }
}

/// 电脑给出的活动时间与会话状态，工程列表和会话列表共用。
@MainActor
private enum Activity {
    private static let stamp: ISO8601DateFormatter = {
        let format = ISO8601DateFormatter()
        format.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return format
    }()
    private static let plainStamp = ISO8601DateFormatter()
    private static let relative: RelativeDateTimeFormatter = {
        let format = RelativeDateTimeFormatter()
        format.unitsStyle = .short
        return format
    }()

    static func when(_ value: String) -> String {
        guard let date = stamp.date(from: value) ?? plainStamp.date(from: value) else { return "" }
        return relative.localizedString(for: date, relativeTo: Date())
    }

    /// 橙点等待处理，转圈进行中，蓝点表示结束后还没看过。
    static func badge(attention: Bool, running: Bool, unread: Bool) -> UIView? {
        if attention || (unread && !running) {
            let dot = UIView(frame: CGRect(x: 0, y: 0, width: 10, height: 10))
            dot.backgroundColor = attention ? .systemOrange : .systemBlue
            dot.layer.cornerRadius = 5
            dot.isAccessibilityElement = true
            dot.accessibilityLabel = attention ? "等待处理" : "未读"
            return dot
        }
        guard running else { return nil }
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        spinner.accessibilityLabel = "进行中"
        return spinner
    }
}

/// 各工程最近一次取到的会话列表（HD-D12），先显示再按修订号校验。只留在内存里，按账号和电脑隔离。
@MainActor
enum SessionCache {
    private static var owner = ""
    private static var lists: [String: (revision: String, rows: [Record])] = [:]
    /// 与桌面同一规则：运行中的会话结束时没在看，就记为未读，打开后清除。只留在内存里。
    private static var unread = Set<String>()
    private static var viewing = ""

    private static func mark(_ directory: String, _ row: Record) -> String {
        [directory, row.text("kernel"), row.text("sessionId")].joined(separator: "\n")
    }
    static func isUnread(_ directory: String, _ row: Record) -> Bool { unread.contains(mark(directory, row)) }
    static func open(_ directory: String, _ row: Record) {
        viewing = mark(directory, row)
        unread.remove(viewing)
    }
    static func close() { viewing = "" }

    private static func enter(_ api: API) {
        let current = "\(api.generation)|\(api.device ?? "")"
        if owner != current { owner = current; lists.removeAll(); unread.removeAll(); viewing = "" }
    }
    static func list(_ relay: HarnessRelay, _ directory: String) -> (revision: String, rows: [Record])? {
        enter(relay.api)
        return lists[directory]
    }
    /// 电脑按修订号比较，没变化时只回 `unchanged`。返回列表是否有变化。
    @discardableResult
    static func fetch(_ relay: HarnessRelay, _ directory: String) async throws -> Bool {
        let scope = RelayScope(vendor: "", directory: directory, sessionId: "")
        let known = list(relay, directory)
        let result = try await relay.call(scope, .sessions, ["since": known?.revision ?? ""])
        try relay.api.validate()
        if result.flag("unchanged") { return false }
        enter(relay.api)
        let rows = result.rows("sessions")
        let ran = Set((known?.rows ?? []).filter { $0.flag("running") }.map { mark(directory, $0) })
        for row in rows {
            let id = mark(directory, row)
            if row.flag("running") { unread.remove(id) } else if ran.contains(id), id != viewing { unread.insert(id) }
        }
        lists[directory] = (result.text("revision"), rows)
        return true
    }
    /// 本机刚改过会话时不沿用旧修订号，下次一定取回完整列表。
    static func expire(_ relay: HarnessRelay, _ directory: String) {
        if let known = list(relay, directory) { lists[directory] = ("", known.rows) }
    }
}

/// Harness 只走接力（HD-D1、HD-D2）：进入即列出电脑上的工程，远程主机与终端放在顶栏。
final class HarnessPage: ListPage {
    private let api: API
    private var pairing: Task<Void, Never>?
    /// 正在等待批准的校验码和它首次出现的时间。
    private var waiting: (code: String, since: Date)?
    private var relay: HarnessRelay?
    private var projects: [Record] = []
    private var checking: Task<Void, Never>?

    init(_ api: API) {
        self.api = api
        super.init("Harness", empty: "在电脑 Harness 中打开工程")
        source = { [weak self] in try await self?.loadRelay() ?? [] }
        let hosts = buttonItem("terminal", "远程主机与终端") { [weak self] in
            guard let self, let relay else { return }
            push(HostPage(relay))
        }
        hosts.isEnabled = false
        navigationItem.rightBarButtonItem = hosts
    }
    required init?(coder: NSCoder) { nil }
    deinit { pairing?.cancel(); checking?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if waiting != nil && pairing == nil { reload() }
        else if let relay, !sections.isEmpty {
            // 从会话列表返回：先用已有缓存更新，再补齐还没取到的工程。
            sections = build(relay)
            checkActivity(relay)
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        pairing?.cancel()
        pairing = nil
        checking?.cancel()
    }

    private func loadRelay() async throws -> [Section] {
        pairing?.cancel()
        let result: RelayPair
        do { result = try await RelayTicket.pair(api) }
        catch let error as ServiceError where error.status == 404 { throw ServiceError("请更新电脑端 Coda") }
        catch {
            // 被拒绝或断开后校验码已失效，清掉旧码，改为显示错误和「重新加载」。
            if waiting != nil, !Task.isCancelled {
                waiting = nil
                sections = []
            }
            throw error
        }
        try Task.checkCancellation()
        if result.status == "pending" {
            let code = result.code ?? ""
            // 电脑换了新码就重新计时，切到后台再回来也不会误判过期。
            if waiting?.code != code { waiting = (code, Date()) }
            guard let waiting, Date().timeIntervalSince(waiting.since) < 175 else {
                self.waiting = nil
                return [Section("校验码已过期", [Item("重新发起", symbol: "arrow.clockwise", accessory: UITableViewCell.AccessoryType.none) { [weak self] in
                    self?.reload()
                }])]
            }
            pairing = Task { [weak self] in
                try? await Task.sleep(for: .seconds(3))
                if !Task.isCancelled && self?.viewIfLoaded?.window != nil { self?.reload() }
            }
            return [Section("在电脑上核对", [Item(code, "设置 → 设备互联", symbol: "lock.shield")])]
        }
        waiting = nil
        guard result.status == "ready", let ticket = result.ticket?.nilIfEmpty else { throw ServiceError("请重新申请可信设备授权") }
        let relay = HarnessRelay(api: api, ticket: ticket)
        self.relay = relay
        navigationItem.rightBarButtonItem?.isEnabled = true
        projects = try await relay.call(.global, .projects).rows("projects")
        checkActivity(relay)
        return build(relay)
    }

    private func build(_ relay: HarnessRelay) -> [Section] {
        [Section("", projects.map { project in
            let directory = project.text("directory")
            let name = project.text("name", (directory as NSString).lastPathComponent)
            // 电脑已按最近活动排序，第一条就是最新的。
            let latest = active(relay, directory).first?.text("modified")
            let detail = [latest.map(Activity.when)?.nilIfEmpty, directory].compactMap { $0 }.joined(separator: " · ")
            return Item(name, detail, symbol: "folder", id: directory) { [weak self] in
                self?.push(ProjectPage(relay, directory: directory, name: name))
            }
        })]
    }

    private func active(_ relay: HarnessRelay, _ directory: String) -> [Record] {
        SessionCache.list(relay, directory)?.rows.filter { !$0.flag("archived") } ?? []
    }

    /// 工程列表先出来，再逐个补上最近活动和进行中标记，同时为会话列表备好缓存。最多三个工程同时读取。
    private func checkActivity(_ relay: HarnessRelay) {
        checking?.cancel()
        let directories = projects.map { $0.text("directory") }
        checking = Task { [weak self] in
            await withTaskGroup(of: Void.self) { group in
                for lane in 0..<3 {
                    group.addTask { @MainActor [weak self] in
                        for index in stride(from: lane, to: directories.count, by: 3) {
                            guard !Task.isCancelled else { return }
                            guard (try? await SessionCache.fetch(relay, directories[index])) == true,
                                  let self, !Task.isCancelled, self.relay?.ticket == relay.ticket, !sections.isEmpty else { continue }
                            sections = build(relay)
                        }
                    }
                }
            }
        }
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        cell.accessoryView = nil
        let id = sections[indexPath.section].items[indexPath.row].id
        if let relay, !id.isEmpty {
            let rows = active(relay, id)
            cell.accessoryView = Activity.badge(attention: rows.contains { $0.flag("attention") }, running: rows.contains { $0.flag("running") },
                                                unread: rows.contains { SessionCache.isUnread(id, $0) })
        }
        return cell
    }
}

/// 一个工程的全部会话（HD-D3），各内核合并，按最近活动排序。
private final class ProjectPage: ListPage, UISearchResultsUpdating {
    let relay: HarnessRelay
    let directory: String
    private var rows: [Record] { SessionCache.list(relay, directory)?.rows ?? [] }
    /// 界面上这份列表的修订号。缓存也会被工程列表更新，不能只看自己这次有没有取到变化。
    private var shown = ""
    private var polling: Task<Void, Never>?
    private var appeared = false
    private var showArchived = false
    private let search = UISearchController(searchResultsController: nil)
    private var term = ""
    init(_ relay: HarnessRelay, directory: String, name: String) {
        self.relay = relay
        self.directory = directory
        super.init(name, empty: "还没有会话")
        source = { [weak self] in
            guard let self else { return [] }
            try await SessionCache.fetch(relay, directory)
            return build()
        }
        if !rows.isEmpty { sections = build() }
        navigationItem.rightBarButtonItems = [
            buttonItem("plus", "新建会话") { [weak self] in self?.create() },
            buttonItem("arrow.triangle.branch", "Git 变更") { [weak self] in self?.changes() },
            buttonItem("folder", "文件") { [weak self] in
                guard let self else { return }
                push(FilesPage(relay, directory: directory))
            }
        ]
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.searchBar.placeholder = "搜索会话"
        navigationItem.searchController = search
        // 系统默认放在屏幕底部，会被模块底栏挡住。
        navigationItem.preferredSearchBarPlacement = .stacked
    }

    func updateSearchResults(for searchController: UISearchController) {
        let next = searchController.searchBar.text?.trimmed ?? ""
        guard next != term else { return }
        term = next
        sections = build()
        showEmpty()
    }

    private func showEmpty() {
        guard sections.isEmpty else { tableView.backgroundView = nil; return }
        var state = term.isEmpty ? UIContentUnavailableConfiguration.empty() : .search()
        state.text = term.isEmpty ? emptyMessage : "没有匹配的会话"
        tableView.backgroundView = state.makeContentView()
    }
    required init?(coder: NSCoder) { nil }
    deinit { polling?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if appeared {
            // 刚看过的会话先按最新状态更新，再恢复未读判断。
            Task { [weak self] in
                await self?.refresh()
                if self?.viewIfLoaded?.window != nil { SessionCache.close() }
            }
        }
        appeared = true
        polling?.cancel()
        polling = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(6))
                guard !Task.isCancelled, let self, viewIfLoaded?.window != nil else { return }
                await refresh()
            }
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        polling?.cancel()
        polling = nil
    }

    /// 后台刷新不打扰：失败时保留当前列表，下一轮再取。
    private func refresh() async {
        guard (try? await SessionCache.fetch(relay, directory)) != nil,
              SessionCache.list(relay, directory)?.revision != shown else { return }
        sections = build()
        showEmpty()
    }

    /// 不同内核的会话编号可能相同，行以「内核:编号」区分。
    private func key(_ row: Record) -> String { row.text("kernel") + ":" + row.text("sessionId") }

    /// 与桌面左栏相同：已归档的会话收在最后一组，点开才列出。
    private func build() -> [Section] {
        shown = SessionCache.list(relay, directory)?.revision ?? ""
        let item = { [self] (row: Record) -> Item? in
            guard let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
            let mark = kernel.isRemote ? "远程" : kernel == .coda ? "只能查看" : ""
            let detail = [mark, Activity.when(row.text("modified"))].filter { !$0.isEmpty }.joined(separator: " · ")
            return Item(row.text("title", "新对话"), detail, symbol: kernel.logoName,
                        id: key(row)) { [weak self] in self?.open(row, kernel) }
        }
        if !term.isEmpty {
            // 搜索时已归档的会话直接列出，不必先展开。
            let found = rows.filter { $0.text("title").range(of: term, options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive]) != nil }
            let open = found.filter { !$0.flag("archived") }.compactMap(item), old = found.filter { $0.flag("archived") }.compactMap(item)
            return [Section("", open), Section("已归档", old)].filter { !$0.items.isEmpty }
        }
        let active = rows.filter { !$0.flag("archived") }.compactMap(item)
        let archived = rows.filter { $0.flag("archived") }.compactMap(item)
        var result = active.isEmpty ? [] : [Section("", active)]
        if !archived.isEmpty {
            let toggle = Item("已归档 \(archived.count)", "", symbol: showArchived ? "chevron.down" : "chevron.right",
                              accessory: UITableViewCell.AccessoryType.none) { [weak self] in
                guard let self else { return }
                showArchived.toggle()
                sections = build()
            }
            result.append(Section("", [toggle] + (showArchived ? archived : [])))
        }
        return result
    }

    private func row(at indexPath: IndexPath) -> Record? {
        guard sections.indices.contains(indexPath.section),
              sections[indexPath.section].items.indices.contains(indexPath.row) else { return nil }
        let id = sections[indexPath.section].items[indexPath.row].id
        return id.isEmpty ? nil : rows.first { key($0) == id }
    }

    override func tableView(_ tableView: UITableView,
                            trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard let row = row(at: indexPath), let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
        let archived = row.flag("archived")
        let archive = UIContextualAction(style: .normal, title: archived ? "恢复" : "归档") { [weak self] _, _, done in
            TouchFeedback.play(.selection)
            self?.manage(row, kernel, .archive, ["archived": !archived])
            done(true)
        }
        archive.image = icon(archived ? "tray.and.arrow.up" : "archivebox")
        let remove = UIContextualAction(style: .destructive, title: "删除") { [weak self] _, _, done in
            self?.confirmRemove(row, kernel)
            done(false)
        }
        remove.image = icon("trash")
        return UISwipeActionsConfiguration(actions: [remove, archive])
    }

    override func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                            point: CGPoint) -> UIContextMenuConfiguration? {
        guard let row = row(at: indexPath), let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
        let archived = row.flag("archived")
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
            var items: [UIMenuElement] = []
            if kernel != .agy && kernel != .claude {
                items.append(touchAction(title: "重命名", image: icon("pencil")) { _ in self?.rename(row, kernel) })
            }
            items.append(touchAction(.selection, title: archived ? "恢复" : "归档",
                                     image: icon(archived ? "tray.and.arrow.up" : "archivebox")) { _ in
                self?.manage(row, kernel, .archive, ["archived": !archived])
            })
            items.append(touchAction(title: "删除", image: icon("trash"), attributes: .destructive) { _ in
                self?.confirmRemove(row, kernel)
            })
            return UIMenu(children: items)
        }
    }

    /// 管理操作与桌面左栏共用电脑上的同一份数据，做完立即重新取列表。
    private func manage(_ row: Record, _ kernel: HarnessKernel, _ action: RelayAction, _ input: Record = [:]) {
        let target = RelayScope(vendor: kernel.vendor, directory: directory, sessionId: row.text("sessionId"))
        performTask { [weak self] in
            guard let self else { return }
            _ = try await relay.call(target, action, input)
            SessionCache.expire(relay, directory)
            await refresh()
        }
    }

    private func rename(_ row: Record, _ kernel: HarnessKernel) {
        let alert = UIAlertController(title: "重命名", message: nil, preferredStyle: .alert)
        alert.addTextField { field in
            field.text = row.text("title")
            field.clearButtonMode = .whileEditing
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "保存", style: .default) { [weak self, weak alert] _ in
            guard let name = alert?.textFields?.first?.text?.trimmed, !name.isEmpty else { return }
            self?.manage(row, kernel, .rename, ["name": String(name.prefix(80))])
        })
        present(alert, animated: true)
    }

    /// 确认文案与桌面一致：远程会话说明终端会一并结束、远端记录保留。
    private func confirmRemove(_ row: Record, _ kernel: HarnessKernel) {
        let title: String
        let message: String
        switch kernel {
        case .coda:
            title = "移除历史对话"
            message = "确定要移除历史对话「\(row.text("title", "未命名对话"))」吗？此操作不可撤销。"
        case .agy, .dsh, .codex, .grok, .claude:
            title = "移除会话"
            message = "是否移除会话？"
        default:
            title = "删除 \(kernel.name) 会话"
            message = row.flag("open")
                ? "删除后列表不再显示这个会话，远端终端里的 \(kernel.name) 会一并结束。远端的会话记录保留。"
                : "删除后列表不再显示这个会话。远端的会话记录保留。"
        }
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "删除", style: .destructive) { [weak self] _ in
            self?.manage(row, kernel, .remove)
        })
        present(alert, animated: true)
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        cell.accessoryView = nil
        guard sections.indices.contains(indexPath.section), sections[indexPath.section].items.indices.contains(indexPath.row),
              var config = cell.contentConfiguration as? UIListContentConfiguration else { return cell }
        let id = sections[indexPath.section].items[indexPath.row].id
        config.imageProperties.maximumSize = CGSize(width: 26, height: 26)
        config.imageProperties.reservedLayoutSize = CGSize(width: 30, height: 30)
        config.imageProperties.cornerRadius = 0
        config.imageProperties.tintColor = .label
        cell.contentConfiguration = config
        guard let row = rows.first(where: { key($0) == id }) else { return cell }
        cell.accessoryView = Activity.badge(attention: row.flag("attention"), running: row.flag("running"),
                                            unread: SessionCache.isUnread(directory, row))
        return cell
    }

    private func open(_ row: Record, _ kernel: HarnessKernel) {
        let target = RelayScope(vendor: kernel.vendor, directory: directory, sessionId: row.text("sessionId"))
        SessionCache.open(directory, row)
        if kernel.isRemote {
            push(TuiPage(relay, target, title: row.text("title", "新对话"), kernel: kernel))
        } else {
            push(CodingPage(relay, target, title: row.text("title", "新对话"), kernel: kernel))
        }
    }

    private func create() {
        TouchFeedback.play(.tap)
        sheet(NewSessionPage(relay, directory: directory) { [weak self] page in
            self?.push(page)
        }, medium: true)
    }

    private func changes() {
        push(gitChangesPage(relay, directory: directory))
    }
}

/// 新建窗口（HD-D4、HD-D5）：选位置、内核、模型、思考强度和权限，点「开始」进入对话。
/// 内核先看这个工程上次用的，再跟随电脑的默认；都没有又有几个可用时由用户点选。
/// 本机内核的模型目录来自会话，选中时由电脑预建会话并由本机控制，取消或换内核即关闭。
/// 远程 TUI 在所选主机与目录开终端，模型和强度作为启动参数。
/// `origin` 是换内核继续的旧会话，只能选本机内核，第一条消息由电脑附上那段对话。
private final class NewSessionPage: UIViewController, UITextFieldDelegate {
    private let relay: HarnessRelay
    private let directory: String
    private let origin: OldSession?
    private let started: (UIViewController) -> Void
    private var kernel: HarnessKernel?
    private var kernels: KernelList?
    /// 正在读取电脑上的内核状态。
    private var listing = true { didSet { refresh() } }
    private var control: SessionControl?
    private var snapshot: Record = [:]
    private var options: [AcpOption] = []
    private var settings: Record = [:]
    private var hosts: [Record] = []
    private var hostId = ""
    private var tuiModel = ""
    private var tuiEffort = ""
    private var launched = false
    /// 窗口已关闭（没开始）：还在途中的预建、套用和开始都作废。
    private var closed = false
    private let modelSource = UISegmentedControl(items: ["Grok 原生模型", "Coda 模型"])
    /// 上次准备失败：允许再点同一个内核重试。
    private var prepareFailed = false
    private var generation = UUID()
    private var loading = 0 { didSet { refresh() } }

    private let stack = UIStackView()
    private let place = UISegmentedControl(items: ["本机", "远程"])
    private let kernelRow = UIStackView()
    private var tiles: [KernelTile] = []
    private let hint = UILabel()
    private let hostButton = UIButton(type: .system)
    private let cwdField = UITextField()
    private let modelButton = UIButton(type: .system)
    private let effortButton = UIButton(type: .system)
    private let permissionButton = UIButton(type: .system)
    private var hostRow: UIView!
    private var cwdRow: UIView!
    private var modelRow: UIView!
    private var effortRow: UIView!
    private var permissionRow: UIView!
    private let startButton = UIButton(configuration: .filled())
    private let spinner = UIActivityIndicatorView(style: .medium)

    init(_ relay: HarnessRelay, directory: String, continuing origin: OldSession? = nil,
         started: @escaping (UIViewController) -> Void) {
        self.relay = relay
        self.directory = directory
        self.origin = origin
        self.started = started
        super.init(nibName: nil, bundle: nil)
        title = origin == nil ? "新建会话" : "换内核继续"
        kernel = remembered
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = true
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        stack.axis = .vertical
        stack.spacing = 14
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 8),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -20),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -20)
        ])
        place.selectedSegmentIndex = kernel?.isRemote == true ? 1 : 0
        place.addAction(UIAction { [weak self] _ in self?.switchPlace() }, for: .valueChanged)
        place.isHidden = origin != nil
        stack.addArrangedSubview(place)
        kernelRow.axis = .horizontal
        kernelRow.distribution = .fillEqually
        kernelRow.spacing = 8
        stack.addArrangedSubview(kernelRow)
        modelSource.selectedSegmentIndex = 0
        modelSource.addAction(UIAction { [weak self] _ in
            guard let self, let kernel, kernels?.supportsCoda(kernel) == true else { return }
            if modelSource.selectedSegmentIndex == 0 && kernels?.problem(kernel) == .signedOut {
                modelSource.selectedSegmentIndex = 1
                login(kernel)
                return
            }
            select(kernel, initial: true)
        }, for: .valueChanged)
        stack.addArrangedSubview(modelSource)
        hint.font = .preferredFont(forTextStyle: .footnote)
        hint.adjustsFontForContentSizeCategory = true
        hint.textColor = .secondaryLabel
        hint.textAlignment = .center
        hint.numberOfLines = 0
        stack.addArrangedSubview(hint)
        stack.setCustomSpacing(20, after: hint)
        hostRow = row("主机", hostButton)
        stack.addArrangedSubview(hostRow)
        cwdField.placeholder = "远端目录的绝对路径"
        cwdField.font = .monospacedSystemFont(ofSize: 15, weight: .regular)
        cwdField.autocapitalizationType = .none
        cwdField.autocorrectionType = .no
        cwdField.spellCheckingType = .no
        cwdField.clearButtonMode = .whileEditing
        cwdField.returnKeyType = .done
        cwdField.textAlignment = .right
        cwdField.delegate = self
        cwdField.addAction(UIAction { [weak self] _ in self?.refresh() }, for: .editingChanged)
        cwdRow = row("目录", cwdField)
        stack.addArrangedSubview(cwdRow)
        modelRow = row("模型", modelButton)
        stack.addArrangedSubview(modelRow)
        effortRow = row("思考强度", effortButton)
        stack.addArrangedSubview(effortRow)
        permissionRow = row("权限", permissionButton)
        stack.addArrangedSubview(permissionRow)
        startButton.configurationUpdateHandler = { button in
            var style = UIButton.Configuration.filled()
            style.title = "开始"
            style.cornerStyle = .capsule
            style.baseBackgroundColor = .label
            style.baseForegroundColor = .systemBackground
            style.buttonSize = .large
            button.configuration = style
        }
        startButton.addAction(touchAction(.press) { [weak self] _ in self?.start() }, for: .touchUpInside)
        startButton.heightAnchor.constraint(equalToConstant: 50).isActive = true
        stack.setCustomSpacing(24, after: permissionRow)
        stack.addArrangedSubview(startButton)
        let progress = UIBarButtonItem(customView: spinner)
        progress.hidesSharedBackground = true
        navigationItem.rightBarButtonItem = progress
        buildTiles()
        loadKernels()
        if let kernel { select(kernel, initial: true) } else { refresh() }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if !launched && (navigationController?.isBeingDismissed ?? isBeingDismissed) {
            closed = true
            generation = UUID()
            discard()
        }
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
    }

    private func row(_ label: String, _ control: UIView) -> UIView {
        let name = UILabel()
        name.text = label
        name.font = .preferredFont(forTextStyle: .body)
        name.adjustsFontForContentSizeCategory = true
        name.textColor = .secondaryLabel
        name.setContentHuggingPriority(.required, for: .horizontal)
        name.setContentCompressionResistancePriority(.required, for: .horizontal)
        if let button = control as? UIButton {
            var config = UIButton.Configuration.gray()
            config.cornerStyle = .capsule
            config.imagePadding = 6
            config.titleLineBreakMode = .byTruncatingTail
            button.configuration = config
            button.showsMenuAsPrimaryAction = true
            button.preferredMenuElementOrder = .fixed
            button.addAction(UIAction { _ in TouchFeedback.play(.tap) }, for: .menuActionTriggered)
        }
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let spacer = UIView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let line = UIStackView(arrangedSubviews: control is UITextField ? [name, control] : [name, spacer, control])
        line.alignment = .center
        line.spacing = 12
        line.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        return line
    }

    private var remote: Bool { place.selectedSegmentIndex == 1 }

    /// 这个工程上次用的内核。以前的 Coda 不再算数，旧会话只能交给本机内核。
    private var remembered: HarnessKernel? {
        guard let last = HarnessMemory.kernel(relay.api, directory), last != .coda, origin == nil || !last.isRemote else { return nil }
        return last
    }
    private var preferred: HarnessKernel? {
        kernels?.harness.flatMap { origin == nil || !$0.isRemote ? $0 : nil }
    }

    private func buildTiles() {
        for tile in tiles { tile.removeFromSuperview() }
        tiles = (remote ? HarnessKernel.remote : HarnessKernel.local).map { item in
            let tile = KernelTile(item)
            tile.addAction(UIAction { [weak self] _ in self?.tap(item) }, for: .touchUpInside)
            kernelRow.addArrangedSubview(tile)
            return tile
        }
    }

    private func switchPlace() {
        TouchFeedback.play(.selection)
        buildTiles()
        let list = remote ? HarnessKernel.remote : HarnessKernel.local
        let wanted = [remembered, preferred].compactMap { $0 }.filter { list.contains($0) }
        if remote { select(wanted.first ?? list[0], initial: true) }
        else if let next = kernels == nil ? wanted.first : kernels?.pick(wanted) { select(next, initial: true) }
        else { unselect() }
    }

    /// 读不到状态时各内核都当作可选，能不能用由开始时的结果说明。
    private func loadKernels() {
        Task { [weak self, relay] in
            let list = try? await KernelList.load(relay)
            guard let self, !launched, !closed else { return }
            kernels = list
            listing = false
            if let kernel, problem(kernel) == nil {
                if kernel == .claude || kernel == .grok { select(kernel, initial: true) }
                return
            }
            if let next = list?.pick([remembered, preferred]) { select(next, initial: true) } else { unselect() }
        }
    }

    private func problem(_ item: HarnessKernel) -> KernelList.Problem? {
        let issue = kernels?.problem(item)
        if issue == .signedOut, kernels?.supportsCoda(item) == true { return nil }
        return issue
    }

    private func tap(_ item: HarnessKernel) {
        if problem(item) == .signedOut { login(item) } else { select(item) }
    }

    /// 本机没有可用内核时说明怎么办；换内核继续时说明会带上哪段对话。
    private var guide: String? {
        if !remote, let kernels, kernels.usable.isEmpty, problem(.grok) != nil, problem(.claude) != nil {
            return HarnessKernel.local.contains { kernels.problem($0) == .signedOut }
                ? "点按需要登录的内核完成登录" : "请先在电脑的「设置 → 本机内核」安装一个内核"
        }
        return origin.map { "第一条消息会附上「\($0.title)」的对话记录" }
    }

    /// 内核登录（HD-D11）：需要浏览器的步骤在电脑上打开；设备码流程把验证码和网址交给手机。
    private func login(_ item: HarnessKernel) {
        guard !launched else { return }
        let methods = kernels?.methods(item) ?? []
        guard !methods.isEmpty else {
            showError(ServiceError("请在电脑上登录 \(item.name)"))
            return
        }
        TouchFeedback.play(.tap)
        let sheet = UIAlertController(title: "登录 \(item.name)", message: "需要浏览器的步骤会在电脑上打开。", preferredStyle: .actionSheet)
        for method in methods {
            sheet.addAction(dialogAction(title: method.text("name", method.text("id")), style: .default) { [weak self] _ in
                self?.authenticate(item, method.text("id"))
            })
        }
        sheet.addAction(dialogAction(title: "取消", style: .cancel))
        sheet.popoverPresentationController?.sourceView = tiles.first { $0.kernel == item }
        present(sheet, animated: true)
    }

    private func authenticate(_ item: HarnessKernel, _ method: String) {
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            let scope = RelayScope(vendor: item.rawValue, directory: directory, sessionId: "")
            let result = try await relay.call(scope, .login, ["methodId": method])
            let code = result.text("userCode")
            let link = URL(string: result.text("verificationUrl")).flatMap { $0.scheme == "https" ? $0 : nil }
            let message = !code.isEmpty
                ? "在验证页面输入 \(code)。"
                : result.flag("opened") ? "已在电脑上打开登录页，请在电脑上完成登录。" : ""
            if !message.isEmpty {
                let alert = UIAlertController(title: "登录 \(item.name)", message: message, preferredStyle: .alert)
                if let link, !code.isEmpty {
                    alert.addAction(dialogAction(title: "拷贝验证码并打开", style: .default) { _ in
                        UIPasteboard.general.string = code
                        UIApplication.shared.open(link)
                    })
                }
                alert.addAction(dialogAction(title: "好", style: .cancel))
                present(alert, animated: true)
            }
            watchLogin(item)
        }
    }

    /// 登录在电脑或网页上完成后，内核状态随之变化：每隔几秒复查，最多三分钟。
    private func watchLogin(_ item: HarnessKernel) {
        Task { [weak self] in
            for _ in 0..<60 {
                guard let self, viewIfLoaded?.window != nil, !launched else { return }
                if let list = try? await KernelList.load(relay) {
                    kernels = list
                    refresh()
                    if list.problem(item) == nil {
                        TouchFeedback.play(.success)
                        if list.supportsCoda(item) {
                            guard kernel == item else { return }
                            modelSource.selectedSegmentIndex = 0
                            select(item, initial: true)
                        } else if kernel?.isRemote != true {
                            select(item)
                        }
                        return
                    }
                }
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    private func select(_ item: HarnessKernel, initial: Bool = false) {
        guard initial || item != kernel || prepareFailed, problem(item) == nil, !launched, !closed else { return }
        if !initial { TouchFeedback.play(.selection) }
        prepareFailed = false
        discard()
        if item.isRemote != remote {
            place.selectedSegmentIndex = item.isRemote ? 1 : 0
            buildTiles()
        }
        if item != kernel { modelSource.selectedSegmentIndex = 0 }
        // 等电脑返回来源能力和原生登录状态，再按当前选择预建一次。
        if listing && (item == .claude || item == .grok) {
            reset(to: item)
            return
        }
        if kernels?.supportsCoda(item) == true, kernels?.problem(item) == .signedOut {
            modelSource.selectedSegmentIndex = 1
        }
        reset(to: item)
        let token = generation
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            do {
                if item.isRemote { try await prepareRemote(item, token) }
                else { try await prepareDraft(item, token) }
            } catch {
                if token == generation {
                    if kernels?.supportsCoda(item) == true, let list = try? await KernelList.load(relay), token == generation {
                        kernels = list
                    }
                    guard token == generation else { return }
                    prepareFailed = true
                    refresh()
                }
                throw error
            }
            refresh()
        }
    }

    private func reset(to item: HarnessKernel?) {
        kernel = item
        generation = UUID()
        options = []
        settings = [:]
        snapshot = [:]
        refresh()
    }

    /// 还没有选定的内核：等用户点选，或先去装好、登录一个。
    private func unselect() {
        discard()
        reset(to: nil)
    }

    /// 远程位置：主机列表与本工程在各主机上的默认目录；上次用过的主机和目录优先。
    private func prepareRemote(_ kernel: HarnessKernel, _ token: UUID) async throws {
        if hosts.isEmpty {
            let scope = RelayScope(vendor: "tui", directory: directory, sessionId: "")
            let list = try await relay.call(scope, .hosts).rows("hosts")
            guard token == generation else { return }
            hosts = list
            let last = HarnessMemory.place(relay.api, directory)
            let saved = list.first { $0.text("hostId") == last.host }
            let chosen = saved ?? list.first { $0.text("status") == "connected" } ?? list.first
            hostId = chosen?.text("hostId") ?? ""
            cwdField.text = (saved != nil ? last.cwd.nilIfEmpty : nil) ?? chosen?.text("cwd") ?? ""
            if list.isEmpty { throw ServiceError("请先在电脑 Harness 中添加远程主机") }
        }
        guard token == generation else { return }
        let saved = HarnessMemory.choices(kernel, relay.api, directory)
        let choices = TuiModels.choices(relay.api, hostId: hostId, kernel: kernel)
        tuiModel = choices.first { $0.value == saved["model"] }?.value ?? ""
        let levels = TuiModels.efforts(tuiModel, kernel: kernel)
        tuiEffort = levels.contains(saved["effort"] ?? "") ? saved["effort"] ?? "" : ""
    }

    /// 预建会话后，按本工程上次的选择依次套用模型、强度和模式（换模型可能重置强度，所以按顺序来）。
    private func prepareDraft(_ item: HarnessKernel, _ token: UUID) async throws {
        let scope = RelayScope(vendor: item.rawValue, directory: directory, sessionId: "")
        let coda = kernels?.supportsCoda(item) == true && modelSource.selectedSegmentIndex == 1
        let made = try await relay.call(scope, .create, coda ? ["codaModels": true] : [:])
        guard let id = made.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
        let session = SessionControl(relay, RelayScope(vendor: item.rawValue, directory: directory, sessionId: id))
        guard token == generation, !launched else {
            Task { [relay] in _ = try? await relay.call(session.scope, .discard) }
            return
        }
        control = session
        apply(made)
        let saved = HarnessMemory.choices(item, relay.api, directory)
        for (key, pick) in [("model", \AcpOption.isModel), ("effort", \AcpOption.isEffort)] {
            guard token == generation, let option = options.first(where: { $0[keyPath: pick] }),
                  let value = saved[key], value != option.current, value != AcpOption.fullAccess,
                  option.choices.contains(where: { $0.value == value }) else { continue }
            let view = try await session.send(.config, ["configId": option.id, "value": value])
            // 套用途中关窗或换了内核：预建会话已丢弃，这次发送重新拿到的控制权随即交还。
            guard token == generation else {
                session.release()
                return
            }
            apply(view)
        }
    }

    private func apply(_ view: Record) {
        snapshot = view
        options = view.rows("configOptions").map(AcpOption.init)
        if let next = view["settings"] as? Record { settings = next }
        settings["codaToolsFull"] = view["codaToolsFull"] as? Bool
        refresh()
    }

    private func configure(_ input: Record) {
        guard let control, loading == 0 else { return }
        let token = generation
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            let view = try await control.send(.config, input)
            if token == generation { apply(view) }
        }
    }

    private func discard() {
        guard let control else { return }
        self.control = nil
        control.release()
        Task { [relay] in _ = try? await relay.call(control.scope, .discard) }
    }

    private var cwd: String { cwdField.text?.trimmed ?? "" }

    /// 窗口高度随当前内核的选项行数变化，「开始」始终露出。
    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        guard let sheet = navigationController?.sheetPresentationController else { return }
        sheet.detents = [.custom(identifier: .init("content")) { [weak self] context in
            guard let self else { return nil }
            let width = max(0, view.bounds.width - 40)
            let size = stack.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required,
                                                     verticalFittingPriority: .fittingSizeLevel)
            return min(context.maximumDetentValue, max(context.maximumDetentValue * 0.5, size.height + 110))
        }, .large()]
    }

    private func refresh() {
        guard isViewLoaded else { return }
        for tile in tiles {
            let issue = problem(tile.kernel)
            let report = kernels?.compatibility(tile.kernel)
            let warning = report?.level == "partial" ? "部分兼容" : nil
            tile.show(selected: tile.kernel == kernel, problem: issue?.rawValue ?? warning,
                      enabled: issue != .missing && issue != .incompatible && !launched && !closed)
            tile.accessibilityHint = report?.reason ?? warning
        }
        let busy = loading > 0
        if busy || (listing && kernel == nil) { spinner.startAnimating() } else { spinner.stopAnimating() }
        modelSource.setTitle(kernel == .claude ? "Claude 原生模型" : "Grok 原生模型", forSegmentAt: 0)
        modelSource.isHidden = kernel.flatMap { kernels?.supportsCoda($0) } != true
        modelSource.isEnabled = !busy && !launched
        place.isEnabled = !launched
        hint.text = guide
        hint.isHidden = hint.text == nil
        let remoteKernel = kernel?.isRemote == true
        hostRow.isHidden = !remoteKernel
        cwdRow.isHidden = !remoteKernel
        defer {
            if let sheet = navigationController?.sheetPresentationController {
                sheet.animateChanges { sheet.invalidateDetents() }
            }
        }
        guard let kernel else {
            modelRow.isHidden = true
            effortRow.isHidden = true
            permissionRow.isHidden = true
            startButton.isEnabled = false
            return
        }
        let ready = remoteKernel ? !hostId.isEmpty && cwd.hasPrefix("/") : control != nil
        startButton.isEnabled = !busy && !launched && ready
        if remoteKernel { refreshRemote(kernel, busy) } else { refreshDraft(kernel, busy) }
    }

    private func refreshRemote(_ kernel: HarnessKernel, _ busy: Bool) {
        let host = hosts.first { $0.text("hostId") == hostId }
        setChoice(hostButton, host?.text("alias") ?? (busy ? "…" : "选择主机"), image: icon("server.rack"))
        hostButton.menu = UIMenu(options: .singleSelection, children: hosts.map { item in
            let id = item.text("hostId")
            let action = touchAction(.selection, title: item.text("alias", id), state: id == hostId ? .on : .off) { [weak self] _ in
                guard let self, id != hostId else { return }
                hostId = id
                cwdField.text = item.text("cwd")
                let choices = TuiModels.choices(relay.api, hostId: id, kernel: kernel)
                if !choices.contains(where: { $0.value == self.tuiModel }) { tuiModel = "" }
                refresh()
            }
            action.subtitle = item.text("status") == "connected" ? "已连接" : "未连接"
            return action
        })
        hostButton.isEnabled = !hosts.isEmpty && !busy
        let choices = TuiModels.choices(relay.api, hostId: hostId, kernel: kernel)
        modelRow.isHidden = choices.isEmpty
        let label = choices.first { $0.value == tuiModel }?.label ?? "默认"
        setChoice(modelButton, label, image: ModelIcon.image(for: tuiModel))
        modelButton.menu = UIMenu(options: .singleSelection, children: choices.map { choice in
            let action = touchAction(.selection, title: choice.label, image: ModelIcon.image(for: choice.value),
                                     state: (TuiModels.isDefault(choice.value) ? "" : choice.value) == tuiModel ? .on : .off) { [weak self] _ in
                guard let self else { return }
                tuiModel = TuiModels.isDefault(choice.value) ? "" : choice.value
                if !TuiModels.efforts(tuiModel, kernel: kernel).contains(tuiEffort) { tuiEffort = "" }
                refresh()
            }
            action.subtitle = choice.detail.nilIfEmpty
            return action
        })
        modelButton.isEnabled = !busy
        let levels = TuiModels.efforts(tuiModel, kernel: kernel)
        effortRow.isHidden = levels.isEmpty
        setChoice(effortButton, HarnessEffort.label(tuiEffort))
        effortButton.menu = effortMenu(levels, current: tuiEffort) { [weak self] level in self?.tuiEffort = level }
        effortButton.isEnabled = !busy
        permissionRow.isHidden = true
    }

    private func effortMenu(_ levels: [String], current: String, choose: @escaping (String) -> Void) -> UIMenu {
        UIMenu(options: .singleSelection, children: ([""] + levels).map { level in
            touchAction(.selection, title: HarnessEffort.label(level), state: level == current ? .on : .off) { [weak self] _ in
                choose(level)
                self?.refresh()
            }
        })
    }

    private func refreshDraft(_ kernel: HarnessKernel, _ busy: Bool) {
        let choose: (String, String) -> Void = { [weak self] id, value in self?.configure(["configId": id, "value": value]) }
        let model = options.first(where: \.isModel)
        modelRow.isHidden = false
        setChoice(modelButton, model?.currentName.nilIfEmpty ?? (busy ? "…" : "默认"),
                  image: ModelIcon.image(for: AcpOption.modelId(model?.current ?? "")))
        modelButton.menu = model.map { UIMenu(children: $0.menu(icons: true, choose: choose)) }
        modelButton.isEnabled = model != nil && !busy
        let effort = options.first(where: \.isEffort)
        effortRow.isHidden = effort == nil
        setChoice(effortButton, effort?.currentName ?? "")
        effortButton.menu = effort.map { UIMenu(options: .singleSelection, children: $0.menu(choose: choose)) }
        effortButton.isEnabled = !busy
        let permission = kernelSettingsMenu(kernel, options: options, settings: settings, from: self) { [weak self] input in
            self?.configure(input)
        }
        permissionRow.isHidden = permission.isEmpty
        let mode = options.first(where: \.isMode) ?? options.first { $0.id == KernelDesk.planOption }
        let full = settings.flag("fullAccess") || mode?.current == AcpOption.fullAccess
        setChoice(permissionButton, full ? "完全访问" : mode?.currentName.nilIfEmpty ?? "默认",
                  image: icon(full ? "exclamationmark.shield" : "checkmark.shield"))
        permissionButton.menu = UIMenu(children: permission)
        permissionButton.isEnabled = !busy
    }

    private func setChoice(_ button: UIButton, _ title: String, image: UIImage? = nil) {
        var config = button.configuration ?? .gray()
        config.title = title
        config.image = fittedImage(image, 18)
        button.configuration = config
    }

    private func start() {
        guard !launched, loading == 0, let kernel else { return }
        if kernel.isRemote {
            startRemote(kernel)
            return
        }
        guard let control else { return }
        var saved: [String: String] = [:]
        for option in options {
            if option.isModel { saved["model"] = option.current }
            if option.isEffort { saved["effort"] = option.current }
        }
        HarnessMemory.save(saved, kernel, relay.api, directory)
        launch(CodingPage(relay, control.scope, title: snapshot.text("title", "新对话"), kernel: kernel,
                          control: control, snapshot: snapshot, continuing: origin))
    }

    private func startRemote(_ item: HarnessKernel) {
        let host = hostId, path = cwd, model = tuiModel, effort = tuiEffort
        guard !host.isEmpty, path.hasPrefix("/") else { return }
        cwdField.resignFirstResponder()
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            var input: Record = ["hostId": host, "cwd": path, "adapter": item.adapter]
            input["model"] = TuiModels.launchModel(model, kernel: item)
            input["effort"] = effort.nilIfEmpty
            let view = try await relay.call(RelayScope(vendor: "tui", directory: directory, sessionId: ""), .create, input)
            guard let id = view.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
            HarnessMemory.save(["model": model, "effort": effort], item, relay.api, directory)
            HarnessMemory.setPlace(host: host, cwd: path, relay.api, directory)
            let scope = RelayScope(vendor: "tui", directory: directory, sessionId: id)
            // 开终端途中关了窗口或换了内核：结束刚开的终端并删掉这个空会话，与没开始一样。
            guard !closed, !launched, kernel == item else {
                Task { [relay] in _ = try? await relay.call(scope, .remove) }
                return
            }
            launch(TuiPage(relay, scope, title: view.text("title", "新对话"), kernel: item, snapshot: view))
        }
    }

    private func launch(_ page: UIViewController) {
        launched = true
        control = nil
        if let kernel { HarnessMemory.setKernel(kernel, relay.api, directory) }
        refresh()
        let started = started
        dismiss(animated: true) { started(page) }
    }
}

/// 接力会话（HD-D6、HD-D7）：打开即跟看，发送、答复或改设置时自动接管，电脑可随时收回。
/// 以前的 Coda 会话只能查看（externalKernelDesign §4.1），底部换成「换内核继续」。
private final class CodingPage: ConversationPage {
    override var compactSteps: Bool { true }
    let control: SessionControl
    let kernel: HarnessKernel
    private var connected = false
    private var limited = false
    private var writerBusy = false
    private var waiting = false
    private var configuring = false
    private var options: [AcpOption] = []
    private var settings: Record = [:]
    private var connection = 0
    private var notice = ""
    private var pendingView: Record?
    private let heading = HeadingButton(type: .system)
    private var handBack: UIBarButtonItem!
    private var moreItem: UIBarButtonItem!
    private var input: HarnessInput!
    private var commands: [Record] = []
    private var plan: [Record] = []
    private var usage: Record = [:]
    private var agents: [Record] = []
    private var background = false
    private var goalActive = false
    /// 接着哪段旧会话聊：随第一条消息带上，发出后清空。
    private var origin: OldSession?
    /// 旧会话里子代理的记录，只看不能接着聊。
    private let child: Bool
    /// 内核操作、目标与任务。
    private lazy var desk = KernelDesk(control, kernel, page: self)
    private var deciding = false
    /// 内核回合中不能追加输入时，消息先排队，回合结束后按顺序发出；发送失败或手动停止时暂停。
    private var queue: [Queued] = [] { didSet { Self.queues[control.scope.sessionId] = queue.isEmpty ? nil : queue } }
    /// 离开对话页后仍保留未发出的消息，重新打开时先暂停，由用户决定是否继续。
    private static var queues: [String: [Queued]] = [:]
    private var queuePaused = false
    override var allowAppend: Bool { !waiting }
    override var hasInput: Bool { (super.hasInput || !(input?.isEmpty ?? true)) && !waiting }

    private struct Queued {
        let id = UUID()
        let text: String
        let files: [Attachment]
    }

    init(_ relay: HarnessRelay, _ scope: RelayScope, title: String, kernel: HarnessKernel,
         control: SessionControl? = nil, snapshot: Record? = nil, continuing origin: OldSession? = nil, child: Bool = false) {
        self.control = control ?? SessionControl(relay, scope)
        self.kernel = kernel
        self.origin = origin
        self.child = child
        pendingView = snapshot
        super.init(relay.api)
        self.title = title
        if kernel != .coda { avatar = kernel.logoName }
        if let kept = Self.queues[scope.sessionId] {
            queue = kept
            queuePaused = true
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        prepareHeading(heading, in: self) { [weak self] in
            guard let self, canOpenModelMenu else { return [] }
            return try await modelActions()
        }
        handBack = UIBarButtonItem(title: "交还", primaryAction: touchAction(.stop) { [weak self] _ in self?.control.release() })
        moreItem = UIBarButtonItem(image: icon("ellipsis.circle"),
                                   menu: UIMenu(children: [ModelMenu.deferred { [weak self] in try await self?.moreActions() ?? [] }]))
        moreItem.accessibilityLabel = "更多"
        input = HarnessInput(page: self, directory: control.scope.directory)
        input.changed = { [weak self] in self?.updateActions() }
        input.relay = control.relay
        input.commands = { [weak self] in self?.commandList() ?? [] }
        desk.rename = { [weak self] in self?.rename() }
        desk.open = { [weak self] id in self?.openFork(id, "分叉会话") }
        input.panels = { [weak self] in
            [touchAction(title: "Git 变更", image: icon("arrow.triangle.branch")) { [weak self] _ in
                guard let self else { return }
                push(gitChangesPage(control.relay, directory: control.scope.directory))
            }, touchAction(title: "引用文件", image: icon("at")) { [weak self] _ in
                guard let self else { return }
                push(FilesPage(control.relay, directory: control.scope.directory) { [weak self] path in
                    guard let self else { return }
                    input.quote(path)
                    navigationController?.popToViewController(self, animated: true)
                })
            }]
        }
        input.install()
        canWrite = false
        control.changed = { [weak self] active, reason in
            guard let self else { return }
            notice = active ? "" : reason
            showControl()
        }
        showControl()
        if kernel == .coda {
            surface.isHidden = true
            heading.isUserInteractionEnabled = false
            if !child { offerContinue() }
        }
        if let pendingView { apply(pendingView) }
        refreshHeading()
        NotificationCenter.default.addObserver(self, selector: #selector(pause),
                                               name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if liveTask == nil { beginWatch() }
    }
    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        stopWatching()
    }
    @objc private func pause() { stopWatching() }

    override func stopWatching() {
        connected = false
        connection += 1
        control.release()
        super.stopWatching()
    }
    override func resume() { if viewIfLoaded?.window != nil { beginWatch() } }

    private func beginWatch() {
        liveTask?.cancel()
        connection += 1
        let relay = control.relay
        let scope = control.scope
        liveTask = Task { [weak self] in
            do {
                let state = try await relay.call(scope, .open)
                self?.apply(state)
                while self != nil && !Task.isCancelled {
                    var seq = 0
                    var messages: [Record] = []
                    do {
                        try await relay.watch(scope) { [weak self] e in
                            guard let self else { throw CancellationError() }
                            var view = e.object("session")
                            guard view.text("sessionId") == scope.sessionId else { throw ServiceError("会话已变化", status: 409) }
                            switch e.text("type") {
                            case "snapshot": messages = view.rows("messages")
                            case "sessionDelta":
                                let count = e.number("preserve")
                                guard e.number("seq") == seq + 1, count > 0, count <= messages.count else {
                                    throw ServiceError("正在重新同步会话")
                                }
                                messages = Array(messages.prefix(count)) + view.rows("messages")
                                view["messages"] = messages
                            default: return
                            }
                            seq = e.number("seq")
                            self.apply(view)
                        }
                    } catch let error as ServiceError where ![401, 403, 404, 409].contains(error.status) {
                        self?.setStatus(error.localizedDescription)
                    }
                    self?.disconnected("正在恢复跟看…")
                    try await Task.sleep(for: .seconds(2))
                }
            } catch is CancellationError {
            } catch { self?.disconnected(error.localizedDescription) }
        }
    }

    private func disconnected(_ reason: String) {
        connected = false
        connection += 1
        control.release(reason)
        notice = "连接中断"
        canWrite = false
        busy = false
        showControl()
        setStatus(reason)
    }

    /// 旧会话换内核继续：选好内核后另开一个会话，这段记录原样留着。旧版电脑接不上，不显示。
    private func offerContinue() {
        Task { [weak self, relay = control.relay] in
            guard let list = try? await KernelList.load(relay), list.codaRemoved, let self else { return }
            var config = UIButton.Configuration.glass()
            config.title = "换内核继续"
            config.image = icon("arrow.uturn.forward")
            config.imagePadding = 8
            config.cornerStyle = .capsule
            config.buttonSize = .large
            let button = UIButton(configuration: config)
            button.addAction(touchAction { [weak self] _ in self?.continueElsewhere() }, for: .touchUpInside)
            showFooter(button)
        }
    }

    private func continueElsewhere() {
        let old = OldSession(file: control.scope.sessionId, title: title?.nilIfEmpty ?? "旧对话")
        sheet(NewSessionPage(control.relay, directory: control.scope.directory, continuing: old) { [weak self] page in
            self?.push(page)
        }, medium: true)
    }

    /// 只读和断线写在标题上方；控制中只在右上角留「交还」。
    private func showControl() {
        guard isViewLoaded else { return }
        let items: [UIBarButtonItem] = control.active ? [moreItem, handBack] : [moreItem]
        heading.limit = headingLimit(in: self, icons: 1, handBack: control.active)
        navigationItem.rightBarButtonItems = items
        let text = kernel == .coda ? notice.nilIfEmpty ?? "以前的 Coda 会话，只能查看"
            : limited ? (writerBusy ? "其他进程正在写入 · 只读" : "只读") : notice
        if navigationItem.prompt != text.nilIfEmpty { navigationItem.prompt = text.nilIfEmpty }
    }

    private func refreshHeading() {
        guard isViewLoaded else { return }
        let model = options.first(where: \.isModel)?.currentName ?? "", level = options.first(where: \.isEffort)?.currentName ?? ""
        applyHeading(heading, title: title ?? "编程会话", subtitle: [kernel.name, model, level].filter { !$0.isEmpty }.joined(separator: " · "))
    }

    private func apply(_ view: Record) {
        guard view.text("sessionId") == control.scope.sessionId else { return }
        pendingView = nil
        let initial = !connected
        connected = true
        // 重连后的首个快照：断线提示作废。
        if initial, notice == "连接中断" { notice = "" }
        limited = kernel == .coda || view.flag("readOnly")
        writerBusy = view.flag("writerBusy")
        if limited { control.release() }
        canWrite = !limited
        showControl()
        title = view.text("title", title ?? "编程会话")
        options = view.rows("configOptions").map(AcpOption.init)
        busy = view.flag("running")
        background = view.flag("background")
        goalActive = view.object("goal").text("status") == "active"
        lines = Line.history(view.rows("messages"))
        // 被拦下的操作只有 Codex 能放行，要在电脑上做，手机只说明。
        if kernel == .codex {
            for index in lines.indices where lines[index].notice == "guard" && lines[index].note == "error" { lines[index].name = "可在电脑上放行" }
        }
        // 内核已经在消息里写明失败原因时不再重复。
        let turn = lines.lastIndex { $0.role == "user" } ?? 0
        if !busy, let reason = view.text("error").nilIfEmpty, !lines.dropFirst(turn).contains(where: { $0.role == "error" }) {
            lines.append(Line(reason, role: "error", id: "turnError:\(lines.last?.id ?? "")"))
        }
        usage = view.object("contextUsage")
        let cards = lines.compactMap(\.question)
        let asked = view.rows("questions"), retry = view.object("retry")
        if !view.rows("permissions").isEmpty || asked.contains(where: { $0.text("planId").isEmpty })
            || cards.contains(where: { questionRestriction($0) == nil }) {
            setStatus("等待处理请求…", .asking)
        } else if !asked.isEmpty {
            setStatus("计划写好了，等你决定…", .asking)
        } else if let restricted = cards.first {
            showPending(restricted)
        } else if busy, retry.number("attempt") > 0 {
            let count = [retry.number("attempt"), retry.number("max")].filter { $0 > 0 }.map(String.init).joined(separator: "/")
            setStatus(["请求失败，正在重试 \(count)", String(retry.text("message").prefix(80))].filter { !$0.isEmpty }.joined(separator: " · "), .running)
        } else if busy && lines.last?.role == "assistant" {
            setStatus("正在回复…", .writing)
        } else { setStatus(busy ? "正在执行…" : "", .running) }
        if let next = view["settings"] as? Record { settings = next }
        settings["codaToolsFull"] = view["codaToolsFull"] as? Bool
        modelButton.isHidden = options.isEmpty && settings.isEmpty
        if busy, permissionMode != nil {
            showModel("", title: "会话权限", symbol: "checkmark.shield")
        } else {
            let model = options.first(where: \.isModel)
            showModel(AcpOption.modelId(model?.current ?? ""), title: model?.currentName.nilIfEmpty ?? "会话设置",
                      symbol: model == nil ? "slider.horizontal.3" : nil)
        }
        let known = view.rows("commands")
        if desk.update(view) || !(known as NSArray).isEqual(to: commands) {
            commands = known
            input.forgetCommands()
        }
        if !limited, let plan = desk.planCard(lines, asked) { lines.insert(plan.card, at: plan.at) }
        lines += view.rows("permissions").map { .prompt(KernelDesk.permission($0, in: control.scope.directory)) }
        lines += asked.filter { $0.text("planId").isEmpty }.map { .prompt(KernelDesk.question($0)) }
        plan = view.rows("plan")
        agents = view.rows("subAgents")
        showDock()
        refreshHeading()
        render(initial)
        drain()
    }

    /// 旧会话的「⋯」：改名和查看子代理，归档与删除在会话列表里。
    private func oldActions() -> [UIMenuElement] {
        var items: [UIMenuElement] = []
        if !child { items.append(touchAction(title: "重命名", image: icon("pencil")) { [weak self] _ in self?.rename() }) }
        if !agents.isEmpty {
            let relay = control.relay, scope = control.scope
            items.append(UIMenu(title: "子代理", image: icon("person.2"), children: agents.map { agent in
                let action = touchAction(title: agent.text("name", "子代理")) { [weak self] _ in
                    var target = scope
                    target.sessionId = agent.text("file")
                    self?.push(CodingPage(relay, target, title: agent.text("name", "子代理"), kernel: .coda, child: true))
                }
                action.subtitle = ["running": "进行中", "completed": "已完成", "error": "失败", "limited": "达到上限",
                                   "cancelled": "已中断", "inputRequired": "等待回答"][agent.text("status")]
                return action
            }))
        }
        return items.isEmpty ? [UIAction(title: "没有可用操作", attributes: .disabled) { _ in }] : items
    }

    /// 「⋯」（HD-D10）：用量、重命名、分叉与额度，以及内核的审查、压缩、目标和任务。显示哪些由电脑按内核给出。
    private func moreActions() async throws -> [UIMenuElement] {
        if kernel == .coda { return oldActions() }
        let none: [UIMenuElement] = [UIAction(title: limited ? "只读会话" : "没有可用操作", attributes: .disabled) { _ in }]
        guard canWrite else { return none }
        var items: [UIMenuElement] = []
        let relay = control.relay, scope = control.scope
        let used = usage.number("used"), size = usage.number("size")
        if used > 0, size > 0 {
            let detail = "\(used.formatted(.number.notation(.compactName))) / \(size.formatted(.number.notation(.compactName)))"
            items.append(UIAction(title: "上下文 \(min(100, used * 100 / size))%", subtitle: detail, image: icon("gauge.with.dots.needle.33percent"),
                                  attributes: .disabled) { _ in })
        }
        if desk.can("rename") {
            items.append(touchAction(title: "重命名", image: icon("pencil")) { [weak self] _ in self?.rename() })
        }
        let kernels = try? await KernelList.load(relay)
        if kernels?.supports(kernel, "fork") == true && desk.fork {
            let whole = touchAction(title: "分叉会话", image: icon("arrow.triangle.branch")) { [weak self] _ in self?.fork() }
            if desk.can("turns"), desk.can("branch") {
                whole.title = "从最新处"
                items.append(UIMenu(title: "分叉会话", image: icon("arrow.triangle.branch"), children: [
                    whole, touchAction(title: "从某一轮…", image: icon("list.bullet")) { [weak self] _ in self?.desk.openTurns() }
                ]))
            } else { items.append(whole) }
        }
        if kernels?.supports(kernel, "quota") == true {
            items.append(touchAction(title: "账号额度", image: icon("chart.bar")) { [weak self] _ in
                guard let self else { return }
                push(QuotaPage(relay, scope, name: kernel.name))
            })
        }
        items += desk.menu(busy: busy)
        return items.isEmpty ? none : items
    }

    private func rename() {
        let alert = UIAlertController(title: "重命名", message: nil, preferredStyle: .alert)
        alert.addTextField { [weak self] field in
            field.text = self?.title
            field.clearButtonMode = .whileEditing
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "保存", style: .default) { [weak self, weak alert] _ in
            guard let self, let name = alert?.textFields?.first?.text?.trimmed, !name.isEmpty else { return }
            let value = String(name.prefix(80))
            performTask { [weak self] in
                guard let self else { return }
                _ = try await control.relay.call(control.scope, .rename, ["name": value])
                title = value
                refreshHeading()
            }
        })
        present(alert, animated: true)
    }

    /// 分叉出的新会话在同一工程、同一内核里打开。
    private func fork() {
        performTask { [weak self] in
            guard let self else { return }
            let made = try await control.relay.call(control.scope, .fork)
            guard let id = made.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
            openFork(id, made.text("title", "分叉会话"))
        }
    }

    private func openFork(_ id: String, _ title: String) {
        var scope = control.scope
        scope.sessionId = id
        push(CodingPage(control.relay, scope, title: title, kernel: kernel))
    }

    /// 内核操作在前，后面是内核通告的命令与技能（Codex 技能用 `$名称`，其余用 `/名称`）。
    private func commandList() -> [HarnessInput.Command] {
        let prefix = kernel == .codex ? "$" : "/"
        return desk.commands() + commands.map { item in
            let name = item.text("name").trimmingCharacters(in: CharacterSet(charactersIn: "/$"))
            return .init(insert: prefix + name + " ", title: prefix + name, detail: item.text("description", item.text("hint")))
        }
    }

    private func showDock() {
        var rows = desk.dock() + [HarnessInput.planRow(plan)].compactMap { $0 }
        if !queue.isEmpty {
            var items = queue.map { item -> UIMenuElement in
                let title = item.text.trimmed.nilIfEmpty ?? "\(item.files.count) 个附件"
                return UIMenu(title: title, children: [
                    touchAction(.stop, title: "移出排队", image: icon("trash"), attributes: .destructive) { [weak self] _ in
                        self?.queue.removeAll { $0.id == item.id }
                        self?.showDock()
                    }
                ])
            }
            if queuePaused {
                items.insert(touchAction(title: "继续发送", image: icon("play")) { [weak self] _ in
                    self?.queuePaused = false
                    self?.showDock()
                    self?.drain()
                }, at: 0)
            }
            rows.append(.init(symbol: queuePaused ? "pause.circle" : "clock",
                              title: "排队 \(queue.count) 条" + (queuePaused ? " · 已暂停" : " · 回合结束后发送"), menu: items))
        }
        if let origin {
            rows.insert(.init(symbol: "arrow.uturn.forward", title: "接续：\(origin.title)", menu: [
                touchAction(.stop, title: "不带上旧对话", image: icon("xmark")) { [weak self] _ in
                    self?.origin = nil
                    self?.showDock()
                }
            ]), at: 0)
        }
        input.showDock(rows)
    }

    private func drain() {
        guard !busy, !waiting, canWrite, !queuePaused, !queue.isEmpty else { return }
        deliver(queue.removeFirst())
    }

    override var conversationContext: String { "\(connection)" }

    private var permissionMode: AcpOption? { options.first(where: \.isMode) }
    private var modeNote: String? {
        guard kernel == .codex else { return nil }
        if goalActive { return "切换会暂停目标并停止当前任务" }
        guard busy || background else { return nil }
        return permissionMode?.current == AcpOption.fullAccess || permissionMode?.current == "native" ? "切换会停止当前任务" : "下轮生效，当前任务沿用原权限"
    }
    override var canOpenModelMenu: Bool { canWrite && !configuring && (!busy || permissionMode != nil) }

    override func updateActions() {
        super.updateActions()
        input?.setEnabled(canWrite && !waiting)
    }

    /// 模型按钮与标题菜单共用，改的是会话配置。
    override func modelActions() async throws -> [UIMenuElement] {
        if busy {
            guard let permissionMode else { return [] }
            let context = conversationContext
            return kernelSettingsMenu(kernel, options: [permissionMode], settings: [:], from: self, modeNote: modeNote) { [weak self] in
                guard let self, context == conversationContext else { return }
                configure($0)
            }
        }
        let choose: (String, String) -> Void = { [weak self] id, value in self?.configure(["configId": id, "value": value]) }
        var menu: [UIMenuElement] = []
        if let effort = options.first(where: \.isEffort) {
            menu.append(UIMenu(title: effort.name.nilIfEmpty ?? "思考强度", subtitle: effort.currentName.nilIfEmpty, image: icon("brain"),
                               options: .singleSelection, children: effort.menu(choose: choose)))
        }
        menu += kernelSettingsMenu(kernel, options: options, settings: settings, from: self, modeNote: modeNote) { [weak self] input in
            self?.configure(input)
        }
        var result: [UIMenuElement] = menu.isEmpty ? [] : [UIMenu(options: .displayInline, children: menu)]
        if let model = options.first(where: \.isModel) {
            result.append(UIMenu(options: .displayInline, children: model.menu(icons: true, choose: choose)))
        }
        return result
    }

    private func configure(_ input: Record) {
        let context = conversationContext
        let isMode = permissionMode?.id == input.text("configId")
        guard canOpenModelMenu, !busy || isMode else { return }
        configuring = true
        updateActions()
        performTask { [weak self] in
            guard let self else { return }
            defer { configuring = false; updateActions() }
            let view = try await control.send(.config, input)
            guard context == conversationContext, view.text("sessionId") == control.scope.sessionId else { return }
            if isMode {
                // 切换期间事件流可能已经更新了正文与回合状态。
                options = view.rows("configOptions").map(AcpOption.init)
            } else { apply(view) }
        }
    }

    override func submit() {
        guard canWrite, !waiting, hasInput, !input.importing else { return }
        TouchFeedback.play(.press)
        // 整条就是一个操作名时直接执行，不当成消息发给模型。
        let word = (field.text ?? "").trimmed
        if input.isEmpty, let run = desk.commands().first(where: { $0.title == word })?.run {
            field.text = ""
            textViewDidChange(field)
            run()
            return
        }
        let item = Queued(text: field.text ?? "", files: input.files)
        if (!desk.steering && busy) || !queue.isEmpty {
            queue.append(item)
            field.text = ""
            textViewDidChange(field)
            input.clear(item.files)
            showDock()
            drain()
            return
        }
        deliver(item, draft: true)
    }

    /// 发送一条消息：附件先写进工程，再交给内核。`draft` 表示来自输入框，成功后清空对应的草稿；
    /// 来自排队的发送失败时放回队首并暂停。
    private func deliver(_ item: Queued, draft: Bool = false) {
        waiting = true
        updateActions()
        showDock()
        performTask { [self] in
            defer { waiting = false; updateActions() }
            do {
                var body: Record = ["text": item.text]
                let attachments = try await input.upload(item.files)
                if !attachments.isEmpty { body["attachments"] = attachments }
                body["continueFrom"] = origin?.file
                try await control.send(.prompt, body)
                origin = nil
            } catch {
                if !draft {
                    queue.insert(item, at: 0)
                    queuePaused = true
                    showDock()
                }
                throw error
            }
            if draft {
                if field.text == item.text { field.text = ""; textViewDidChange(field) }
                input.clear(item.files)
            }
            apply(try await control.relay.call(control.scope, .snapshot))
        }
    }

    override func stopTurn() {
        if !queue.isEmpty {
            queuePaused = true
            showDock()
        }
        performTask { [control] in try await control.send(.cancel) }
    }

    /// 授权卡给出内核的全部选项（含始终允许），与电脑上一致（HD-D11）。
    override func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        if q.flag("permission") {
            let choices = q.rows("options").filter { !$0.text("optionId").isEmpty }
            let title = q.text("title", "需要授权"), text = q.text("question")
            let agent = q.text("agent").nilIfEmpty.map { "来自子代理「\($0)」" } ?? ""
            let alert = UIAlertController(title: title, message: [agent, text == title ? "" : text].filter { !$0.isEmpty }.joined(separator: "\n\n"),
                                          preferredStyle: .alert)
            if let diff = q.text("diff").nilIfEmpty {
                alert.addAction(dialogAction(title: "查看改动", style: .default) { [weak self] _ in
                    self?.sheet(TextPage("改动", text: diff, code: true, diff: true))
                })
            } else if let whole = q.text("whole").nilIfEmpty {
                alert.addAction(dialogAction(title: "查看全部参数", style: .default) { [weak self] _ in
                    self?.sheet(TextPage(title, text: whole, code: true))
                })
            }
            for choice in choices {
                let reject = choice.text("kind").hasPrefix("reject")
                let name = choice.text("name", reject ? "拒绝" : "允许")
                alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { _ in
                    reply(["optionId": choice.text("optionId")])
                })
            }
            if !choices.contains(where: { $0.text("kind").hasPrefix("reject") }) {
                alert.addAction(dialogAction(title: "拒绝请求", style: .destructive) { _ in reply(["cancelled": true]) })
            }
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        } else {
            let fields = ElicitField.parse(q.object("schema"))
            if !fields.isEmpty {
                let asker = q.text("agent").nilIfEmpty.map { "子代理「\($0)」" } ?? kernel.name
                sheet(ElicitPage("\(asker) 提问", message: q.text("message"), fields: fields, reply: reply), medium: true)
                return
            }
            let alert = UIAlertController(title: q.text("message", "\(kernel.name) 提问"), message: "请在电脑上回答，或跳过", preferredStyle: .alert)
            alert.addAction(dialogAction(title: "跳过", style: .destructive) { _ in reply(["action": "decline"]) })
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        }
    }

    override func toolDetail(_ id: String) async throws -> Record {
        try await control.relay.call(control.scope, .detail, ["id": id])
    }

    override func openFile(_ file: Record) { preview(file, control.relay, control.scope) }

    override func messageActions(for line: Line) -> [UIMenuElement] { desk.unsentActions(line) + desk.agentActions(line) }

    /// 「继续规划」先问一句想改什么，不填也可以。
    override func decidePlan(_ card: Record, approve: Bool) {
        guard presentedViewController == nil else { return }
        guard canWrite else { showError(ServiceError("请先接管当前会话")); return }
        TouchFeedback.play(.press)
        if approve { settlePlan(card, approve: true); return }
        let alert = UIAlertController(title: "继续规划", message: nil, preferredStyle: .alert)
        alert.addTextField { $0.placeholder = "想改什么（可不填）" }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "继续规划", style: .default) { [weak self, weak alert] _ in
            self?.settlePlan(card, approve: false, feedback: alert?.textFields?.first?.text?.trimmed ?? "")
        })
        present(alert, animated: true)
    }

    private func settlePlan(_ card: Record, approve: Bool, feedback: String = "") {
        let id = card.text("callId")
        performTask { [weak self] in
            // 电脑可能已经处理过，卡片不在了就不再作答。
            guard let self, !deciding, lines.contains(where: { $0.id == id && $0.question != nil }) else { return }
            deciding = true
            defer { deciding = false }
            try await desk.decide(card, approve: approve, feedback: feedback)
            lines.removeAll { $0.id == id && $0.question != nil }
            render(true)
        }
    }

    override func answer(_ q: Record, _ input: Record) async throws {
        var response = input
        response["requestId"] = q["requestId"]
        try await control.send(q.flag("permission") ? .answer : .elicit, response)
    }
}
