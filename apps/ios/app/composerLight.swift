import UIKit

/// 把麦克风的音量变成光的强弱。以周围的环境声为底，手机拿远拿近、录音模式不同时都看得出起伏。
private struct VoicePulse {
    /// 弧光跟得紧，光雾慢半拍，亮起来时从底边往上漫开。
    private(set) var quick: CGFloat = 0
    private(set) var slow: CGFloat = 0
    /// 声音越大，光左右晃得越快。
    private(set) var phase: CGFloat = 0
    private var near: CGFloat = 0
    private var target: CGFloat = 0
    private var silence: CGFloat = 0
    private var recent: [CGFloat] = []
    var resting: Bool { target == 0 && max(near, quick, slow) < 0.004 }

    /// level 由麦克风给出，每 45 分贝为 1。
    mutating func hear(_ level: CGFloat) {
        silence = 0
        // 刚打开时会送来几段全空的声音，不能当成环境声。
        guard level > -0.99 else { target = 0; return }
        recent = recent.suffix(39) + [level]
        // 一打开就说话时还没听到环境声，先按安静的房间算。
        let floor = min(0.15, recent.min() ?? level) + 0.1, peak = recent.max() ?? level
        // 压低中间的音量，字与字之间的轻重才看得出来。
        target = pow(min(1, max(0, (level - floor) / max(0.6, peak - floor))), 1.7)
    }

    mutating func hush() {
        target = 0
        recent = []
    }

    /// 音量每秒只来十次左右，逐帧补成连续的起伏。起得快、落得慢，字与字之间不会突然暗下去。
    mutating func step(_ time: CGFloat) {
        func follow(_ value: CGFloat, _ goal: CGFloat, _ rise: CGFloat, _ fall: CGFloat) -> CGFloat {
            value + (goal - value) * (1 - exp(-time / (goal > value ? rise : fall)))
        }
        // 麦克风已关、还在等识别收尾时不再有音量送来，光要自己落下去。
        silence += time
        if silence > 0.4 { target = 0 }
        near = follow(near, target, 0.04, 0.09)
        quick = follow(quick, near, 0.03, 0.05)
        slow = follow(slow, quick, 0.09, 0.26)
        phase += time * (0.7 + 2.6 * quick)
    }
}

/// 光带由三层不同宽度的弧形透明度蒙版叠加，变色和位移交给 Core Animation。
final class ComposerLight: UIView {
    private let light = CALayer()
    /// 三层光各有一个外框。随音量的涨落加在外框上，与层内自己的漂移和呼吸互不覆盖。
    private let lifts = [CALayer(), CALayer(), CALayer()]
    private let mist = CAGradientLayer()
    private let ribbon = CAGradientLayer()
    private let halo = CAGradientLayer()
    private var active = false
    private var listening = false
    private var energy: CGFloat = 0
    private var reduceMotion: Bool { UIAccessibility.isReduceMotionEnabled }
    /// 映在底边外的倒影：以顶边为轴向下翻转、压扁并减淡，颜色与动画和本体同步。
    private let reflected: Bool
    private weak var reflection: ComposerLight?
    private let fade = CAGradientLayer()
    /// 光穿过底边时的亮度。本体收到这个值，倒影从同一值开始，边界两侧连续。
    private static let crossing: CGFloat = 0.4
    /// 收音时没有别的音量指示，全由光来表现。涨落更大，自身的呼吸收浅，不与音量混在一起。
    private let vocal: Bool
    private var pulse = VoicePulse()
    private var link: CADisplayLink?
    /// 每一帧的强弱，供旁边的光一起涨落。
    var echo: ((CGFloat) -> Void)?

    init(reflected: Bool = false, reflection: ComposerLight? = nil, vocal: Bool = false) {
        self.reflected = reflected
        self.reflection = reflection
        self.vocal = vocal
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        if reflected {
            // 两端在圆角之前淡出，倒影不会沿底边拖出横线。
            fade.startPoint = CGPoint(x: 0, y: 0.5)
            fade.endPoint = CGPoint(x: 1, y: 0.5)
            fade.colors = [UIColor.clear, .clear, .black, .black, .clear, .clear].map(\.cgColor)
            fade.locations = [0, 0.07, 0.34, 0.66, 0.93, 1]
            layer.mask = fade
        } else if reflection != nil {
            fade.colors = [1, 0.88, 0.62, Self.crossing].map { UIColor.black.withAlphaComponent($0).cgColor }
            layer.mask = fade
        }
        layer.addSublayer(light)
        light.anchorPoint = CGPoint(x: 0.5, y: 1)
        for (lift, (stripe, mask)) in zip(lifts, [(mist, Self.haze), (ribbon, Self.arc), (halo, Self.rim)]) {
            stripe.startPoint = CGPoint(x: 0, y: 0.5)
            stripe.endPoint = CGPoint(x: 1, y: 0.5)
            let shape = CALayer()
            shape.contents = mask
            stripe.mask = shape
            lift.anchorPoint = CGPoint(x: 0.5, y: 1)
            lift.addSublayer(stripe)
            light.addSublayer(lift)
        }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: ComposerLight, _: UITraitCollection) in
            view.refresh()
        }
        for name in [UIAccessibility.reduceMotionStatusDidChangeNotification, UIApplication.didEnterBackgroundNotification,
                     UIApplication.didBecomeActiveNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: name, object: nil)
        }
        if vocal { swell() } else { adjustLevel(0) }
        refresh()
    }
    required init?(coder: NSCoder) { nil }

    private static let haze = shape(height: 0.08, softness: 0.47)
    private static let arc = shape(height: 0.20, softness: 0.16)
    private static let rim = shape(height: 0.015, softness: 0.087)

    private static func shape(height: Double, softness: Double) -> CGImage? {
        let w = 320, h = 96
        var pixels = [UInt32](repeating: 0, count: w * h)
        for i in 0..<w {
            let x = 2 * Double(i) / Double(w - 1) - 1
            let curve = height * exp(-6 * x * x)
            let horizontal = exp(-4.2 * x * x)
            for j in 0..<h {
                let y = 1 - Double(j) / Double(h - 1)
                let d = (y - curve) / (softness * (1 - 0.55 * abs(x)))
                pixels[j * w + i] = UInt32(255 * horizontal * exp(-d * d)) * 0x01010101
            }
        }
        guard let provider = CGDataProvider(data: pixels.withUnsafeBytes { Data($0) } as CFData) else { return nil }
        return CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                       bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                       provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    override func didMoveToWindow() { super.didMoveToWindow(); refresh() }
    override func layoutSubviews() {
        super.layoutSubviews()
        let height = reflected ? bounds.height : min(132, bounds.height)
        guard height > 0, bounds.width > 0 else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        fade.frame = bounds
        if !reflected {
            // 只在最后 20 点收暗，输入框变高时不影响上方的光。
            let start = max(0, 1 - 20 / bounds.height)
            fade.locations = [0, 0.35, 0.7, 1].map { NSNumber(value: Double(start + (1 - start) * $0)) }
        }
        light.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: height)
        light.position = CGPoint(x: bounds.midX, y: reflected ? bounds.minY : bounds.maxY)
        for (lift, stripe) in zip(lifts, [mist, ribbon, halo]) {
            lift.bounds = light.bounds
            lift.position = CGPoint(x: light.bounds.midX, y: light.bounds.maxY)
            stripe.frame = light.bounds.insetBy(dx: -bounds.width * 0.21, dy: 0)
            stripe.mask?.frame = stripe.bounds
        }
        CATransaction.commit()
    }

    func set(active: Bool, listening: Bool) {
        guard self.active != active || self.listening != listening else { return }
        self.active = active
        self.listening = listening
        reflection?.set(active: active, listening: listening)
        if vocal {
            if !listening { pulse.hush() }
            run()
            return
        }
        energy = 0
        adjustLevel(0)
    }

    func adjustLevel(_ level: CGFloat) {
        guard !vocal else {
            if listening { pulse.hear(level) }
            return
        }
        reflection?.adjustLevel(level)
        let sound = max(0, min(1, level))
        energy = sound > energy ? 0.28 * energy + 0.72 * sound : 0.84 * energy + 0.16 * sound
        let gain = reduceMotion ? 0 : energy
        CATransaction.begin()
        CATransaction.setAnimationDuration(reduceMotion ? 0 : listening ? 0.10 : 0.28)
        let strength: CGFloat = listening ? 0.65 + gain * 0.52 : active ? 1.08 : 0.87
        light.setAffineTransform(CGAffineTransform(scaleX: 1, y: reflected ? -strength : strength))
        light.opacity = Float(listening ? 0.82 + gain * 0.18 : active ? 1 : 0.85) * (reflected ? Float(Self.crossing) : 1)
        CATransaction.commit()
    }

    /// 停下后等光落回原处再歇。离开屏幕时一并停掉。
    private func run() {
        let running = vocal && window != nil && (listening || !pulse.resting)
        guard running != (link != nil) else { return }
        link?.invalidate()
        link = running ? CADisplayLink(target: self, selector: #selector(beat)) : nil
        link?.add(to: .main, forMode: .common)
    }

    @objc private func beat(_ link: CADisplayLink) {
        pulse.step(CGFloat(min(0.05, max(0, link.targetTimestamp - link.timestamp))))
        swell()
        run()
    }

    /// 声音越大，光涨得越高、越宽、越亮。减弱动态效果时只变亮度。
    private func swell() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (n, lift) in lifts.enumerated() {
            let power = n == 0 ? pulse.slow : pulse.quick, reach = reduceMotion ? 0.3 : power
            let sway = reduceMotion ? 0 : sin(pulse.phase * [0.7, 1, 1.3][n] + [0, 2, 4][n]) * power
            lift.setAffineTransform(CGAffineTransform(translationX: sway * [40, -30, 20][n], y: 0)
                .rotated(by: sway * [0.02, 0.05, 0][n])
                .scaledBy(x: 0.9 + 0.3 * reach, y: [0.55, 0.45, 0.8][n] + [1.15, 1.5, 0.9][n] * reach))
            lift.opacity = Float([0.5, 0.6, 0.7][n] + [0.5, 0.4, 0.3][n] * power)
        }
        CATransaction.commit()
        echo?(pulse.slow)
    }

    @objc private func refresh() {
        run()
        let dark = traitCollection.userInterfaceStyle == .dark
        let colors: [UInt32] = dark ? [0xffad65, 0x62e1b9, 0x88baff, 0xdd69f0, 0xff746e, 0xffdd92, 0x46decc] :
                                     [0xffa043, 0x0ebd96, 0x448bff, 0xb342ed, 0xff5674, 0xffbf44, 0x00b99f]
        func spectrum(_ offset: Int, white: CGFloat) -> [CGColor] {
            (0..<9).map { index in
                let hex = colors[(index + offset) % colors.count]
                func channel(_ value: UInt32) -> CGFloat { white + (1 - white) * CGFloat(value & 255) / 255 }
                return UIColor(red: channel(hex >> 16), green: channel(hex >> 8), blue: channel(hex), alpha: 1).cgColor
            }
        }
        for (n, band) in [mist, ribbon, halo].enumerated() {
            band.removeAllAnimations()
            let tint: CGFloat = dark && n == 1 ? (vocal ? 0.16 : 0.51) : 0.0
            let shift = [0, 1, 3][n]
            band.colors = spectrum(shift, white: tint)
            band.opacity = vocal ? [0.78, 0.92, 0.9][n] : dark ? [0.56, 0.70, 0.54][n] : [0.33, 0.51, 0.44][n]
            guard window != nil, !reduceMotion, UIApplication.shared.applicationState != .background else { continue }
            func loop(_ animation: CAPropertyAnimation, _ key: String) {
                animation.repeatCount = .infinity
                // 边说边填时表单会重排，光先被移出再放回。按同一个时钟接着走，颜色不会跳。
                if vocal { animation.timeOffset = CACurrentMediaTime().truncatingRemainder(dividingBy: animation.duration * 2) }
                band.add(animation, forKey: key)
            }
            let hue = CAKeyframeAnimation(keyPath: "colors")
            hue.values = (0...colors.count).map { spectrum($0 + shift, white: tint) }
            hue.duration = [12.4, 16.5, 11.2][n]
            loop(hue, "spectrum")
            let wave = CAKeyframeAnimation(keyPath: "transform.translation.x")
            wave.values = [[0, 48, -38, 12, 0], [0, 27, -30, 3, 0], [0, -50, 35, -12, 0]][n]
            wave.duration = [9.4, 10.1, 8.9][n]
            wave.calculationMode = .cubic
            loop(wave, "drift")
            let breathe = CABasicAnimation(keyPath: "opacity")
            breathe.fromValue = band.opacity
            breathe.toValue = band.opacity * (vocal ? 0.86 : 0.58)
            breathe.duration = [2.7, 2.1, 2.5][n]
            breathe.autoreverses = true
            loop(breathe, "breath")
        }
    }
}

/// 输入框轮廓：顶边最清楚，向下渐隐，不在辉光最亮的底边画线。
private final class ComposerOutline: UIView {
    private let fade = CAGradientLayer()

    init(radius: CGFloat) {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        layer.cornerCurve = .continuous
        layer.cornerRadius = radius
        layer.borderWidth = 0.7
        fade.colors = [UIColor.black.cgColor, UIColor.black.withAlphaComponent(0.55).cgColor, UIColor.clear.cgColor]
        fade.locations = [0, 0.45, 0.95]
        layer.mask = fade
        updateColor()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: ComposerOutline, _: UITraitCollection) in view.updateColor() }
    }
    required init?(coder: NSCoder) { nil }

    private func updateColor() {
        layer.borderColor = UIColor.label.withAlphaComponent(0.09).resolvedColor(with: traitCollection).cgColor
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        fade.frame = bounds
        CATransaction.commit()
    }
}

/// 光带与录音控件共用同一张底板，正常输入的文本框保留布局和草稿。
final class ComposerSurface: UIView {
    private let spill = ComposerLight(reflected: true)
    private let outline = ComposerOutline(radius: 28)
    let light: ComposerLight
    let transcript = UILabel()
    let finish = UIButton(configuration: .glass())
    private let plate = UIView()
    private let clock = UILabel()
    private let voice = UIStackView()
    private let input: UIStackView
    private let symbol = UIImageView(image: icon("mic"))
    private var narrow: NSLayoutConstraint!
    private var wide: NSLayoutConstraint!
    private var started: ContinuousClock.Instant?
    private var timer: Task<Void, Never>?
    private(set) var listening = false

    init(input: UIStackView) {
        self.input = input
        light = ComposerLight(reflection: spill)
        super.init(frame: .zero)
        plate.backgroundColor = UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(white: 0.104, alpha: 1) : UIColor(red: 0.965, green: 0.969, blue: 0.984, alpha: 1)
        }
        plate.layer.cornerCurve = .continuous
        plate.layer.cornerRadius = 28
        plate.clipsToBounds = true
        addSubview(spill)
        addSubview(plate)
        plate.addSubview(light)
        plate.addSubview(outline)
        addSubview(input)
        plate.addSubview(voice)
        voice.axis = .horizontal
        voice.alignment = .center
        voice.alpha = 0
        voice.spacing = 6
        voice.addArrangedSubview(symbol)
        voice.addArrangedSubview(clock)
        voice.addArrangedSubview(finish)
        symbol.contentMode = .center
        symbol.tintColor = .label
        symbol.preferredSymbolConfiguration = UIImage.SymbolConfiguration(textStyle: .title3)
        clock.font = .monospacedDigitSystemFont(ofSize: 19, weight: .medium)
        clock.textColor = .label
        clock.textAlignment = .center
        clock.adjustsFontSizeToFitWidth = true
        clock.minimumScaleFactor = 0.76
        finish.configuration?.image = icon("stop.fill")
        finish.configuration?.cornerStyle = .capsule
        finish.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 15, weight: .semibold)
        finish.accessibilityLabel = "停止语音输入"
        transcript.numberOfLines = 3
        transcript.lineBreakMode = .byTruncatingHead
        transcript.textAlignment = .center
        transcript.font = .preferredFont(forTextStyle: .body)
        transcript.adjustsFontForContentSizeCategory = true
        transcript.isHidden = true
        for view in [spill, plate, input, light, outline, voice] { view.translatesAutoresizingMaskIntoConstraints = false }
        wide = plate.widthAnchor.constraint(equalTo: widthAnchor)
        narrow = plate.widthAnchor.constraint(equalToConstant: 216)
        narrow.priority = .defaultHigh
        NSLayoutConstraint.activate([
            input.topAnchor.constraint(equalTo: topAnchor), input.bottomAnchor.constraint(equalTo: bottomAnchor),
            input.leadingAnchor.constraint(equalTo: leadingAnchor), input.trailingAnchor.constraint(equalTo: trailingAnchor),
            plate.centerXAnchor.constraint(equalTo: centerXAnchor), plate.bottomAnchor.constraint(equalTo: bottomAnchor), wide,
            plate.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor),
            // 倒影自身的亮峰藏在底板后面，露出的部分只向下变淡。
            spill.topAnchor.constraint(equalTo: plate.bottomAnchor, constant: -8), spill.heightAnchor.constraint(equalToConstant: 34),
            spill.leadingAnchor.constraint(equalTo: plate.leadingAnchor), spill.trailingAnchor.constraint(equalTo: plate.trailingAnchor),
            outline.topAnchor.constraint(equalTo: plate.topAnchor), outline.bottomAnchor.constraint(equalTo: plate.bottomAnchor),
            outline.leadingAnchor.constraint(equalTo: plate.leadingAnchor), outline.trailingAnchor.constraint(equalTo: plate.trailingAnchor),
            light.topAnchor.constraint(equalTo: plate.topAnchor), light.bottomAnchor.constraint(equalTo: plate.bottomAnchor),
            light.leadingAnchor.constraint(equalTo: plate.leadingAnchor), light.trailingAnchor.constraint(equalTo: plate.trailingAnchor),
            voice.leadingAnchor.constraint(equalTo: plate.leadingAnchor, constant: 8),
            voice.trailingAnchor.constraint(equalTo: plate.trailingAnchor, constant: -8),
            voice.centerYAnchor.constraint(equalTo: plate.centerYAnchor),
            finish.widthAnchor.constraint(equalToConstant: 44), finish.heightAnchor.constraint(equalToConstant: 44),
            symbol.widthAnchor.constraint(equalToConstant: 44)
        ])
        let height = plate.heightAnchor.constraint(equalTo: heightAnchor)
        height.identifier = "typing"
        height.isActive = true
        inputHeight = height
        voiceHeight = plate.heightAnchor.constraint(equalToConstant: 56)
    }
    private var inputHeight: NSLayoutConstraint!
    private var voiceHeight: NSLayoutConstraint!
    required init?(coder: NSCoder) { nil }
    deinit { timer?.cancel() }

    func setVoice(_ visible: Bool) {
        guard visible != listening else { return }
        listening = visible
        timer?.cancel()
        started = nil
        clock.text = "00:00"
        transcript.isHidden = true
        transcript.text = nil
        layoutIfNeeded()
        wide.isActive = false
        narrow.isActive = false
        inputHeight.isActive = false
        voiceHeight.isActive = false
        (visible ? narrow : wide).isActive = true
        (visible ? voiceHeight : inputHeight).isActive = true
        if visible { bringSubviewToFront(plate) } else { bringSubviewToFront(input) }
        input.accessibilityElementsHidden = visible
        voice.accessibilityElementsHidden = !visible
        light.set(active: true, listening: visible)
        let duration = UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.39
        UIView.animate(withDuration: duration, delay: 0, usingSpringWithDamping: 0.87, initialSpringVelocity: 0.1,
                       options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.input.alpha = visible ? 0 : 1
            self.voice.alpha = visible ? 1 : 0
            self.layoutIfNeeded()
        }
    }

    func startTimer() {
        let start = ContinuousClock.now
        started = start
        timer?.cancel()
        timer = Task { [weak self] in
            while !Task.isCancelled {
                guard self?.started == start else { return }
                let t = Int(start.duration(to: .now).components.seconds)
                self?.clock.text = String(format: "%02d:%02d", t / 60, t % 60)
                try? await Task.sleep(for: .milliseconds(200))
            }
        }
    }

    func preview(_ result: String) {
        guard listening else { return }
        transcript.text = result
        transcript.isHidden = result.isEmpty
    }
}
