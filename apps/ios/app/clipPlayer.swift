import Accelerate
import AVFoundation
import UIKit

/// 原声播放条：播放键、波形进度和时长。备忘录输入面板与详情页共用，播放完回到开头。
final class ClipPlayer: UIView, AVAudioPlayerDelegate {
    private let button = UIButton(configuration: .plain())
    private let bars = ClipBars()
    private let time = UILabel()
    private var player: AVAudioPlayer?
    private var progress: Task<Void, Never>?
    private var reading: Task<Void, Never>?

    init() {
        super.init(frame: .zero)
        button.configuration?.image = icon("play.fill")
        button.configuration?.contentInsets = .zero
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 16, weight: .semibold)
        button.accessibilityLabel = "播放原声"
        button.addAction(touchAction { [weak self] _ in self?.toggle() }, for: .touchUpInside)
        time.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedDigitSystemFont(ofSize: 13, weight: .medium))
        time.adjustsFontForContentSizeCategory = true
        time.textColor = .secondaryLabel
        time.setContentCompressionResistancePriority(.required, for: .horizontal)
        time.setContentHuggingPriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [button, bars, time])
        row.alignment = .center
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 4),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            row.topAnchor.constraint(equalTo: topAnchor), row.bottomAnchor.constraint(equalTo: bottomAnchor),
            button.widthAnchor.constraint(equalToConstant: 44), button.heightAnchor.constraint(equalToConstant: 44),
            bars.heightAnchor.constraint(equalToConstant: 26)
        ])
        backgroundColor = .tertiarySystemFill
        layer.cornerRadius = 22
        layer.cornerCurve = .continuous
        NotificationCenter.default.addObserver(self, selector: #selector(stop), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    func load(_ url: URL) throws {
        stop()
        let next = try AVAudioPlayer(contentsOf: url)
        next.delegate = self
        player = next
        show(next.duration)
        accessibilityLabel = "原声"
        reading?.cancel()
        reading = Task { [weak self] in
            let levels = await Self.levels(url)
            guard !Task.isCancelled else { return }
            self?.bars.levels = levels
        }
    }

    /// 把整段声音压成固定数量的音量柱，只用于显示。
    private static func levels(_ url: URL) async -> [CGFloat] {
        await Task.detached(priority: .utility) {
            guard let file = try? AVAudioFile(forReading: url), file.length > 0 else { return [] }
            let count = 44, size = AVAudioFrameCount(max(1, file.length / Int64(count)))
            guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: size) else { return [] }
            var values: [CGFloat] = []
            while values.count < count, file.framePosition < file.length, (try? file.read(into: buffer, frameCount: size)) != nil,
                  buffer.frameLength > 0, let samples = buffer.floatChannelData?.pointee {
                var rms: Float = 0
                vDSP_rmsqv(samples, 1, &rms, vDSP_Length(buffer.frameLength))
                values.append(min(1, max(0.08, CGFloat((20 * log10(max(0.00001, rms)) + 52) / 44))))
            }
            return values
        }.value
    }

    private func show(_ seconds: TimeInterval) {
        let value = max(0, Int(seconds.rounded()))
        time.text = String(format: "%d:%02d", value / 60, value % 60)
        time.accessibilityLabel = "\(value / 60) 分 \(value % 60) 秒"
    }

    private func toggle() {
        guard let player else { return }
        if player.isPlaying { stop(); return }
        do {
            try AVAudioSession.sharedInstance().setCategory(.playback)
            try AVAudioSession.sharedInstance().setActive(true)
        } catch { return }
        guard player.play() else { return }
        button.configuration?.image = icon("stop.fill")
        button.accessibilityLabel = "停止播放"
        progress = Task { [weak self] in
            while !Task.isCancelled {
                guard let self, let player = self.player, player.isPlaying else { return }
                bars.progress = CGFloat(player.currentTime / max(0.01, player.duration))
                show(player.currentTime)
                try? await Task.sleep(for: .milliseconds(60))
            }
        }
    }

    @objc func stop() {
        let played = progress != nil
        progress?.cancel()
        progress = nil
        guard let player else { return }
        if played {
            player.stop()
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
        player.currentTime = 0
        bars.progress = 0
        button.configuration?.image = icon("play.fill")
        button.accessibilityLabel = "播放原声"
        show(player.duration)
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor [weak self] in self?.stop() }
    }

    override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil { stop() }
    }
}

private final class ClipBars: UIView {
    var levels: [CGFloat] = [] { didSet { setNeedsDisplay() } }
    var progress: CGFloat = 0 { didSet { setNeedsDisplay() } }

    init() {
        super.init(frame: .zero)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isAccessibilityElement = false
    }
    required init?(coder: NSCoder) { nil }

    override func draw(_ rect: CGRect) {
        guard !levels.isEmpty else { return }
        let step = bounds.width / CGFloat(levels.count), width = min(3, step * 0.56)
        for (index, level) in levels.enumerated() {
            let played = CGFloat(index) < progress * CGFloat(levels.count)
            (played ? UIColor.label : UIColor.label.withAlphaComponent(0.28)).setFill()
            let height = max(width, bounds.height * level)
            UIBezierPath(roundedRect: CGRect(x: step * CGFloat(index) + (step - width) / 2, y: bounds.midY - height / 2, width: width, height: height),
                         cornerRadius: width / 2).fill()
        }
    }
}
