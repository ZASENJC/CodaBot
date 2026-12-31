import UIKit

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

    /// 随声音涨落的是里面的光，整体的位置和显隐由面板轮廓控制。
    private let cloud = CALayer()

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        layer.addSublayer(cloud)
        swell(0)
        for glow in glows {
            glow.layer.type = .radial
            glow.layer.startPoint = CGPoint(x: 0.5, y: 0.5)
            glow.layer.endPoint = CGPoint(x: 1, y: 1)
            glow.layer.colors = [0.50, 0.26, 0.08, 0].map { glow.color.withAlphaComponent($0).cgColor }
            glow.layer.locations = [0, 0.36, 0.68, 1]
            cloud.addSublayer(glow.layer)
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
        cloud.bounds = CGRect(origin: .zero, size: bounds.size)
        cloud.position = CGPoint(x: bounds.midX, y: bounds.midY)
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

    /// power 是此刻声音的强弱，0 到 1，每一帧给一次。
    func swell(_ power: CGFloat) {
        let gain = UIAccessibility.isReduceMotionEnabled ? 1 : 1 + 0.2 * power
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        cloud.transform = CATransform3DMakeScale(gain, gain, 1)
        cloud.opacity = Float(0.76 + 0.24 * power)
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
