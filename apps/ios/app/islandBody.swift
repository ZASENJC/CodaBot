import UIKit

/// 面板轮廓静止时的样子。灵动岛、面板和收尾的提示都是它，只是尺寸不同。
struct IslandForm: Equatable {
    var frame: CGRect
    var radius: CGFloat
    /// 内容和环境光显露多少，0 到 1。
    var content: CGFloat = 1
    var glow: CGFloat = 1
}

/// 从灵动岛里漫开、又被岛吸回去的一团墨。始终只有一个轮廓，内容也按它裁切，不会漏到外面。
/// 宽和高各有弹簧，快慢错开；下沿、两侧和圆角的起伏由速度带出，停下来自然归位。
/// 内容、光和背景不另做动画，每一帧都由轮廓此刻的样子算出，看上去始终是一整块。
/// 轨迹一次算好，在同一次提交里交给系统逐帧播放，打开麦克风占住主线程时也不掉帧、不脱节。
@MainActor
final class IslandBody: NSObject, CAAnimationDelegate {
    struct Motion {
        let width: (response: CGFloat, damping: CGFloat)
        let height: (response: CGFloat, damping: CGFloat)
        /// 起步时额外的速度，宽和高各一份。
        var kick = CGSize.zero
        /// 途中有多像水滴。面板里还有内容时要收敛些，否则圆角会切到边上的按钮。
        var melt: CGFloat = 1

        /// 从岛里漫开。先向两侧铺开，再向下淌，各自略微越过再回来。
        static let bloom = Motion(width: (0.52, 0.72), height: (0.62, 0.68), kick: CGSize(width: 260, height: 90))
        /// 内容变多、展开或收拢。
        static let settle = Motion(width: (0.46, 0.80), height: (0.46, 0.80), melt: 0.2)
        /// 收拢到岛的两侧。
        static let gather = Motion(width: (0.46, 0.80), height: (0.46, 0.80))
        /// 被岛吸回。底边先收，不回弹。
        static let absorb = Motion(width: (0.44, 1), height: (0.40, 1))
        /// 吸完后岛轻轻鼓一下。
        static let gulp = Motion(width: (0.26, 0.62), height: (0.26, 0.62), kick: CGSize(width: 300, height: 110))
    }

    /// 阻尼弹簧的解析解，任何时刻都能取到位置和速度，中途改目标时动作仍然连续。
    private struct Spring {
        let goal: CGFloat
        private let gap: CGFloat, push: CGFloat, decay: CGFloat, swing: CGFloat

        init(_ from: CGFloat, _ goal: CGFloat, speed: CGFloat = 0, _ feel: (response: CGFloat, damping: CGFloat)) {
            self.goal = goal
            let pace = 2 * .pi / feel.response, ratio = min(1, feel.damping)
            decay = pace * ratio
            swing = pace * (1 - ratio * ratio).squareRoot()
            gap = from - goal
            push = swing > 0 ? (speed + decay * gap) / swing : speed + decay * gap
        }

        func at(_ time: CGFloat) -> (value: CGFloat, speed: CGFloat) {
            let fade = exp(-decay * time)
            guard swing > 0 else {
                let reach = gap + push * time
                return (goal + reach * fade, (push - decay * reach) * fade)
            }
            let c = cos(swing * time), s = sin(swing * time)
            return (goal + fade * (gap * c + push * s), fade * ((push * swing - decay * gap) * c - (gap * swing + decay * push) * s))
        }
    }

    /// 轮廓在某一刻的样子。
    struct Pose {
        let frame: CGRect
        /// 下沿中间比两边低多少，下沿比上沿窄多少。
        var sag: CGFloat = 0
        var taper: CGFloat = 0
        let content: CGFloat
        let glow: CGFloat
    }

    private struct Track {
        let middle, top, width, height, radius, droop, melt, content, glow: Spring

        init(_ form: IslandForm) {
            let still: (CGFloat) -> Spring = { Spring($0, $0, (1, 1)) }
            (middle, top, width, height) = (still(form.frame.midX), still(form.frame.minY), still(form.frame.width), still(form.frame.height))
            (radius, droop, melt) = (still(form.radius), still(0), still(0.2))
            (content, glow) = (still(form.content), still(form.glow))
        }

        init(from old: Track, at time: CGFloat, to form: IslandForm, _ motion: Motion, droop pull: CGFloat?) {
            func next(_ spring: Spring, _ goal: CGFloat, _ feel: (response: CGFloat, damping: CGFloat), kick: CGFloat = 0) -> Spring {
                let now = spring.at(time)
                return Spring(now.value, goal, speed: now.speed + kick, feel)
            }
            middle = next(old.middle, form.frame.midX, motion.width)
            top = next(old.top, form.frame.minY, motion.height)
            width = next(old.width, form.frame.width, motion.width, kick: motion.kick.width)
            height = next(old.height, form.frame.height, motion.height, kick: motion.kick.height)
            radius = next(old.radius, form.radius, (motion.height.response, 1))
            droop = pull.map { Spring($0, 0, (0.42, 0.5)) } ?? next(old.droop, 0, (0.42, 0.5))
            // 中途换动作时程度也渐变，形状不会跳。
            melt = next(old.melt, motion.melt, (0.12, 1))
            // 与高度用同一条弹簧，内容露出多少始终对得上轮廓长到哪里。
            let leap = form.content > old.content.goal ? motion.kick.height / max(1, form.frame.height - old.height.goal) : 0
            content = next(old.content, form.content, motion.height, kick: leap)
            glow = next(old.glow, form.glow, motion.height, kick: form.glow > old.glow.goal ? leap : 0)
        }

        func settled(_ time: CGFloat) -> Bool {
            [middle, top, width, height, radius, droop].allSatisfy { spring in
                let now = spring.at(time)
                return abs(now.value - spring.goal) < 0.2 && abs(now.speed) < 6
            }
        }
    }

    /// 用作内容容器的蒙版。
    let mask = CAShapeLayer()
    private(set) var form = IslandForm(frame: .zero, radius: 0)
    private var track = Track(IslandForm(frame: .zero, radius: 0))
    private var began = CACurrentMediaTime()
    private var pull: CGFloat = 0
    private var turn = 0
    private var ending: (wait: Double, run: () -> Void)?
    private var followers: [(view: UIView, look: (Pose) -> (CGAffineTransform, CGFloat))] = []
    private var elapsed: CGFloat { CGFloat(CACurrentMediaTime() - began) }

    /// 让 view 跟着轮廓走。look 由轮廓此刻的样子给出它的变换和不透明度。
    func lead(_ view: UIView, _ look: @escaping (Pose) -> (CGAffineTransform, CGFloat)) { followers.append((view, look)) }

    /// 直接就位。拖动时 pull 让下沿跟着手指坠下。
    func set(_ next: IslandForm, pull: CGFloat = 0) {
        turn += 1
        ending = nil
        form = next
        track = Track(next)
        began = CACurrentMediaTime()
        self.pull = pull
        mask.removeAllAnimations()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        mask.path = Self.outline(next.frame, radius: next.radius, sag: pull)
        pose([Pose(frame: next.frame, sag: pull, content: next.content, glow: next.glow)], step: 0)
        CATransaction.commit()
    }

    /// 跟随的图层与轮廓取同样的时刻、同样的时长。
    private func pose(_ poses: [Pose], step: CGFloat) {
        for follower in followers {
            let looks = poses.map(follower.look), layer = follower.view.layer
            guard let last = looks.last else { continue }
            for key in ["bodyTurn", "bodyFade"] { layer.removeAnimation(forKey: key) }
            UIView.performWithoutAnimation { (follower.view.transform, follower.view.alpha) = last }
            guard looks.count > 1 else { continue }
            let turn = Self.frames("transform", looks.map { NSValue(caTransform3D: CATransform3DMakeAffineTransform($0.0)) }, step)
            layer.add(turn, forKey: "bodyTurn")
            layer.add(Self.frames("opacity", looks.map(\.1), step), forKey: "bodyFade")
        }
    }

    private static func frames(_ key: String, _ values: [Any], _ step: CGFloat) -> CAKeyframeAnimation {
        let frames = CAKeyframeAnimation(keyPath: key)
        frames.values = values
        frames.duration = Double(step) * Double(values.count - 1)
        frames.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        return frames
    }

    /// done 默认在停稳后调用，也可以指定开始后多久。中途改了去向就不再调用，由后来的动作收尾。
    func move(to next: IslandForm, _ motion: Motion, after wait: Double? = nil, done: (() -> Void)? = nil) {
        turn += 1
        track = Track(from: track, at: elapsed, to: next, motion, droop: pull == 0 ? nil : pull)
        pull = 0
        form = next
        began = CACurrentMediaTime()
        let step: CGFloat = 1 / 120
        var paths = [CGPath](), poses = [Pose](), time: CGFloat = 0
        repeat {
            let (path, pose) = shape(time)
            paths.append(path)
            poses.append(pose)
            time += step
        } while time < 1.4 && !track.settled(time)
        paths.append(Self.outline(next.frame, radius: next.radius))
        poses.append(Pose(frame: next.frame, content: next.content, glow: next.glow))
        let frames = Self.frames("path", paths, step)
        frames.delegate = self
        // 提交时系统可能立刻回报开始，收尾要先登记好。
        ending = done.map { (wait ?? frames.duration, $0) }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        mask.path = paths.last
        mask.add(frames, forKey: "body")
        pose(poses, step: step)
        CATransaction.commit()
        // 立刻交给系统，不等主线程忙完手上的事。一起动的都要在这之前加好，否则会晚一拍才出现。
        CATransaction.flush()
        // 退到后台时系统不回报开始，留一个兜底，面板不会卡在屏幕上。
        finish(after: (wait ?? frames.duration) + 0.6)
    }

    /// 弹窗正在收起时动画会晚一点才播，以系统真正开始的时刻为准。
    nonisolated func animationDidStart(_ animation: CAAnimation) {
        MainActor.assumeIsolated {
            // 回报可能因主线程忙而晚到，起点以系统登记的时刻为准。
            let start = mask.animation(forKey: "body")?.beginTime ?? 0
            began = start > 0 ? start : CACurrentMediaTime()
            if let ending { finish(after: max(0, ending.wait - Double(elapsed))) }
        }
    }

    private func finish(after wait: Double) {
        guard ending != nil else { return }
        let turn = turn
        DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in
            guard let self, self.turn == turn, let run = ending?.run else { return }
            ending = nil
            run()
        }
    }

    private func shape(_ time: CGFloat) -> (CGPath, Pose) {
        let width = track.width.at(time), height = track.height.at(time), top = track.top.at(time)
        let size = CGSize(width: max(4, width.value), height: max(4, height.value))
        // 往下淌和被吸回时，下沿都是圆的。
        let melt = track.melt.at(time).value, fall = top.speed + height.speed
        let sag = melt * (fall > 0 ? 22 * tanh(fall / 1100) : 12 * tanh(-fall / 1300))
        // 越快越接近水滴，慢下来才显出圆角。
        let rush = min(1, max(abs(width.speed), abs(height.speed) * 1.3) / 1500)
        // 大面板不圆成一个球，四角的按钮才不会被切掉。
        let radius = track.radius.at(time).value, round = min(72, size.width / 2, size.height / 2)
        let frame = CGRect(x: track.middle.at(time).value - size.width / 2, y: top.value, width: size.width, height: size.height)
        let droop = sag + track.droop.at(time).value, taper = melt * 0.30 * tanh(max(0, -height.speed) / 1500)
        let path = Self.outline(frame, radius: radius + (round - radius) * rush * 0.85 * melt, sag: droop,
                                swell: melt * 9 * tanh(width.speed / 2600), taper: taper)
        return (path, Pose(frame: frame, sag: droop, taper: taper, content: track.content.at(time).value, glow: track.glow.at(time).value))
    }

    /// 每一帧的点数相同，系统才能在两帧之间插值。
    private static func outline(_ frame: CGRect, radius: CGFloat, sag: CGFloat = 0, swell: CGFloat = 0, taper: CGFloat = 0) -> CGPath {
        let half = min(frame.width, frame.height) / 2
        // 胶囊用正圆，越像面板越接近系统的连续圆角。
        let ease = 1 - min(1, radius / max(1, half)), power = 2 / (2 + 0.6 * ease), corner = min(half, radius * (1 + 0.24 * ease))
        let arcs = 22, sides = 14
        var points = [CGPoint]()
        func edge(_ from: CGPoint, _ to: CGPoint) {
            for index in 0..<sides {
                let ratio = CGFloat(index) / CGFloat(sides)
                points.append(CGPoint(x: from.x + (to.x - from.x) * ratio, y: from.y + (to.y - from.y) * ratio))
            }
        }
        func turn(_ center: CGPoint, _ start: CGFloat) {
            for index in 0..<arcs {
                let angle = start + CGFloat(index) / CGFloat(arcs) * .pi / 2, c = cos(angle), s = sin(angle)
                points.append(CGPoint(x: center.x + corner * (c < 0 ? -1 : 1) * pow(abs(c), power),
                                      y: center.y + corner * (s < 0 ? -1 : 1) * pow(abs(s), power)))
            }
        }
        let (left, right, top, bottom) = (frame.minX, frame.maxX, frame.minY, frame.maxY)
        edge(CGPoint(x: left + corner, y: top), CGPoint(x: right - corner, y: top))
        turn(CGPoint(x: right - corner, y: top + corner), -.pi / 2)
        edge(CGPoint(x: right, y: top + corner), CGPoint(x: right, y: bottom - corner))
        turn(CGPoint(x: right - corner, y: bottom - corner), 0)
        edge(CGPoint(x: right - corner, y: bottom), CGPoint(x: left + corner, y: bottom))
        turn(CGPoint(x: left + corner, y: bottom - corner), .pi / 2)
        edge(CGPoint(x: left, y: bottom - corner), CGPoint(x: left, y: top + corner))
        turn(CGPoint(x: left + corner, y: top + corner), .pi)
        let path = CGMutablePath()
        path.addLines(between: points.map { point in
            let u = (point.x - frame.midX) / max(1, frame.width / 2), v = (point.y - top) / max(1, frame.height)
            let droop = cos(u * .pi / 2)
            return CGPoint(x: frame.midX + (point.x - frame.midX) * (1 - taper * v * v) + u * swell * sin(v * .pi),
                           y: point.y + sag * droop * droop * v * v)
        })
        path.closeSubpath()
        return path
    }
}
