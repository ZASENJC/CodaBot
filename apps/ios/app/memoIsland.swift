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

/// 备忘录输入。从灵动岛滴落成小面板，默认边听边转文字；展开后可打字、加图，或改存原声。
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
    /// 提示至少停留到这个时刻，不被计时盖掉。
    private var noticeHold = Date.distantPast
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
    private let panel = UIVisualEffectView()
    /// 刚离开灵动岛时是同样的纯黑，落定后淡去，露出暗色玻璃。
    private let ink = UIView()
    /// 面板与岛之间拉细、断开的一段。
    private let neck = CAShapeLayer()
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
    private let result = UILabel()
    private let column = UIStackView()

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
        for part in [dim, aura, panel] { view.addSubview(part) }
        dim.alpha = 0
        aura.alpha = 0
        neck.fillColor = UIColor.black.cgColor
        view.layer.insertSublayer(neck, below: panel.layer)
        let glass = UIGlassEffect(style: .regular)
        glass.tintColor = UIColor.black.withAlphaComponent(0.72)
        panel.effect = glass
        ink.backgroundColor = .black
        ink.layer.cornerCurve = .continuous
        content.clipsToBounds = true
        content.layer.cornerCurve = .continuous
        content.alpha = 0
        panel.contentView.addSubview(ink)
        panel.contentView.addSubview(content)
        result.font = .preferredFont(forTextStyle: .headline)
        result.textColor = .white
        result.textAlignment = .center
        result.alpha = 0
        panel.contentView.addSubview(result)
        build()
        let outside = UITapGestureRecognizer(target: self, action: #selector(tapped))
        view.addGestureRecognizer(outside)
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged))
        drag.delegate = self
        panel.addGestureRecognizer(drag)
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
        for part in [header, field, strip, clip, hintBar, footer] { column.addArrangedSubview(part) }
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
            column.topAnchor.constraint(equalTo: content.topAnchor, constant: 12), bottom,
            header.heightAnchor.constraint(equalToConstant: 36),
            grow.widthAnchor.constraint(equalToConstant: 36), grow.heightAnchor.constraint(equalToConstant: 36),
            strip.heightAnchor.constraint(equalToConstant: 64), hintBar.heightAnchor.constraint(equalToConstant: 34),
            placeholder.topAnchor.constraint(equalTo: field.contentLayoutGuide.topAnchor, constant: 4),
            placeholder.leadingAnchor.constraint(equalTo: field.frameLayoutGuide.leadingAnchor),
            placeholder.trailingAnchor.constraint(equalTo: field.frameLayoutGuide.trailingAnchor)
        ])
    }

    // MARK: 形状

    /// 灵动岛的位置。iOS 27.1 起由系统给出，更早的版本按安全区推算。没有灵动岛时从屏幕上沿外滴落。
    private var source: CGRect {
        #if compiler(>=6.4.2)
        if #available(iOS 27.1, *),
           let region = view.reservedRegions(kind: .occlusion).first(where: { $0.frame.minY <= 0 && $0.frame.width < view.bounds.width * 0.6 }) {
            return region.frame.inset(by: region.margins)
        }
        #endif
        let top = view.safeAreaInsets.top
        if traitCollection.userInterfaceIdiom == .phone, top >= 59 {
            return CGRect(x: view.bounds.midX - 62, y: top - 48, width: 124, height: 36)
        }
        return CGRect(x: view.bounds.midX - 60, y: -44, width: 120, height: 36)
    }

    private func frame(for shape: Shape) -> CGRect {
        let bounds = view.bounds, safe = view.safeAreaInsets
        let top = max(safe.top, 12) + (source.minY > 0 ? -2 : 6)
        func centered(_ size: CGSize) -> CGRect {
            CGRect(x: (bounds.midX - size.width / 2).rounded(), y: top, width: size.width, height: size.height)
        }
        let limit = min(bounds.height - safe.bottom, bounds.height - keyboard) - top - 10
        switch shape {
        case .island: return source
        case .done:
            let size = result.sizeThatFits(CGSize(width: bounds.width - 80, height: 60))
            return centered(CGSize(width: ceil(size.width) + 44, height: 46))
        case .compact:
            let width = min(bounds.width - 64, 360)
            return centered(CGSize(width: width, height: min(limit, compactHeight(width))))
        case .full:
            let width = min(bounds.width - 16, 560)
            return centered(CGSize(width: width, height: min(limit, max(430, compactHeight(width)))))
        }
    }

    private func compactHeight(_ width: CGFloat) -> CGFloat {
        let line = field.font?.lineHeight ?? 24
        let wanted = field.sizeThatFits(CGSize(width: width - 28, height: .greatestFiniteMagnitude)).height
        var height = 12 + 36 + 8 + min(max(wanted, line + 8), line * 4 + 8) + 8 + 46 + 14
        if !hintBar.isHidden { height += 42 }
        if !strip.isHidden { height += 72 }
        if !clip.isHidden { height += 52 }
        return ceil(height)
    }

    private func place(_ next: Shape) {
        shape = next
        let frame = frame(for: next)
        let radius: CGFloat = next == .full ? 38 : next == .compact ? 34 : frame.height / 2
        panel.frame = frame
        panel.cornerConfiguration = .corners(radius: .fixed(radius))
        ink.frame = CGRect(origin: .zero, size: frame.size)
        for part in [ink, content] { part.layer.cornerRadius = radius }
        if next == .compact || next == .full {
            // 展开后才有的按钮随形状一起出现。
            refresh()
            content.frame = CGRect(origin: .zero, size: frame.size)
            content.layoutIfNeeded()
            followText()
        }
        result.frame = CGRect(origin: .zero, size: frame.size)
        aura.frame = frame.insetBy(dx: -64, dy: -56).offsetBy(dx: 0, dy: 26)
    }

    private func move(to next: Shape, duration: TimeInterval = 0.5, bounce: CGFloat = 0.2, done: (() -> Void)? = nil) {
        guard !UIAccessibility.isReduceMotionEnabled else {
            UIView.animate(withDuration: 0.18) { self.place(next) } completion: { _ in done?() }
            return
        }
        UIView.animate(springDuration: duration, bounce: bounce, options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.place(next)
        } completion: { _ in done?() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        dim.frame = view.bounds
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !opened else { return }
        opened = true
        prepareDrafts()
        UIView.performWithoutAnimation { place(UIAccessibility.isReduceMotionEnabled ? (typing ? .full : .compact) : .island) }
        TouchFeedback.play(.press, from: self)
        phase = .idle
        if !typing { listen() }
        // 等黑色小块先出现在岛的位置，再开始下落。
        DispatchQueue.main.async { [weak self] in self?.fall() }
    }

    private func fall() {
        let target: Shape = typing ? .full : .compact
        UIView.animate(withDuration: 0.36, delay: 0, options: .curveEaseOut) { self.dim.alpha = 1 }
        UIView.animate(withDuration: 0.6, delay: 0.16, options: .curveEaseOut) { self.aura.alpha = 1 }
        UIView.animate(withDuration: 0.3, delay: 0.2, options: [.curveEaseOut, .allowUserInteraction]) { self.content.alpha = 1 }
        UIView.animate(withDuration: 0.44, delay: 0.34, options: [.curveEaseInOut, .allowUserInteraction]) { self.ink.alpha = 0 }
        move(to: target, duration: 0.62, bounce: 0.28) { [weak self] in
            guard let self, typing, phase == .idle else { return }
            field.becomeFirstResponder()
        }
        stretch(opening: true)
        UIAccessibility.post(notification: .screenChanged, argument: typing ? field : talk)
    }

    /// 颈部由宽到细再断开，收回时倒放。只有灵动岛机型需要。
    private func stretch(opening: Bool) {
        let island = source, top = frame(for: .compact).minY
        guard island.minY > 0, !UIAccessibility.isReduceMotionEnabled else { return }
        func shape(_ edge: CGFloat, _ waist: CGFloat, reach: CGFloat = 1) -> CGPath {
            let path = CGMutablePath(), y0 = island.maxY - 6, y1 = y0 + (top + 6 - y0) * reach, middle = (y0 + y1) / 2, x = island.midX
            path.move(to: CGPoint(x: x - edge, y: y0))
            path.addQuadCurve(to: CGPoint(x: x - edge, y: y1), control: CGPoint(x: x - waist, y: middle))
            path.addLine(to: CGPoint(x: x + edge, y: y1))
            path.addQuadCurve(to: CGPoint(x: x + edge, y: y0), control: CGPoint(x: x + waist, y: middle))
            path.closeSubpath()
            return path
        }
        // 面板上沿离开岛之前，颈部藏在岛后面。
        let wide = island.width / 2 - 8
        let shapes = [shape(wide, wide, reach: 0), shape(wide, wide, reach: 0), shape(wide * 0.86, wide * 0.5), shape(wide * 0.5, 1),
                      shape(wide * 0.26, -wide * 0.24), shape(0, 0)]
        let motion = CAKeyframeAnimation(keyPath: "path")
        motion.values = opening ? shapes : shapes.reversed()
        motion.keyTimes = opening ? [0, 0.26, 0.44, 0.7, 0.88, 1] : [0, 0.16, 0.36, 0.62, 0.8, 1]
        motion.duration = opening ? 0.5 : 0.3
        motion.beginTime = opening ? 0 : CACurrentMediaTime() + 0.1
        motion.fillMode = .backwards
        neck.path = shape(0, 0)
        neck.add(motion, forKey: "neck")
    }

    override func viewWillTransition(to size: CGSize, with coordinator: UIViewControllerTransitionCoordinator) {
        super.viewWillTransition(to: size, with: coordinator)
        coordinator.animate { _ in if self.shape != .island { self.place(self.shape) } }
    }

    private func resize() {
        guard shape == .compact || shape == .full else { return }
        if frame(for: shape) == panel.frame { followText() } else { move(to: shape, duration: 0.36, bounce: 0.08) }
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
    private func expand() {
        guard shape == .compact else { return }
        move(to: .full, duration: 0.52, bounce: 0.18)
        if text.isEmpty { field.becomeFirstResponder() }
    }

    @objc private func tapped(_ gesture: UITapGestureRecognizer) {
        if panel.frame.contains(gesture.location(in: view)) {
            if shape == .compact { TouchFeedback.play(.tap); expand() }
        } else { leave() }
    }

    @objc private func dragged(_ gesture: UIPanGestureRecognizer) {
        guard shape == .compact || shape == .full, phase != .saving else { return }
        let offset = gesture.translation(in: view).y, speed = gesture.velocity(in: view).y
        switch gesture.state {
        case .changed:
            var frame = frame(for: shape)
            if offset > 0 { frame.size.height += offset * (shape == .compact ? 0.5 : 0.12) } else { frame.origin.y += offset * 0.4 }
            panel.frame = frame
        case .ended, .cancelled:
            let down = offset + speed * 0.12
            if gesture.state == .ended, shape == .compact, down > 70 { TouchFeedback.play(.selection); expand() }
            else if gesture.state == .ended, down < -90 {
                if shape == .full { toggleSize() } else { move(to: shape, duration: 0.34, bounce: 0.1); leave() }
            } else { move(to: shape, duration: 0.4, bounce: 0.2) }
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
        noticeHold = message == nil ? .distantPast : Date().addingTimeInterval(3)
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
                if keepsVoice, Date() > noticeHold { notice.text = String(format: "%d:%02d", seconds / 60, seconds % 60) }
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
        talk.configuration?.image = listening ? nil : icon("mic.fill")
        talk.accessibilityLabel = listening ? "停止收音" : text.isEmpty ? "开始说" : "继续说"
        talk.isEnabled = phase != .saving && phase != .finishing
        wave.active = phase == .listening || phase == .starting
        if wave.alpha != (listening ? 1 : 0) { UIView.animate(withDuration: 0.24) { self.wave.alpha = listening ? 1 : 0 } }
        light.set(active: listening, listening: listening)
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
        speech.cancel()
        [clock, deadline, detecting].forEach { $0?.cancel() }
        view.endEditing(true)
        view.isUserInteractionEnabled = false
        reader?.cancel()
        try? FileManager.default.removeItem(at: drafts)
        Self.inUse.remove(drafts.lastPathComponent)
        wave.active = false
        UIView.animate(withDuration: 0.14) { self.content.alpha = 0 }
        guard let message else { retract(); return }
        let text = NSMutableAttributedString(attachment: NSTextAttachment(image: UIImage(systemName: "checkmark.circle.fill",
            withConfiguration: UIImage.SymbolConfiguration(font: result.font))?.withTintColor(.white) ?? UIImage()))
        text.append(NSAttributedString(string: "  " + message))
        result.attributedText = text
        UIAccessibility.post(notification: .announcement, argument: message)
        UIView.animate(withDuration: 0.2, delay: 0.1) { self.result.alpha = 1 }
        move(to: .done, duration: 0.44, bounce: 0.24)
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1150))
            self?.retract()
        }
    }

    private func retract() {
        UIView.animate(withDuration: 0.12) { self.result.alpha = 0 }
        UIView.animate(withDuration: 0.16) { self.ink.alpha = 1 }
        UIView.animate(withDuration: 0.34, delay: 0.04, options: .curveEaseIn) {
            self.dim.alpha = 0
            self.aura.alpha = 0
        }
        guard !UIAccessibility.isReduceMotionEnabled else {
            UIView.animate(withDuration: 0.2) { self.panel.alpha = 0 } completion: { _ in self.leaveScreen() }
            return
        }
        stretch(opening: false)
        move(to: .island, duration: 0.4, bounce: 0) { [weak self] in self?.leaveScreen() }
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
        shape == .compact || touch.location(in: panel).y < 60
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
