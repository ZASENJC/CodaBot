import UIKit

/// 收音时的彩色波形。安静时只剩一条缓慢起伏的细线，声音越大越舒展。
final class MemoWave: UIView {
    private struct Ribbon {
        let color: UIColor
        let turns: CGFloat
        let speed: CGFloat
        let height: CGFloat
    }
    private static let ribbons = [
        Ribbon(color: UIColor(red: 0.27, green: 0.87, blue: 0.80, alpha: 1), turns: 1.3, speed: 1.0, height: 0.82),
        Ribbon(color: UIColor(red: 0.36, green: 0.62, blue: 1.00, alpha: 1), turns: 1.7, speed: -1.3, height: 1.00),
        Ribbon(color: UIColor(red: 0.80, green: 0.38, blue: 0.96, alpha: 1), turns: 1.1, speed: 1.6, height: 0.90),
        Ribbon(color: UIColor(red: 1.00, green: 0.50, blue: 0.42, alpha: 1), turns: 2.1, speed: -0.8, height: 0.62)
    ]
    private var link: CADisplayLink?
    private var energy: CGFloat = 0
    private var level: CGFloat = 0
    private var phase: CGFloat = 0

    var active = false {
        didSet {
            guard active != oldValue else { return }
            level = 0
            setRunning(active || energy > 0.01)
        }
    }

    init() {
        super.init(frame: .zero)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { nil }

    func push(_ value: CGFloat) { level = max(level, min(1, max(0, value))) }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        // 表单重排时会先移出再放回，回来后接着动。
        setRunning(window != nil && (active || energy > 0.01))
    }

    private func setRunning(_ running: Bool) {
        guard running != (link != nil) else { return }
        link?.invalidate()
        link = nil
        if running {
            let next = CADisplayLink(target: self, selector: #selector(tick))
            next.add(to: .main, forMode: .common)
            link = next
        }
    }

    @objc private func tick(_ link: CADisplayLink) {
        let step = CGFloat(min(0.05, link.targetTimestamp - link.timestamp))
        // 起音快、收音慢，说话的间隙不会突然塌下去。
        energy += (level - energy) * (level > energy ? 0.34 : 0.07)
        level *= 0.86
        if !UIAccessibility.isReduceMotionEnabled { phase += step * (1.5 + energy * 2.4) }
        if !active && energy < 0.01 { setRunning(false) }
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext(), bounds.width > 8 else { return }
        let middle = bounds.midY, reach = bounds.height / 2 - 2
        let size = active || energy > 0.01 ? 1.6 + (reach - 1.6) * pow(energy, 0.8) : 0.8
        let points = Int(bounds.width / 3)
        func envelope(_ x: CGFloat) -> CGFloat { pow(cos(x * .pi / 2), 2) }
        context.setBlendMode(.plusLighter)
        for ribbon in Self.ribbons {
            let shift = phase * ribbon.speed
            let path = CGMutablePath()
            for side in [CGFloat(-1), 1] {
                for index in 0...points {
                    let ratio = CGFloat(side < 0 ? index : points - index) / CGFloat(points)
                    let x = ratio * 2 - 1
                    let swell = 0.52 + 0.48 * sin(x * ribbon.turns * .pi * 2 + shift + (side < 0 ? 0 : 0.9))
                    let point = CGPoint(x: bounds.width * ratio, y: middle + side * size * ribbon.height * envelope(x) * swell)
                    if side < 0 && index == 0 { path.move(to: point) } else { path.addLine(to: point) }
                }
            }
            path.closeSubpath()
            context.addPath(path)
            context.setFillColor(ribbon.color.withAlphaComponent(0.62).cgColor)
            context.fillPath()
        }
        // 中间的亮线把几条色带收在一起，两端淡出。
        let line = CGMutablePath()
        for index in 0...points {
            let ratio = CGFloat(index) / CGFloat(points), x = ratio * 2 - 1
            let point = CGPoint(x: bounds.width * ratio, y: middle + sin(x * 5 + phase * 1.4) * size * 0.26 * envelope(x))
            if index == 0 { line.move(to: point) } else { line.addLine(to: point) }
        }
        context.saveGState()
        context.addPath(line)
        context.setLineWidth(1.6)
        context.replacePathWithStrokedPath()
        context.clip()
        let glow = [0, 0.9, 0].map { UIColor.white.withAlphaComponent($0).cgColor } as CFArray
        if let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: glow, locations: [0, 0.5, 1]) {
            context.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: bounds.width, y: 0), options: [])
        }
        context.restoreGState()
    }
}

/// 面板背后的环境光。几团大面积柔光缓慢漂移、呼吸，像光映在背景上，不沿面板描边。
final class MemoAura: UIView {
    private struct Glow {
        let layer = CAGradientLayer()
        let color: UIColor
        let place: CGPoint
        let size: CGSize
        let drift: CGFloat
        let period: Double
    }
    private let glows = [
        Glow(color: UIColor(red: 0.27, green: 0.55, blue: 1.00, alpha: 1), place: CGPoint(x: 0.24, y: 0.62), size: CGSize(width: 0.92, height: 1.00), drift: 26, period: 9.4),
        Glow(color: UIColor(red: 0.72, green: 0.34, blue: 0.96, alpha: 1), place: CGPoint(x: 0.74, y: 0.66), size: CGSize(width: 0.86, height: 0.96), drift: -30, period: 11.2),
        Glow(color: UIColor(red: 0.10, green: 0.78, blue: 0.70, alpha: 1), place: CGPoint(x: 0.46, y: 0.80), size: CGSize(width: 0.80, height: 0.72), drift: 22, period: 8.3),
        Glow(color: UIColor(red: 1.00, green: 0.54, blue: 0.40, alpha: 1), place: CGPoint(x: 0.58, y: 0.40), size: CGSize(width: 0.62, height: 0.62), drift: -18, period: 10.1)
    ]

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        for glow in glows {
            glow.layer.type = .radial
            glow.layer.startPoint = CGPoint(x: 0.5, y: 0.5)
            glow.layer.endPoint = CGPoint(x: 1, y: 1)
            glow.layer.colors = [0.50, 0.26, 0.08, 0].map { glow.color.withAlphaComponent($0).cgColor }
            glow.layer.locations = [0, 0.36, 0.68, 1]
            layer.addSublayer(glow.layer)
        }
        for name in [UIAccessibility.reduceMotionStatusDidChangeNotification, UIApplication.willEnterForegroundNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(animate), name: name, object: nil)
        }
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() { super.didMoveToWindow(); animate() }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        // 首次排版直接就位，否则光会从左上角飘过来。
        CATransaction.setDisableActions(UIView.inheritedAnimationDuration == 0)
        for glow in glows {
            let size = CGSize(width: bounds.width * glow.size.width, height: bounds.height * glow.size.height)
            glow.layer.bounds = CGRect(origin: .zero, size: size)
            glow.layer.position = CGPoint(x: bounds.width * glow.place.x, y: bounds.height * glow.place.y)
        }
        CATransaction.commit()
    }

    /// 光比面板大一圈。面板变形途中由 reach 把它贴到轮廓此刻的范围上。
    private static func halo(_ area: CGRect) -> CGRect { area.insetBy(dx: -64, dy: -56).offsetBy(dx: 0, dy: 26) }

    func fit(_ area: CGRect) {
        let place = Self.halo(area)
        UIView.performWithoutAnimation {
            bounds.size = place.size
            center = CGPoint(x: place.midX, y: place.midY)
            layoutIfNeeded()
        }
    }

    func reach(_ area: CGRect) -> CGAffineTransform {
        let place = Self.halo(area)
        return CGAffineTransform(translationX: place.midX - center.x, y: place.midY - center.y)
            .scaledBy(x: place.width / max(1, bounds.width), y: place.height / max(1, bounds.height))
    }

    func adjustLevel(_ level: CGFloat) {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let gain = 1 + 0.16 * min(1, max(0, level))
        CATransaction.begin()
        CATransaction.setAnimationDuration(0.22)
        layer.sublayerTransform = CATransform3DMakeScale(gain, gain, 1)
        CATransaction.commit()
    }

    @objc private func animate() {
        for glow in glows {
            glow.layer.removeAllAnimations()
            guard window != nil, !UIAccessibility.isReduceMotionEnabled else { continue }
            let drift = CAKeyframeAnimation(keyPath: "transform.translation")
            drift.values = [CGSize.zero, CGSize(width: glow.drift, height: glow.drift * 0.4),
                            CGSize(width: -glow.drift * 0.7, height: glow.drift * 0.6), .zero].map { NSValue(cgSize: $0) }
            drift.calculationMode = .cubic
            drift.duration = glow.period
            drift.repeatCount = .infinity
            glow.layer.add(drift, forKey: "drift")
            let breath = CABasicAnimation(keyPath: "opacity")
            breath.fromValue = 1
            breath.toValue = 0.66
            breath.duration = glow.period / 3.4
            breath.autoreverses = true
            breath.repeatCount = .infinity
            breath.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            glow.layer.add(breath, forKey: "breath")
        }
    }
}
