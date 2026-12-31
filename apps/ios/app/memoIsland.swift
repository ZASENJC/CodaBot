import AVFoundation
import PhotosUI
import UIKit

/// 从文字或图片里认出的提醒、账单等。勾选后随备忘一起保存。
private struct MemoHint {
    let items: [LifeEntry]
    let picture: UUID?
    var chosen: Bool
    var kind: String { items[0].kind }

    var title: String {
        let item = items[0], name = Life.label(kind)
        if Life.isBill(kind) {
            let cents = items.compactMap(\.cents).reduce(0, +)
            let count = items.count > 1 ? " \(items.count) 笔" : ""
            return ([name + count, cents > 0 ? Life.money(cents) : nil] + [item.pending == true ? "待确认" : nil])
                .compactMap { $0 }.joined(separator: " · ")
        }
        if items.count > 1 { return "\(name) · \(items.count) 项" }
        switch kind {
        case "reminder", "event", "deadline": return name + " · " + Life.moment(item.at)
        case "parcel": return "取件码 " + (item.code ?? item.title)
        default: return name + " · " + String((item.address ?? item.title).prefix(12))
        }
    }
}

private struct MemoPicture {
    let id = UUID()
    let data: Data
    let thumb: UIImage
    var text: String?
}

/// 备忘录输入。从灵动岛里漫开成小面板，默认边听边转文字；展开后可打字、加图，或改存原声。
final class MemoIsland: UIViewController {
    private enum Phase { case opening, idle, starting, listening, finishing, saving, closing }
    private enum Shape { case island, compact, full, done }
    static let pictureLimit = 9

    private let typing: Bool
    private let commit: (LifeCommand) async throws -> Void
    private var phase = Phase.opening
    private var shape = Shape.island
    private var keyboard: CGFloat = 0
    private var opened = false

    private let speech = SpeechInput()
    /// 开始收音前已有的文字，识别结果接在后面。
    private var base = ""
    private var spoken = false
    private var recording: URL?
    private var clips: [URL] = []
    private var merged: URL?
    private var started = Date()
    private var recorded: TimeInterval = 0
    private var clock: Task<Void, Never>?
    private var deadline: Task<Void, Never>?
    private var saveWhenReady = false
    /// 本面板的临时录音各放一个目录，同时打开的另一个面板互不影响。
    private let drafts = MemoIsland.root.appendingPathComponent(UUID().uuidString, isDirectory: true)

    private var pictures: [MemoPicture] = []
    /// 还没载完的图片和还没认完的文字。保存要等它们收齐。
    private var importing = 0
    private var reading = 0
    private var reader: Task<Void, Never>?
    private var textHints: [MemoHint] = []
    private var pictureHints: [MemoHint] = []
    private var declined = Set<String>()
    /// 文字的每一段都已拆成具体记录，全部勾选时不再另存备忘。
    private var covered = false
    private var detecting: Task<Void, Never>?
    /// 当前标签对应的文字。与正文不一致时，保存前重新解析。
    private var analyzed: String?

    private let dim = UIView()
    private let aura = MemoAura()
    /// 与灵动岛同样的纯黑，只露出 body 的轮廓以内。
    private let stage = UIView()
    private let body = IslandBody()
    private var area = CGRect.zero
    private let content = UIView()
    private let light = ComposerLight()
    private let mode = UISegmentedControl(items: ["转文字", "原声"])
    private let notice = UILabel()
    private let grow = UIButton(configuration: .plain())
    private let field = UITextView()
    private let placeholder = UILabel()
    private let strip = UIScrollView()
    private let stripRow = UIStackView()
    private let clip = ClipPlayer()
    private let hintBar = UIScrollView()
    private let hintRow = UIStackView()
    private let cancel = MemoIsland.round("xmark", "关闭")
    private let photo = MemoIsland.round("photo", "添加图片")
    private let talk = UIButton(configuration: .plain())
    private let wave = MemoWave()
    private let done = MemoIsland.round("checkmark", "保存", filled: true)
    /// 收音的时长，在文字那一行的右侧。
    private let timer = UILabel()
    private lazy var timerHeight = timer.heightAnchor.constraint(equalToConstant: 32)
    /// 存好后岛的两侧是结果。
    private let sealMark = UIImageView(image: icon("checkmark.circle.fill"))
    private let sealText = UILabel()
    private let column = UIStackView()
    private lazy var lead = column.topAnchor.constraint(equalTo: content.topAnchor, constant: 12)
    private var verdict = ""
    private var covering = false

    private var keepsVoice: Bool { mode.selectedSegmentIndex == 1 }
    private var hearing: Bool { [.starting, .listening, .finishing].contains(phase) }
    private var text: String { field.text.trimmed }
    private var hasVoice: Bool { keepsVoice && (!clips.isEmpty || recording != nil) }
    private var isEmpty: Bool { text.isEmpty && pictures.isEmpty && !hasVoice }

    init(typing: Bool = false, commit: @escaping (LifeCommand) async throws -> Void) {
        self.typing = typing
        self.commit = commit
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .overFullScreen
        modalPresentationCapturesStatusBarAppearance = true
    }
    required init?(coder: NSCoder) { nil }

    private static func round(_ symbol: String, _ label: String, filled: Bool = false) -> UIButton {
        let button = UIButton(configuration: .filled())
        button.configuration?.image = icon(symbol)
        button.configuration?.cornerStyle = .capsule
        button.configuration?.baseBackgroundColor = filled ? .white : UIColor.white.withAlphaComponent(0.15)
        button.configuration?.baseForegroundColor = filled ? .black : .white
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 17, weight: .semibold)
        button.accessibilityLabel = label
        button.widthAnchor.constraint(equalToConstant: 46).isActive = true
        button.heightAnchor.constraint(equalToConstant: 46).isActive = true
        return button
    }

    // MARK: 界面

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.accessibilityViewIsModal = true
        dim.backgroundColor = UIColor.black.withAlphaComponent(0.34)
        for part in [dim, aura, stage] { view.addSubview(part) }
        dim.alpha = 0
        aura.alpha = 0
        stage.backgroundColor = .black
        stage.layer.mask = body.mask
        for part in [content, sealMark, sealText] { stage.addSubview(part) }
        sealMark.contentMode = .center
        sealMark.tintColor = .white
        sealMark.preferredSymbolConfiguration = .init(pointSize: 16, weight: .semibold)
        sealText.textColor = .white
        sealText.font = .monospacedDigitSystemFont(ofSize: 15, weight: .semibold)
        sealText.adjustsFontSizeToFitWidth = true
        sealText.minimumScaleFactor = 0.7
        for part in [sealMark, sealText] { part.alpha = 0; part.isAccessibilityElement = false }
        build()
        attach()
        let outside = UITapGestureRecognizer(target: self, action: #selector(tapped))
        view.addGestureRecognizer(outside)
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged))
        drag.delegate = self
        stage.addGestureRecognizer(drag)
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(keyboardMoved), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        center.addObserver(self, selector: #selector(interrupted), name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(interrupted), name: AVAudioSession.interruptionNotification, object: nil)
        center.addObserver(self, selector: #selector(interrupted), name: .AVAudioEngineConfigurationChange, object: nil)
        refresh()
    }

    private func build() {
        mode.selectedSegmentIndex = 0
        mode.accessibilityLabel = "保存方式"
        mode.setContentCompressionResistancePriority(.required, for: .horizontal)
        mode.addAction(UIAction { [weak self] _ in self?.modeChanged() }, for: .valueChanged)
        notice.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedDigitSystemFont(ofSize: 13, weight: .medium), maximumPointSize: 19)
        notice.adjustsFontForContentSizeCategory = true
        notice.textColor = UIColor.white.withAlphaComponent(0.66)
        notice.textAlignment = .right
        notice.lineBreakMode = .byTruncatingTail
        grow.configuration?.contentInsets = .zero
        grow.configuration?.baseForegroundColor = .white
        grow.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 15, weight: .semibold)
        grow.addAction(touchAction { [weak self] _ in self?.toggleSize() }, for: .touchUpInside)
        let header = UIStackView(arrangedSubviews: [mode, notice, grow])
        header.alignment = .center
        header.spacing = 10

        field.delegate = self
        field.backgroundColor = .clear
        field.textColor = .white
        field.tintColor = .white
        field.font = UIFontMetrics(forTextStyle: .title3).scaledFont(for: .systemFont(ofSize: 20, weight: .medium))
        field.adjustsFontForContentSizeCategory = true
        field.textContainerInset = UIEdgeInsets(top: 4, left: 0, bottom: 4, right: 0)
        field.textContainer.lineFragmentPadding = 0
        field.keyboardDismissMode = .interactive
        field.showsVerticalScrollIndicator = false
        // 随面板缩放时系统会误给上下边缘加渐隐，字会发糊。
        field.topEdgeEffect.isHidden = true
        field.bottomEdgeEffect.isHidden = true
        field.accessibilityLabel = "备忘内容"
        placeholder.font = field.font
        placeholder.adjustsFontForContentSizeCategory = true
        placeholder.textColor = UIColor.white.withAlphaComponent(0.42)
        placeholder.numberOfLines = 2
        placeholder.translatesAutoresizingMaskIntoConstraints = false
        field.addSubview(placeholder)

        for (bar, row) in [(strip, stripRow), (hintBar, hintRow)] {
            bar.showsHorizontalScrollIndicator = false
            bar.clipsToBounds = false
            bar.isHidden = true
            row.spacing = 8
            row.alignment = .center
            row.translatesAutoresizingMaskIntoConstraints = false
            bar.addSubview(row)
            NSLayoutConstraint.activate([
                row.leadingAnchor.constraint(equalTo: bar.contentLayoutGuide.leadingAnchor),
                row.trailingAnchor.constraint(equalTo: bar.contentLayoutGuide.trailingAnchor),
                row.topAnchor.constraint(equalTo: bar.contentLayoutGuide.topAnchor),
                row.bottomAnchor.constraint(equalTo: bar.contentLayoutGuide.bottomAnchor),
                row.heightAnchor.constraint(equalTo: bar.frameLayoutGuide.heightAnchor)
            ])
        }
        clip.isHidden = true

        cancel.addAction(touchAction { [weak self] _ in self?.leave() }, for: .touchUpInside)
        photo.menu = pictureMenu()
        photo.enableTouchMenu()
        talk.configuration?.baseForegroundColor = .white
        talk.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 21, weight: .semibold)
        talk.addAction(UIAction { [weak self] _ in self?.toggleTalk() }, for: .touchUpInside)
        done.addAction(touchAction { [weak self] _ in self?.save() }, for: .touchUpInside)
        let center = UIView()
        for part in [wave, talk] {
            part.translatesAutoresizingMaskIntoConstraints = false
            center.addSubview(part)
            NSLayoutConstraint.activate([
                part.leadingAnchor.constraint(equalTo: center.leadingAnchor), part.trailingAnchor.constraint(equalTo: center.trailingAnchor),
                part.topAnchor.constraint(equalTo: center.topAnchor), part.bottomAnchor.constraint(equalTo: center.bottomAnchor)
            ])
        }
        let footer = UIStackView(arrangedSubviews: [cancel, photo, center, done])
        footer.alignment = .center
        footer.spacing = 10
        center.heightAnchor.constraint(equalToConstant: 46).isActive = true

        column.axis = .vertical
        column.spacing = 8
        timer.font = .monospacedDigitSystemFont(ofSize: 15, weight: .medium)
        timer.textColor = UIColor.white.withAlphaComponent(0.5)
        timer.isHidden = true
        timer.isAccessibilityElement = false
        timer.setContentHuggingPriority(.required, for: .horizontal)
        timer.setContentCompressionResistancePriority(.required, for: .horizontal)
        let line = UIStackView(arrangedSubviews: [field, timer])
        line.alignment = .top
        line.spacing = 10
        for part in [header, line, strip, clip, hintBar, footer] { column.addArrangedSubview(part) }
        for part in [light, column] {
            part.translatesAutoresizingMaskIntoConstraints = false
            content.addSubview(part)
        }
        let bottom = column.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -14)
        bottom.priority = .defaultHigh
        NSLayoutConstraint.activate([
            light.leadingAnchor.constraint(equalTo: content.leadingAnchor), light.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            light.bottomAnchor.constraint(equalTo: content.bottomAnchor), light.heightAnchor.constraint(equalToConstant: 118),
            column.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 14),
            column.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -14),
            lead, bottom,
            // 其余各行高度固定，面板变高时多出来的都给文字。
            header.heightAnchor.constraint(equalToConstant: 36), footer.heightAnchor.constraint(equalToConstant: 46),
            grow.widthAnchor.constraint(equalToConstant: 36), grow.heightAnchor.constraint(equalToConstant: 36),
            field.heightAnchor.constraint(equalTo: line.heightAnchor), timerHeight,
            strip.heightAnchor.constraint(equalToConstant: 64), hintBar.heightAnchor.constraint(equalToConstant: 34),
            placeholder.topAnchor.constraint(equalTo: field.contentLayoutGuide.topAnchor, constant: 4),
            placeholder.leadingAnchor.constraint(equalTo: field.frameLayoutGuide.leadingAnchor),
            placeholder.trailingAnchor.constraint(equalTo: field.frameLayoutGuide.trailingAnchor)
        ])
    }

    // MARK: 形状

    /// 内容、底光、环境光和背景都跟着轮廓走，不各做各的动画。
    private func attach() {
        func ramp(_ value: CGFloat, _ from: CGFloat, _ to: CGFloat) -> CGFloat {
            let ratio = max(0, min(1, (value - from) / (to - from)))
            return ratio * ratio * (3 - 2 * ratio)
        }
        // 面板之间切换时内容另行排版，只有进出岛时才随轮廓缩放和移动。
        func resting(_ pose: IslandBody.Pose) -> Bool { abs(pose.content - 1) < 0.002 }
        // 内容从岛的高度长到面板的高度，上沿贴着轮廓的上沿。收回时下沿会收窄，跟着缩小，两侧的按钮不会被切掉。
        func scale(_ pose: IslandBody.Pose) -> CGFloat {
            guard !resting(pose) else { return 1 }
            let least = min(1, origin.frame.height / max(1, area.height)), waist = pose.frame.width * (1 - pose.taper) / max(1, area.width)
            return max(0.1, min(least + (1 - least) * pose.content, phase == .closing ? waist : 2))
        }
        body.lead(content) { [unowned self] pose in
            let scale = scale(pose)
            let away = resting(pose) ? .zero : CGPoint(x: pose.frame.midX - area.midX, y: pose.frame.minY - area.minY)
            return (CGAffineTransform(translationX: away.x, y: away.y - (1 - scale) * area.height / 2).scaledBy(x: scale, y: scale), ramp(pose.content, 0.15, 0.75))
        }
        // 底光贴着轮廓的下沿，坠下去时也铺到最低处。
        body.lead(light) { [unowned self] pose in
            let scale = scale(pose), rest = resting(pose) ? 0 : max(0, pose.frame.height - area.height * scale)
            return (CGAffineTransform(translationX: 0, y: (rest + pose.sag) / scale), 1)
        }
        body.lead(aura) { [unowned self] pose in (aura.reach(pose.frame), ramp(pose.glow, 0, 0.9)) }
        body.lead(dim) { pose in (.identity, ramp(pose.glow, 0, 1)) }
    }

    /// 灵动岛的位置。iOS 27.1 起由系统给出，更早的版本按安全区推算。没有灵动岛时为空。
    private var island: CGRect? {
        #if compiler(>=6.4.2)
        if #available(iOS 27.1, *),
           let region = view.reservedRegions(kind: .occlusion).first(where: { $0.frame.minY <= 0 && $0.frame.width < view.bounds.width * 0.6 }) {
            let frame = region.frame.inset(by: region.margins)
            return frame.minY > 0 ? frame : nil
        }
        #endif
        let top = view.safeAreaInsets.top
        guard traitCollection.userInterfaceIdiom == .phone, top >= 59 else { return nil }
        return CGRect(x: view.bounds.midX - 62, y: top - 48, width: 124, height: 36)
    }

    /// 起点和终点。没有灵动岛时从屏幕上沿外落下。
    private var origin: IslandForm {
        let frame = island ?? CGRect(x: view.bounds.midX - 60, y: -46, width: 120, height: 36)
        return IslandForm(frame: frame, radius: frame.height / 2, content: 0, glow: 0)
    }

    /// 内容让开岛所在的一条。
    private var inset: CGFloat { island.map { $0.height + 6 } ?? 12 }

    private func form(_ shape: Shape) -> IslandForm {
        guard shape != .island else { return origin }
        let bounds = view.bounds, safe = view.safeAreaInsets, island = island, edge = max(8, min(14, island?.minY ?? 8))
        // 面板上沿就是岛的上沿，岛始终包在面板里，看上去是岛自己长大了。
        let top = island?.minY ?? max(safe.top, 12) + 6
        let limit = min(bounds.height - safe.bottom, bounds.height - keyboard) - top - 10
        func centered(_ width: CGFloat, _ height: CGFloat) -> CGRect {
            CGRect(x: (bounds.midX - width / 2).rounded(), y: top, width: width, height: height)
        }
        switch shape {
        case .done:
            let text = ceil((verdict as NSString).size(withAttributes: [.font: sealText.font as Any]).width)
            guard let island else { return IslandForm(frame: centered(min(text + 74, bounds.width - 32), 46), radius: 23, content: 0) }
            let side = min(max(text + 26, 58), (bounds.width - island.width) / 2 - edge)
            // 比岛略高一线，岛的边缘不会从中间露出来。
            let frame = island.insetBy(dx: -side, dy: -0.7)
            return IslandForm(frame: frame, radius: frame.height / 2, content: 0)
        case .full:
            let width = min(bounds.width - edge * 2, 560)
            return IslandForm(frame: centered(width, min(limit, max(440, compactHeight(width)))), radius: 46)
        default:
            let width = min(bounds.width - 56, 384)
            return IslandForm(frame: centered(width, min(limit, compactHeight(width))), radius: 42)
        }
    }

    private func compactHeight(_ width: CGFloat) -> CGFloat {
        let line = field.font?.lineHeight ?? 24, aside = timer.isHidden ? 0 : timer.intrinsicContentSize.width + 10
        let wanted = field.sizeThatFits(CGSize(width: width - 28 - aside, height: .greatestFiniteMagnitude)).height
        var height = inset + 36 + 8 + min(max(wanted, line + 8), line * 4 + 8) + 8 + 46 + 14
        if !hintBar.isHidden { height += 42 }
        if !strip.isHidden { height += 72 }
        if !clip.isHidden { height += 52 }
        return ceil(height)
    }

    /// 内容按目标尺寸排好，轮廓另由 body 变过去。
    private func arrange(_ next: Shape) {
        shape = next
        lead.constant = inset
        // 与第一行文字对齐。
        timerHeight.constant = (field.font?.lineHeight ?? 24) + 8
        // 展开后才有的按钮随形状一起出现。
        refresh()
        area = form(next).frame
        content.frame = area
        content.layoutIfNeeded()
        followText()
        aura.fit(area)
    }

    /// 结果分在岛的两侧，没有岛时并排居中。
    private func placeSeal() {
        let frame = form(.done).frame
        guard let island else {
            let text = min(ceil(sealText.intrinsicContentSize.width), frame.width - 74)
            sealMark.frame = CGRect(x: frame.midX - (text + 30) / 2, y: frame.midY - 12, width: 22, height: 24)
            sealText.frame = CGRect(x: sealMark.frame.maxX + 8, y: frame.midY - 12, width: text, height: 24)
            return
        }
        sealMark.frame = CGRect(x: frame.minX + 12, y: island.midY - 12, width: 24, height: 24)
        sealText.textAlignment = .right
        sealText.frame = CGRect(x: island.maxX + 8, y: island.midY - 12, width: frame.maxX - 12 - island.maxX - 8, height: 24)
    }

    private func move(to next: Shape, _ motion: IslandBody.Motion = .settle) {
        guard !UIAccessibility.isReduceMotionEnabled else {
            arrange(next)
            body.set(form(next))
            return
        }
        // 与轮廓用同一条弹簧、同样的初速，按钮始终贴着底边。
        let gap = form(next).frame.height - content.bounds.height, push = abs(gap) > 1 ? motion.kick.height / gap : 0
        UIView.animate(springDuration: motion.height.response, bounce: 1 - motion.height.damping, initialSpringVelocity: push,
                       options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.arrange(next)
        }
        body.move(to: form(next), motion)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        dim.frame = view.bounds
        stage.frame = view.bounds
    }

    /// 面板盖住岛两侧的状态栏时，时间和电量先让开。
    override var prefersStatusBarHidden: Bool { covering }
    override var preferredStatusBarUpdateAnimation: UIStatusBarAnimation { .fade }
    override var preferredStatusBarStyle: UIStatusBarStyle { view.window?.traitCollection.userInterfaceStyle == .dark ? .lightContent : .darkContent }

    private func cover(_ covers: Bool) {
        guard covering != covers else { return }
        covering = covers
        UIView.animate(withDuration: 0.22) { self.setNeedsStatusBarAppearanceUpdate() }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !opened else { return }
        opened = true
        prepareDrafts()
        phase = .idle
        TouchFeedback.play(.press, from: self)
        cover(island != nil)
        // 先排成收音时的样子再整块放出来。麦克风等动画交给系统之后才真正打开。
        if !typing { UIView.performWithoutAnimation { listen() } }
        emerge(typing ? .full : .compact)
        UIAccessibility.post(notification: .screenChanged, argument: typing ? field : talk)
    }

    /// 从岛里漫开。
    private func emerge(_ next: Shape) {
        arrange(next)
        guard !UIAccessibility.isReduceMotionEnabled else {
            body.set(form(next))
            for part in [stage, aura, dim] { part.alpha = 0 }
            UIView.animate(withDuration: 0.2) { for part in [self.stage, self.aura, self.dim] { part.alpha = 1 } }
            if typing { field.becomeFirstResponder() }
            return
        }
        body.set(origin)
        body.move(to: form(next), .bloom)
        if typing {
            // 键盘在面板铺开的途中升起，两段动作连成一气。
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { [weak self] in
                guard let self, phase == .idle else { return }
                field.becomeFirstResponder()
            }
        }
    }

    override func viewWillTransition(to size: CGSize, with coordinator: UIViewControllerTransitionCoordinator) {
        super.viewWillTransition(to: size, with: coordinator)
        coordinator.animate { [self] _ in
            guard phase != .closing, shape != .island else { return }
            cover(island != nil)
            arrange(shape)
            body.move(to: form(shape), .settle)
        }
    }

    private func resize() {
        guard phase != .closing, shape == .compact || shape == .full else { return }
        if form(shape).frame == area { followText() } else { move(to: shape) }
    }

    /// 收音时始终看到最新一句。
    private func followText() {
        guard hearing || shape == .compact else { return }
        let overflow = field.contentSize.height - field.bounds.height
        field.setContentOffset(CGPoint(x: 0, y: max(0, overflow)), animated: false)
    }

    private func toggleSize() {
        if shape == .full {
            field.resignFirstResponder()
            move(to: .compact)
        } else { expand() }
    }

    /// 还没说话时展开就是想打字，直接给键盘；说到一半展开则继续收音。
    private func expand(_ motion: IslandBody.Motion = .settle) {
        guard shape == .compact else { return }
        move(to: .full, motion)
        if text.isEmpty { field.becomeFirstResponder() }
    }

    @objc private func tapped(_ gesture: UITapGestureRecognizer) {
        if area.contains(gesture.location(in: view)) {
            if shape == .compact { TouchFeedback.play(.tap); expand() }
        } else { leave() }
    }

    @objc private func dragged(_ gesture: UIPanGestureRecognizer) {
        guard shape == .compact || shape == .full, phase != .saving, phase != .closing else { return }
        let offset = gesture.translation(in: view).y, speed = gesture.velocity(in: view).y
        let give: CGFloat = offset < 0 ? 0.3 : shape == .compact ? 0.5 : 0.1
        switch gesture.state {
        case .changed:
            var next = form(shape)
            next.frame.size.height = max(inset + 60, next.frame.height + offset * give)
            content.frame = next.frame
            // 往下拉时中间先坠下来，松手后弹回。
            body.set(next, pull: max(0, min(24, offset * 0.12)))
        case .ended, .cancelled:
            let reach = offset + speed * 0.12
            var motion = IslandBody.Motion.settle
            motion.kick.height = max(-900, min(900, speed * give))
            if gesture.state == .ended, shape == .compact, reach > 70 { TouchFeedback.play(.selection); expand(motion) }
            else if gesture.state == .ended, reach < -90 {
                if shape == .full { toggleSize() } else { move(to: shape); leave() }
            } else { move(to: shape, motion) }
        default: break
        }
    }

    @objc private func keyboardMoved(_ note: Notification) {
        guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, let window = view.window else { return }
        let rect = view.convert(end, from: window.screen.coordinateSpace)
        keyboard = max(0, view.bounds.maxY - rect.minY)
        resize()
    }

    // MARK: 收音

    private static let root = URL.temporaryDirectory.appendingPathComponent("memo", isDirectory: true)
    private static var inUse = Set<String>()

    /// 打开面板时清掉上次应用被系统结束留下的录音，正在使用的目录除外。
    private func prepareDrafts() {
        let files = FileManager.default
        for old in (try? files.contentsOfDirectory(atPath: Self.root.path)) ?? [] where !Self.inUse.contains(old) {
            try? files.removeItem(at: Self.root.appendingPathComponent(old))
        }
        Self.inUse.insert(drafts.lastPathComponent)
        try? files.createDirectory(at: drafts, withIntermediateDirectories: true)
    }
    private func draft() -> URL { drafts.appendingPathComponent(UUID().uuidString + ".m4a") }

    private func say(_ message: String?) {
        notice.text = message
    }

    private func toggleTalk() {
        if phase == .idle { TouchFeedback.play(.press, from: self); listen() }
        else if phase == .starting || phase == .listening { TouchFeedback.play(.stop, from: self); pause() }
    }

    private func listen() {
        guard phase == .idle else { return }
        field.resignFirstResponder()
        clip.stop()
        phase = .starting
        base = text
        say(nil)
        let url = draft()
        recording = url
        refresh()
        Task { [weak self, speech] in
            do {
                try await speech.begin(saving: url, level: { [weak self] value in self?.hear(value) }) { [weak self] text, final, error in
                    self?.receive(text, final, error)
                }
                // 等待期间可能已停下并重新开始，只处理自己这一轮。
                guard let self, phase == .starting, recording == url else { return }
                phase = .listening
                started = Date()
                refresh()
                tick()
            } catch {
                guard let self, phase == .starting, recording == url else { return }
                dropRecording()
                phase = .idle
                if !(error is CancellationError) {
                    // 没有麦克风权限时改为打字，不挡住记录。
                    say(error.localizedDescription)
                    expand()
                }
                refresh()
                resumeSave()
            }
        }
    }

    private func hear(_ level: CGFloat) {
        guard hearing else { return }
        wave.push(level)
        light.adjustLevel(level)
        aura.adjustLevel(level)
    }

    private func tick() {
        clock?.cancel()
        clock = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, phase == .listening else { return }
                let seconds = Int(recorded - started.timeIntervalSinceNow)
                timer.text = String(format: "%d:%02d", seconds / 60, seconds % 60)
                // 原声按附件上限折算，留出余量。
                if seconds >= 1800 { pause(); say("已到 30 分钟"); return }
                try? await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    private func receive(_ text: String?, _ final: Bool, _ error: Error?) {
        guard hearing else { return }
        if let text {
            spoken = true
            field.text = SpeechText.join(base, text)
            textChanged()
        }
        if error != nil, !final, !keepsVoice {
            // 已经加了图片时不能改存原声，停下来由本人决定打字还是换成原声。
            if pictures.isEmpty && importing == 0 {
                mode.selectedSegmentIndex = 1
                say("暂时不能转文字，已改存原声")
                refresh()
            } else {
                pause()
                say("暂时不能转文字，请打字")
            }
        }
        if final { settle() }
    }

    private func pause() {
        guard phase == .starting || phase == .listening else { return }
        guard speech.recording else {
            speech.cancel()
            dropRecording()
            phase = .idle
            refresh()
            resumeSave()
            return
        }
        phase = .finishing
        refresh()
        speech.finish()
        // 识别收尾偶尔没有回应，已经显示的文字照常可用。一个字都还没出来时，可能在首次装载模型，多等一会儿。
        let wait = text == base ? 6.0 : 2.5
        deadline = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard !Task.isCancelled, let self, phase == .finishing else { return }
            speech.cancel()
            settle()
        }
    }

    /// 收音结束：留下这段原声，回到可编辑状态。
    private func settle() {
        guard hearing else { return }
        deadline?.cancel()
        clock?.cancel()
        if let url = recording, speech.clipIntact, let audio = try? AVAudioFile(forReading: url), audio.length > 0 {
            clips.append(url)
            recorded += Double(audio.length) / audio.processingFormat.sampleRate
            merged = nil
        } else {
            dropRecording()
            if keepsVoice { say("原声没有存下来，请重录") }
        }
        recording = nil
        phase = .idle
        refresh()
        showClip()
        resumeSave()
    }

    private func dropRecording() {
        if let recording { try? FileManager.default.removeItem(at: recording) }
        recording = nil
    }

    @objc private func interrupted(_ note: Notification) {
        Task { @MainActor [weak self] in
            guard let self, note.name == UIApplication.didEnterBackgroundNotification || speech.stalled else { return }
            clip.stop()
            pause()
        }
    }

    private func modeChanged() {
        TouchFeedback.play(.selection)
        say(nil)
        guard keepsVoice, !pictures.isEmpty else { refresh(); showClip(); return }
        mode.selectedSegmentIndex = 0
        confirm("改存原声？", "一条备忘只能放图片或原声，已加的图片会移除。", button: "改存原声") { [weak self] in
            guard let self else { return }
            mode.selectedSegmentIndex = 1
            pictures = []
            pictureHints = []
            showPictures()
            showHints()
            refresh()
            showClip()
        }
    }

    private func showClip() {
        let visible = keepsVoice && !hearing && !clips.isEmpty
        if clip.isHidden == visible {
            clip.isHidden = !visible
            resize()
        }
        guard visible else { clip.stop(); return }
        Task { [weak self] in
            guard let self, let url = try? await voice(), keepsVoice, !hearing else { return }
            try? clip.load(url)
        }
    }

    /// 分几次说的原声接成一段。
    private func voice() async throws -> URL {
        if let merged { return merged }
        let parts = clips
        guard clips.count > 1 else {
            guard let url = clips.first else { throw ServiceError("还没有录到原声") }
            return url
        }
        let mix = AVMutableComposition()
        guard let track = mix.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else {
            throw ServiceError("原声合并失败")
        }
        for url in parts {
            let asset = AVURLAsset(url: url)
            guard let source = try await asset.loadTracks(withMediaType: .audio).first else { continue }
            let length = try await asset.load(.duration)
            try track.insertTimeRange(CMTimeRange(start: .zero, duration: length), of: source, at: mix.duration)
        }
        let url = draft()
        guard let export = AVAssetExportSession(asset: mix, presetName: AVAssetExportPresetAppleM4A) else { throw ServiceError("原声合并失败") }
        try await export.export(to: url, as: .m4a)
        // 导出期间又录了一段时，这份已不完整，重新合并。
        guard parts == clips else { return try await voice() }
        merged = url
        return url
    }

    // MARK: 内容

    private func refresh() {
        let listening = hearing, full = shape == .full
        placeholder.isHidden = !field.text.isEmpty
        placeholder.text = phase == .starting ? "正在打开麦克风" : listening ? "说吧，我在听" : "写点什么"
        field.isUserInteractionEnabled = full && phase != .saving
        photo.isHidden = !full || keepsVoice
        photo.isEnabled = phase != .saving && !saveWhenReady
        grow.configuration?.image = icon(full ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
        grow.accessibilityLabel = full ? "收起" : "展开，打字或加图"
        talk.configuration?.image = listening || phase == .saving || phase == .closing ? nil : icon("mic.fill")
        talk.accessibilityLabel = listening ? "停止收音" : text.isEmpty ? "开始说" : "继续说"
        talk.isEnabled = phase != .saving && phase != .finishing
        wave.active = phase == .listening || phase == .starting
        if wave.alpha != (listening ? 1 : 0) { UIView.animate(withDuration: 0.24) { self.wave.alpha = listening ? 1 : 0 } }
        light.set(active: listening, listening: listening)
        if timer.isHidden == listening {
            timer.text = "0:00"
            timer.isHidden = !listening
            resize()
        }
        // 图片还在载入时不能切换，否则后到的图片会落在原声里。
        mode.isEnabled = phase != .saving && importing == 0
        cancel.isEnabled = phase != .saving
        done.configuration?.showsActivityIndicator = phase == .saving || saveWhenReady
        done.isEnabled = !isEmpty && phase != .saving && !saveWhenReady
        done.configuration?.baseBackgroundColor = isEmpty ? UIColor.white.withAlphaComponent(0.15) : .white
        done.configuration?.baseForegroundColor = isEmpty ? UIColor.white.withAlphaComponent(0.4) : .black
    }

    private func textChanged() {
        refresh()
        detect()
        resize()
    }

    /// 停顿片刻后在本机解析一次，只提示能确定的提醒、账单等，不打断输入。
    private func detect() {
        detecting?.cancel()
        let text = text
        detecting = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(text.isEmpty ? 0 : 420))
            guard !Task.isCancelled else { return }
            await self?.analyze(text)
        }
    }

    private func analyze(_ text: String) async {
        var items: [LifeEntry] = []
        if !text.isEmpty, text.count <= 1000 {
            // 解析不了的文字按普通备忘处理。中途取消的不算解析过，保存前会重新来。
            do { items = try await Life.run(LifeCommand(action: "preview", text: text)).items } catch is CancellationError { return } catch {}
        }
        guard !Task.isCancelled, text == self.text else { return }
        let whole = !items.isEmpty && items.allSatisfy { $0.kind != "note" }
        covered = whole
        analyzed = text
        var kinds: [String] = []
        for item in items where item.kind != "note" && !kinds.contains(item.kind) { kinds.append(item.kind) }
        textHints = kinds.map { kind in
            // 长文字里顺带提到的金额、物品默认不记，明确要求的提醒和日程才跟着保存。
            let certain = whole || ["reminder", "event"].contains(kind)
            return MemoHint(items: items.filter { $0.kind == kind }, picture: nil, chosen: certain && !self.declined.contains(kind))
        }
        showHints()
    }

    private func showHints() {
        hintRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, hint) in (textHints + pictureHints).enumerated() {
            var style = UIButton.Configuration.filled()
            style.cornerStyle = .capsule
            style.image = icon(hint.chosen ? "checkmark.circle.fill" : "circle")
            style.imagePadding = 5
            style.contentInsets = .init(top: 6, leading: 9, bottom: 6, trailing: 12)
            style.baseBackgroundColor = UIColor.white.withAlphaComponent(hint.chosen ? 0.22 : 0.08)
            style.baseForegroundColor = UIColor.white.withAlphaComponent(hint.chosen ? 1 : 0.55)
            style.preferredSymbolConfigurationForImage = .init(pointSize: 13, weight: .semibold)
            style.attributedTitle = AttributedString(hint.title, attributes: .init([.font: UIFont.systemFont(ofSize: 13, weight: .medium)]))
            let chip = UIButton(configuration: style, primaryAction: touchAction(.selection) { [weak self] _ in self?.toggleHint(index) })
            chip.accessibilityLabel = hint.title
            chip.accessibilityValue = hint.chosen ? "一起保存" : "不保存"
            hintRow.addArrangedSubview(chip)
        }
        let hidden = hintRow.arrangedSubviews.isEmpty
        if hintBar.isHidden != hidden { hintBar.isHidden = hidden; resize() }
        refresh()
    }

    private func toggleHint(_ index: Int) {
        if index < textHints.count {
            textHints[index].chosen.toggle()
            if textHints[index].chosen { declined.remove(textHints[index].kind) } else { declined.insert(textHints[index].kind) }
        } else { pictureHints[index - textHints.count].chosen.toggle() }
        showHints()
    }

    // MARK: 图片

    private func pictureMenu() -> UIMenu {
        var actions = [touchAction(title: "照片", image: icon("photo.on.rectangle")) { [weak self] _ in
            guard let self, pictures.count + importing < Self.pictureLimit else { self?.say("最多 \(Self.pictureLimit) 张"); return }
            pause()
            var options = PHPickerConfiguration()
            options.filter = .images
            options.selection = .ordered
            options.selectionLimit = Self.pictureLimit - pictures.count - importing
            options.preferredAssetRepresentationMode = .current
            let picker = PHPickerViewController(configuration: options)
            picker.delegate = self
            present(picker, animated: true)
        }]
        if UIImagePickerController.isSourceTypeAvailable(.camera) {
            actions.append(touchAction(title: "拍照", image: icon("camera")) { [weak self] _ in
                guard let self, pictures.count + importing < Self.pictureLimit else { return }
                pause()
                let camera = UIImagePickerController()
                camera.sourceType = .camera
                camera.delegate = self
                present(camera, animated: true)
            })
        }
        return UIMenu(children: actions)
    }

    /// 先把选中的图片都载入，再逐张认字。认字较慢，不能让后面的图片等着。
    private func take(_ loads: [() async -> Data?]) {
        importing += loads.count
        refresh()
        Task { [weak self] in
            var failed = 0
            for load in loads {
                let data = await load(), picture = await Self.prepare(data)
                guard let self, phase != .closing else { return }
                if let picture {
                    pictures.append(picture)
                    showPictures()
                    read(picture)
                } else { failed += 1 }
                importing -= 1
                refresh()
            }
            guard let self else { return }
            if failed > 0 {
                saveWhenReady = false
                refresh()
                showError(ServiceError("\(failed) 张图片打不开，其余已加入"))
            }
            resumeSave()
        }
    }

    /// 宿主接受 16 MB、3200 万像素以内的图片，在此范围内原样保存。
    private static func prepare(_ data: Data?) async -> MemoPicture? {
        await Task.detached(priority: .userInitiated) {
            let limit = 16 * 1024 * 1024, pixels: CGFloat = 32_000_000
            guard let data, let source = UIImage(data: data), let thumb = source.preparingThumbnail(of: source.size.bounded(60_000)) else { return nil }
            let fits = data.count <= limit && source.size.width * source.size.height <= pixels
            if fits, (try? LifeQueue.image(data)) != nil { return MemoPicture(data: data, thumb: thumb) }
            // 按像素总量缩小，长截图不会被压成一条细线。
            guard let small = source.preparingThumbnail(of: source.size.bounded(pixels * 0.96)) else { return nil }
            return [0.88, 0.7, 0.5].lazy.compactMap { small.jpegData(compressionQuality: $0) }.first { $0.count <= limit }.map { MemoPicture(data: $0, thumb: thumb) }
        }.value
    }

    /// 截图里的取件码、行程、账单等在本机识别，供本人勾选。
    private func read(_ picture: MemoPicture) {
        reading += 1
        let previous = reader
        reader = Task { [weak self] in
            await previous?.value
            defer {
                self?.reading -= 1
                self?.resumeSave()
            }
            guard let upload = try? LifeQueue.image(picture.data) else { return }
            let seen = await LifeRecognition.recognize(upload.name, picture.data)
            guard let self, let index = pictures.firstIndex(where: { $0.id == picture.id }) else { return }
            pictures[index].text = seen
            guard let found = try? await Life.run(LifeCommand(action: "suggest", text: seen ?? "", upload: upload)),
                  pictures.contains(where: { $0.id == picture.id }) else { return }
            if !found.conflicts.isEmpty { say("可能已经收过") }
            // 已经点了保存时，本人看不到后认出的账单和金额，只存图片，不替本人勾选。疑似重复的同样留给本人决定。
            let sole = pictures.count == 1 && importing == 0 && text.isEmpty && !saveWhenReady && found.conflicts.isEmpty
            pictureHints += found.items.filter { $0.kind != "note" && $0.kind != "later" }.map {
                MemoHint(items: [$0], picture: picture.id, chosen: sole)
            }
            showHints()
        }
    }

    private func showPictures() {
        stripRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, picture) in pictures.enumerated() {
            let image = UIImageView(image: picture.thumb)
            image.contentMode = .scaleAspectFill
            image.clipsToBounds = true
            image.layer.cornerRadius = 14
            image.layer.cornerCurve = .continuous
            image.isUserInteractionEnabled = true
            image.isAccessibilityElement = false
            let open = UIButton(type: .custom)
            open.accessibilityLabel = "图片 \(index + 1)"
            open.addAction(touchAction { [weak self] _ in
                self?.performTask { [weak self] in
                    let page = try await Preview.make(picture.data, name: "图片 \(index + 1).jpg")
                    self?.present(page, animated: true)
                }
            }, for: .touchUpInside)
            let remove = UIButton(configuration: .plain())
            remove.configuration?.image = icon("xmark.circle.fill")
            remove.configuration?.contentInsets = .init(top: 0, leading: 12, bottom: 12, trailing: 3)
            remove.configuration?.preferredSymbolConfigurationForImage = .init(paletteColors: [.white, UIColor.black.withAlphaComponent(0.6)])
            remove.accessibilityLabel = "移除图片 \(index + 1)"
            remove.addAction(touchAction(.stop) { [weak self] _ in
                guard let self else { return }
                pictures.removeAll { $0.id == picture.id }
                pictureHints.removeAll { $0.picture == picture.id }
                showPictures()
                showHints()
            }, for: .touchUpInside)
            for part in [open, remove] {
                part.translatesAutoresizingMaskIntoConstraints = false
                image.addSubview(part)
            }
            NSLayoutConstraint.activate([
                image.widthAnchor.constraint(equalToConstant: 64), image.heightAnchor.constraint(equalToConstant: 64),
                open.leadingAnchor.constraint(equalTo: image.leadingAnchor), open.trailingAnchor.constraint(equalTo: image.trailingAnchor),
                open.topAnchor.constraint(equalTo: image.topAnchor), open.bottomAnchor.constraint(equalTo: image.bottomAnchor),
                remove.topAnchor.constraint(equalTo: image.topAnchor, constant: 3), remove.trailingAnchor.constraint(equalTo: image.trailingAnchor),
                remove.widthAnchor.constraint(equalToConstant: 36), remove.heightAnchor.constraint(equalToConstant: 34)
            ])
            stripRow.addArrangedSubview(image)
        }
        if strip.isHidden != pictures.isEmpty { strip.isHidden = pictures.isEmpty; resize() }
        refresh()
    }

    // MARK: 保存与关闭

    private func save() {
        guard !isEmpty, phase != .saving, phase != .closing else { return }
        // 收音还在收尾、图片还没载完时先记下，等齐了再存。
        guard !hearing, importing == 0, reading == 0 else {
            saveWhenReady = true
            if phase == .starting || phase == .listening { pause() }
            refresh()
            return
        }
        field.resignFirstResponder()
        clip.stop()
        detecting?.cancel()
        phase = .saving
        refresh()
        performTask { [self] in
            do {
                // 刚说完就点保存时，标签还是上一次停顿时的。
                if analyzed != text { await analyze(text) }
                let command = try await command()
                try await commit(command)
                let extra = (textHints + pictureHints).filter(\.chosen)
                TouchFeedback.play(.success, from: self)
                close(extra.count == 1 ? extra[0].title : "已记下")
            } catch {
                phase = .idle
                refresh()
                throw error
            }
        }
    }

    /// 收音和图片都收齐后，继续刚才点下的保存。
    private func resumeSave() {
        guard saveWhenReady, !hearing, importing == 0, reading == 0 else { return }
        saveWhenReady = false
        refresh()
        save()
    }

    private func command() async throws -> LifeCommand {
        let text = text, voiced = keepsVoice && !clips.isEmpty
        let extra = (textHints + pictureHints).filter(\.chosen).flatMap(\.items)
        let upload = voiced ? try await voiceUpload() : try await pictureUpload()
        // 内容已全部拆成提醒、账单等记录时，不再另存一份相同的备忘。多张图片只认出其中一张时仍要保留整条。
        let split = !voiced && !extra.isEmpty && (text.isEmpty ? pictures.count == 1 : covered && textHints.allSatisfy(\.chosen))
        if split && upload == nil { return LifeCommand(action: "capture", text: text, origin: spoken ? "voice" : nil) }
        var items = extra
        if !split {
            // 只截断从图片认出的文字。手打的内容超长时由宿主拒绝并提示，不能悄悄丢掉后半段。
            let seen = Life.clip(pictures.compactMap { $0.text?.trimmed.nilIfEmpty }.joined(separator: "\n\n"))
            let body = text.nilIfEmpty ?? seen.nilIfEmpty
            let first = body?.split(whereSeparator: \.isNewline).first.map { String($0.prefix(100)) }
            var memo = LifeEntry(kind: voiced ? "voice" : "note", title: first ?? (voiced ? "语音备忘" : "图片备忘"), at: Life.millis(Date()))
            memo.body = body
            items.insert(memo, at: 0)
        }
        return LifeCommand(action: "save", items: items, upload: upload, origin: voiced || spoken && upload == nil ? "voice" : nil)
    }

    private func voiceUpload() async throws -> LifeUpload {
        let data = try Data(contentsOf: try await voice())
        guard data.count <= 16 * 1024 * 1024 else { throw ServiceError("原声超过 16 MB，请分几条保存") }
        return LifeUpload(name: "原声.m4a", content: data.base64EncodedString())
    }

    /// ACT: 一条记录只能带一个附件，多张图片合成一份 PDF。以后要逐张管理时，需给记录增加附件列表并同步各端。
    private func pictureUpload() async throws -> LifeUpload? {
        guard let first = pictures.first else { return nil }
        if pictures.count == 1 { return try LifeQueue.image(first.data) }
        let images = pictures.map(\.data)
        let pdf = try await Task.detached(priority: .userInitiated) { try PagedPDF.fit(images.map { PagedPDF.Page(image: $0) }, limit: 16 * 1024 * 1024) }.value
        return LifeUpload(name: "图片 \(images.count) 张.pdf", content: pdf.base64EncodedString())
    }

    private func leave() {
        guard phase != .saving, phase != .closing else { return }
        // 等待收尾时点关闭，先撤回刚才的保存。
        if saveWhenReady { saveWhenReady = false; refresh() }
        guard !isEmpty || importing > 0 else { close(nil); return }
        confirm("丢弃这条备忘？", button: "丢弃", destructive: true) { [weak self] in self?.close(nil) }
    }

    override func accessibilityPerformEscape() -> Bool { leave(); return true }

    private func close(_ message: String?) {
        guard phase != .closing else { return }
        phase = .closing
        [clock, deadline, detecting].forEach { $0?.cancel() }
        reader?.cancel()
        wave.active = false
        view.endEditing(true)
        view.isUserInteractionEnabled = false
        if let message { report(message) } else { absorb() }
        // 释放麦克风会占住主线程片刻，放到动画交给系统之后，点下去才立刻有反应。
        DispatchQueue.main.async { [self] in
            speech.cancel()
            try? FileManager.default.removeItem(at: drafts)
            Self.inUse.remove(drafts.lastPathComponent)
        }
    }

    /// 存好后面板收拢到岛的两侧报一声结果，再回到岛里。
    private func report(_ message: String) {
        shape = .done
        verdict = message
        UIAccessibility.post(notification: .announcement, argument: message)
        sealText.text = message
        placeSeal()
        // 内容收走后结果接着亮起，与轮廓一起交给系统。
        UIView.animate(withDuration: 0.24, delay: 0.15, options: .curveEaseOut) {
            for part in [self.sealMark, self.sealText] { part.alpha = 1 }
        }
        if UIAccessibility.isReduceMotionEnabled { body.set(form(.done)) } else { body.move(to: form(.done), .gather) }
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1450))
            self?.absorb()
        }
    }

    /// 被岛吸回去。
    private func absorb() {
        cover(false)
        UIView.animate(withDuration: 0.1) { for part in [self.sealMark, self.sealText] { part.alpha = 0 } }
        guard !UIAccessibility.isReduceMotionEnabled else {
            UIView.animate(withDuration: 0.2) { for part in [self.stage, self.aura, self.dim] { part.alpha = 0 } } completion: { _ in self.leaveScreen() }
            return
        }
        guard island != nil else {
            body.move(to: origin, .absorb, after: 0.44) { [self] in leaveScreen() }
            return
        }
        // 快要合拢时接着鼓一下，两段动作的速度是连续的。
        body.move(to: origin, .absorb, after: 0.29) { [self] in
            body.move(to: origin, .gulp) { [self] in leaveScreen() }
        }
    }

    /// 由呈现方关闭，连同面板上还没关的弹窗一起撤下。对自己调用只会关掉弹窗，留下一层点不动的面板。
    private func leaveScreen() { (presentingViewController ?? self).dismiss(animated: false) }
}

extension MemoIsland: UITextViewDelegate, UIGestureRecognizerDelegate {
    func textViewDidBeginEditing(_ textView: UITextView) {
        // 开始打字就停止收音，后到的识别结果不能覆盖手改的内容。
        guard phase == .starting || phase == .listening || phase == .finishing else { return }
        if speech.recording { speech.finish() }
        speech.cancel()
        settle()
    }

    func textViewDidChange(_ textView: UITextView) { textChanged() }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        // 展开后正文、图片和提示各自滚动，只有顶部能拖动面板。
        shape == .compact || touch.location(in: view).y < area.minY + inset + 44
    }
}

extension MemoIsland: PHPickerViewControllerDelegate, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        take(results.map(\.itemProvider).map { provider in
            {
                let type = provider.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: .image) == true } ?? UTType.image.identifier
                return await withCheckedContinuation { resume in
                    _ = provider.loadDataRepresentation(forTypeIdentifier: type) { data, _ in resume.resume(returning: data) }
                }
            }
        })
    }

    func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
        picker.dismiss(animated: true)
        guard let data = (info[.originalImage] as? UIImage)?.jpegData(compressionQuality: 0.9) else { return }
        take([{ data }])
    }
}

extension CGSize {
    /// 等比缩小到总像素不超过 pixels，不放大。长截图按长边缩会失去宽度，改用这个。
    nonisolated func bounded(_ pixels: CGFloat) -> CGSize {
        let ratio = min(1, (pixels / max(1, width * height)).squareRoot())
        return CGSize(width: max(1, (width * ratio).rounded(.down)), height: max(1, (height * ratio).rounded(.down)))
    }
}
