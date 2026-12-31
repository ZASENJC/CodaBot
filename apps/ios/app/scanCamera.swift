import AVFoundation
import AVKit
import CoreImage.CIFilterBuiltins
import UIKit
import Vision

/// 文档取景。实时框出纸张，只在本人按快门时拍摄，连着拍完再一起整理。
final class ScanCamera: UIViewController {
    private let room: Int
    private let done: ([ScanInput]) -> Void
    private let album: () -> Void
    private let lens = ScanLens()
    /// 取景区与照片比例相同，看到多少就拍到多少。iPad 横放时换成横向。
    private let stage = UIView()
    private lazy var tall = stage.heightAnchor.constraint(equalTo: stage.widthAnchor, multiplier: 4 / 3)
    private lazy var wide = stage.heightAnchor.constraint(equalTo: stage.widthAnchor, multiplier: 3 / 4)
    private let outline = ScanOutline()
    private let shutter = ScanShutter()
    private let photos = UIButton(configuration: .filled())
    private let stack = UIImageView()
    private let count = lifeLabel(.caption1, .black, weight: .semibold)
    private let finish = UIButton(configuration: .filled())
    private let torch = UIButton(configuration: .filled())
    private let notice = lifeLabel(.subheadline, weight: .medium)
    private var shots: [Data] = [] { didSet { refresh() } }
    private var shooting = false

    init(room: Int, album: @escaping () -> Void, done: @escaping ([ScanInput]) -> Void) {
        self.room = room
        self.album = album
        self.done = done
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
        overrideUserInterfaceStyle = .dark
    }
    required init?(coder: NSCoder) { nil }

    static var available: Bool { ScanLens.device != nil }
    override var supportedInterfaceOrientations: UIInterfaceOrientationMask { traitCollection.userInterfaceIdiom == .phone ? .portrait : .all }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        stage.clipsToBounds = true
        stage.layer.cornerRadius = 20
        stage.layer.cornerCurve = .continuous
        lens.preview.videoGravity = .resizeAspectFill
        stage.layer.addSublayer(lens.preview)
        stage.addSubview(outline)
        stage.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(focus)))
        let close = Self.round("xmark", "关闭")
        close.addAction(touchAction { [weak self] _ in self?.leave() }, for: .touchUpInside)
        for (button, symbol, label) in [(torch, "bolt.slash.fill", "补光"), (photos, "photo.on.rectangle", "从照片选")] { Self.dress(button, symbol, label) }
        torch.addAction(touchAction(.selection) { [weak self] _ in self?.toggleTorch() }, for: .touchUpInside)
        photos.addAction(touchAction { [weak self] _ in
            guard let self else { return }
            dismiss(animated: true) { [album] in album() }
        }, for: .touchUpInside)
        shutter.accessibilityLabel = "拍摄"
        shutter.addAction(UIAction { [weak self] _ in self?.shoot() }, for: .touchUpInside)
        finish.configuration?.title = "完成"
        finish.configuration?.cornerStyle = .capsule
        finish.configuration?.baseBackgroundColor = .white
        finish.configuration?.baseForegroundColor = .black
        finish.configuration?.contentInsets = .init(top: 11, leading: 18, bottom: 11, trailing: 18)
        finish.addAction(touchAction { [weak self] _ in self?.complete() }, for: .touchUpInside)
        stack.contentMode = .scaleAspectFill
        stack.clipsToBounds = true
        stack.layer.cornerRadius = 9
        stack.layer.cornerCurve = .continuous
        stack.isAccessibilityElement = true
        count.backgroundColor = .white
        count.textAlignment = .center
        count.layer.cornerRadius = 10
        count.clipsToBounds = true
        count.isAccessibilityElement = false
        notice.textAlignment = .center
        notice.numberOfLines = 0
        for part in [stage, close, torch, photos, stack, count, shutter, finish, notice] {
            part.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(part)
        }
        let safe = view.safeAreaLayoutGuide, bar = UILayoutGuide(), middle = UILayoutGuide()
        for guide in [bar, middle] { view.addLayoutGuide(guide) }
        let fill = stage.widthAnchor.constraint(equalTo: view.widthAnchor)
        fill.priority = .defaultHigh
        NSLayoutConstraint.activate([
            close.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 16), close.topAnchor.constraint(equalTo: safe.topAnchor, constant: 4),
            torch.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -16), torch.topAnchor.constraint(equalTo: close.topAnchor),
            middle.topAnchor.constraint(equalTo: close.bottomAnchor, constant: 10), middle.bottomAnchor.constraint(equalTo: bar.topAnchor, constant: -10),
            stage.centerXAnchor.constraint(equalTo: view.centerXAnchor), stage.centerYAnchor.constraint(equalTo: middle.centerYAnchor),
            fill,
            stage.widthAnchor.constraint(lessThanOrEqualTo: view.widthAnchor), stage.heightAnchor.constraint(lessThanOrEqualTo: middle.heightAnchor),
            bar.leadingAnchor.constraint(equalTo: safe.leadingAnchor), bar.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            bar.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -10), bar.heightAnchor.constraint(equalToConstant: 104),
            shutter.centerXAnchor.constraint(equalTo: bar.centerXAnchor), shutter.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
            shutter.widthAnchor.constraint(equalToConstant: 78), shutter.heightAnchor.constraint(equalToConstant: 78),
            photos.leadingAnchor.constraint(equalTo: bar.leadingAnchor, constant: 28), photos.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
            stack.centerXAnchor.constraint(equalTo: photos.centerXAnchor), stack.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
            stack.widthAnchor.constraint(equalToConstant: 54), stack.heightAnchor.constraint(equalToConstant: 72),
            count.centerXAnchor.constraint(equalTo: stack.trailingAnchor), count.centerYAnchor.constraint(equalTo: stack.topAnchor),
            count.heightAnchor.constraint(equalToConstant: 20), count.widthAnchor.constraint(greaterThanOrEqualToConstant: 20),
            finish.trailingAnchor.constraint(equalTo: bar.trailingAnchor, constant: -20), finish.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
            notice.centerXAnchor.constraint(equalTo: stage.centerXAnchor), notice.centerYAnchor.constraint(equalTo: stage.centerYAnchor),
            notice.widthAnchor.constraint(lessThanOrEqualTo: stage.widthAnchor, constant: -48)
        ])
        // 音量键和相机控制键也能当快门。
        view.addInteraction(AVCaptureEventInteraction { [weak self] event in
            if event.phase == .ended { self?.shoot() }
        })
        lens.found = { [weak self] quad in self?.outline.aim(quad) }
        lens.paused = { [weak self] reason in
            self?.notice.text = reason
            self?.shutter.isEnabled = reason == nil
        }
        refresh()
        open()
    }

    private static func round(_ symbol: String, _ label: String) -> UIButton {
        let button = UIButton(configuration: .filled())
        dress(button, symbol, label)
        return button
    }

    private static func dress(_ button: UIButton, _ symbol: String, _ label: String) {
        button.configuration?.image = icon(symbol)
        button.configuration?.cornerStyle = .capsule
        button.configuration?.baseBackgroundColor = UIColor.white.withAlphaComponent(0.15)
        button.configuration?.baseForegroundColor = .white
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 17, weight: .semibold)
        button.accessibilityLabel = label
        button.widthAnchor.constraint(equalToConstant: 46).isActive = true
        button.heightAnchor.constraint(equalToConstant: 46).isActive = true
    }

    private func open() {
        shutter.isEnabled = false
        Task { [weak self, lens] in
            guard await AVCaptureDevice.requestAccess(for: .video) else {
                self?.notice.text = "请在系统设置中允许使用相机，也可以从照片选"
                return
            }
            do {
                try await lens.start()
                self?.shutter.isEnabled = true
                self?.torch.isHidden = !lens.lights
                self?.view.setNeedsLayout()
            } catch { self?.notice.text = error.localizedDescription }
        }
    }

    private var facing: UIInterfaceOrientation { view.window?.windowScene?.effectiveGeometry.interfaceOrientation ?? .portrait }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        let flat = facing.isLandscape
        guard (flat ? wide : tall).isActive == false else { return }
        (flat ? tall : wide).isActive = false
        (flat ? wide : tall).isActive = true
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        lens.preview.frame = stage.bounds
        CATransaction.commit()
        outline.frame = stage.bounds
        lens.turn(facing)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        lens.stop()
    }

    private func refresh() {
        guard isViewLoaded else { return }
        let empty = shots.isEmpty
        photos.isHidden = !empty
        for part in [stack, count, finish] { part.isHidden = empty }
        count.text = " \(shots.count) "
        stack.accessibilityLabel = "已拍 \(shots.count) 页"
    }

    @objc private func focus(_ gesture: UITapGestureRecognizer) {
        let point = gesture.location(in: stage)
        lens.focus(point)
        outline.ring(at: point)
        TouchFeedback.play(.tap)
    }

    private func toggleTorch() {
        let on = lens.toggleTorch()
        torch.configuration?.image = icon(on ? "bolt.fill" : "bolt.slash.fill")
        torch.accessibilityValue = on ? "已打开" : "已关闭"
    }

    private func shoot() {
        guard !shooting, shutter.isEnabled, presentedViewController == nil else { return }
        guard shots.count < room else { showError(ServiceError("每份最多 \(ScanStudio.pageLimit) 页")); return }
        shooting = true
        TouchFeedback.play(.press, from: self)
        let quad = outline.quad
        // 眨一下眼，表示这一下拍到了。
        let blink = CABasicAnimation(keyPath: "opacity")
        blink.fromValue = 0.1
        blink.duration = 0.32
        lens.preview.add(blink, forKey: "blink")
        performTask { [self] in
            defer { shooting = false }
            let data = try await lens.shoot()
            shots.append(data)
            let small = await Self.thumb(data, quad)
            stack.image = small
            stack.transform = CGAffineTransform(translationX: 90, y: -150).scaledBy(x: 3, y: 3)
            stack.alpha = 0.3
            UIView.animate(springDuration: 0.5, bounce: 0.18) { self.stack.transform = .identity; self.stack.alpha = 1 }
            UIAccessibility.post(notification: .announcement, argument: "已拍 \(shots.count) 页")
        }
    }

    /// 左下角的小图按框选拉正，一眼看出拍到的是哪张纸。
    private static func thumb(_ data: Data, _ quad: ScanQuad?) async -> UIImage? {
        await Task.detached(priority: .userInitiated) {
            guard let source = CGImageSourceCreateWithData(data as CFData, nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: 900
                  ] as CFDictionary) else { return nil }
            guard let quad else { return UIImage(cgImage: image) }
            let input = CIImage(cgImage: image), size = input.extent.size, flat = CIFilter.perspectiveCorrection()
            func pixel(_ point: CGPoint) -> CGPoint { CGPoint(x: point.x * size.width, y: (1 - point.y) * size.height) }
            flat.inputImage = input
            (flat.topLeft, flat.topRight) = (pixel(quad.topLeft), pixel(quad.topRight))
            (flat.bottomRight, flat.bottomLeft) = (pixel(quad.bottomRight), pixel(quad.bottomLeft))
            guard let output = flat.outputImage, let result = CIContext().createCGImage(output, from: output.extent) else { return UIImage(cgImage: image) }
            return UIImage(cgImage: result)
        }.value
    }

    private func leave() {
        guard !shots.isEmpty else { dismiss(animated: true); return }
        confirm("丢弃已拍的 \(shots.count) 页？", button: "丢弃", destructive: true) { [weak self] in self?.dismiss(animated: true) }
    }

    private func complete() {
        guard !shooting else { return }
        let inputs = shots.map { data in
            ScanInput(detect: true) { try await Task.detached(priority: .userInitiated) { try ScanStudio.normalize(data) }.value }
        }
        dismiss(animated: true) { [done] in done(inputs) }
    }
}

/// 相机本身。启停和配置都在自己的队列上，不占主线程。
private final class ScanLens: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, AVCapturePhotoCaptureDelegate, @unchecked Sendable {
    let preview = AVCaptureVideoPreviewLayer()
    @MainActor var found: ((ScanQuad?) -> Void)?
    /// 相机被别的应用或分屏占用时给出原因，恢复时为空。
    @MainActor var paused: ((String?) -> Void)?
    private let session = AVCaptureSession()
    private let photo = AVCapturePhotoOutput()
    private let video = AVCaptureVideoDataOutput()
    private let queue = DispatchQueue(label: "scanCamera")
    private let frames = DispatchQueue(label: "scanFrames")
    private var camera: AVCaptureDevice?
    private var looking = false
    private var lastLook = Date.distantPast
    private var waiting: CheckedContinuation<Data, Error>?

    /// 优先用多镜头组合，贴近小票时系统会自动换到微距镜头。
    static var device: AVCaptureDevice? {
        AVCaptureDevice.DiscoverySession(deviceTypes: [.builtInTripleCamera, .builtInDualWideCamera, .builtInWideAngleCamera],
                                         mediaType: .video, position: .back).devices.first
    }
    var lights: Bool { camera?.hasTorch == true }

    func start() async throws {
        try await withCheckedThrowingContinuation { (resume: CheckedContinuation<Void, Error>) in
            queue.async { [self] in
                do {
                    if camera == nil { try configure() }
                    session.startRunning()
                    resume.resume()
                } catch { resume.resume(throwing: error) }
            }
        }
    }

    func stop() { queue.async { [self] in session.stopRunning() } }

    private func configure() throws {
        guard let device = Self.device else { throw ServiceError("这台设备没有可用的相机") }
        let input = try AVCaptureDeviceInput(device: device)
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        session.sessionPreset = .photo
        video.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange]
        video.alwaysDiscardsLateVideoFrames = true
        video.setSampleBufferDelegate(self, queue: frames)
        guard session.canAddInput(input) else { throw ServiceError("相机正被占用，请稍后再试") }
        session.addInput(input)
        for output in [photo, video] as [AVCaptureOutput] {
            guard session.canAddOutput(output) else { throw ServiceError("相机正被占用，请稍后再试") }
            session.addOutput(output)
        }
        // 纸张约占画面大半，一千两百万像素已够印刷小字。
        if let size = device.activeFormat.supportedMaxPhotoDimensions.filter({ $0.width >= 4000 }).min(by: { $0.width < $1.width }) {
            photo.maxPhotoDimensions = size
        }
        photo.maxPhotoQualityPrioritization = .quality
        try device.lockForConfiguration()
        // 组合镜头从超广角起算，回到平常的一倍。
        if let factor = device.virtualDeviceSwitchOverVideoZoomFactors.first { device.videoZoomFactor = CGFloat(truncating: factor) }
        if device.isFocusModeSupported(.continuousAutoFocus) { device.focusMode = .continuousAutoFocus }
        if device.isExposureModeSupported(.continuousAutoExposure) { device.exposureMode = .continuousAutoExposure }
        device.isSubjectAreaChangeMonitoringEnabled = true
        device.unlockForConfiguration()
        camera = device
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(moved), name: AVCaptureDevice.subjectAreaDidChangeNotification, object: device)
        center.addObserver(self, selector: #selector(interrupted), name: AVCaptureSession.wasInterruptedNotification, object: session)
        center.addObserver(self, selector: #selector(resumed), name: AVCaptureSession.interruptionEndedNotification, object: session)
        DispatchQueue.main.async { [self] in preview.session = session }
    }

    @MainActor
    func turn(_ orientation: UIInterfaceOrientation) {
        let angle: CGFloat = [.landscapeRight: 0, .landscapeLeft: 180, .portraitUpsideDown: 270][orientation] ?? 90
        if let link = preview.connection, link.isVideoRotationAngleSupported(angle) { link.videoRotationAngle = angle }
        queue.async { [self] in
            for output in [photo, video] as [AVCaptureOutput] {
                if let link = output.connection(with: .video), link.videoRotationAngle != angle, link.isVideoRotationAngleSupported(angle) { link.videoRotationAngle = angle }
            }
        }
    }

    @MainActor
    func focus(_ point: CGPoint) {
        let place = preview.captureDevicePointConverted(fromLayerPoint: point)
        queue.async { [self] in
            guard let camera, (try? camera.lockForConfiguration()) != nil else { return }
            if camera.isFocusPointOfInterestSupported { camera.focusPointOfInterest = place; camera.focusMode = .autoFocus }
            if camera.isExposurePointOfInterestSupported { camera.exposurePointOfInterest = place; camera.exposureMode = .continuousAutoExposure }
            camera.unlockForConfiguration()
        }
    }

    /// 换了一页或移动了手机，重新自动对焦。
    @objc private func moved() {
        queue.async { [self] in
            guard let camera, camera.isFocusModeSupported(.continuousAutoFocus), (try? camera.lockForConfiguration()) != nil else { return }
            camera.focusMode = .continuousAutoFocus
            camera.unlockForConfiguration()
        }
    }

    @objc private func interrupted(_ note: Notification) {
        let code = (note.userInfo?[AVCaptureSessionInterruptionReasonKey] as? Int).flatMap(AVCaptureSession.InterruptionReason.init)
        let reason = code == .videoDeviceNotAvailableWithMultipleForegroundApps ? "分屏时不能使用相机，请全屏打开" : "相机暂时被占用"
        Task { @MainActor [self] in paused?(reason) }
    }

    @objc private func resumed() { Task { @MainActor [self] in paused?(nil) } }

    func toggleTorch() -> Bool {
        guard let camera, camera.hasTorch, (try? camera.lockForConfiguration()) != nil else { return false }
        defer { camera.unlockForConfiguration() }
        let on = camera.torchMode != .on
        if on { try? camera.setTorchModeOn(level: 0.5) } else { camera.torchMode = .off }
        return on
    }

    func shoot() async throws -> Data {
        try await withCheckedThrowingContinuation { resume in
            queue.async { [self] in
                guard waiting == nil, session.isRunning else { resume.resume(throwing: ServiceError("相机还没有准备好")); return }
                waiting = resume
                let settings = AVCapturePhotoSettings()
                settings.maxPhotoDimensions = photo.maxPhotoDimensions
                settings.photoQualityPrioritization = .balanced
                photo.capturePhoto(with: settings, delegate: self)
            }
        }
    }

    func photoOutput(_ output: AVCapturePhotoOutput, didFinishProcessingPhoto shot: AVCapturePhoto, error: Error?) {
        let result: Result<Data, Error> = shot.fileDataRepresentation().map(Result.success) ?? .failure(error ?? ServiceError("没有拍好，请再拍一次"))
        queue.async { [self] in
            waiting?.resume(with: result)
            waiting = nil
        }
    }

    /// 没有等到照片就结束时也要有交代，否则快门会一直按不动。
    func photoOutput(_ output: AVCapturePhotoOutput, didFinishCaptureFor settings: AVCaptureResolvedPhotoSettings, error: Error?) {
        guard let error else { return }
        queue.async { [self] in
            waiting?.resume(throwing: error)
            waiting = nil
        }
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput buffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        // 每秒看十几次就跟得上手，上一次没看完就跳过。
        guard !looking, Date().timeIntervalSince(lastLook) > 0.06, let image = CMSampleBufferGetImageBuffer(buffer) else { return }
        looking = true
        lastLook = Date()
        nonisolated(unsafe) let pixels = image
        Task { [self] in
            let quad = await ScanStudio.spot(pixels)
            await MainActor.run { found?(quad) }
            frames.async { [self] in looking = false }
        }
    }
}

extension ScanStudio {
    /// 取景时在一帧画面里找纸张，只求快，拍下后再仔细定四角。
    static func spot(_ frame: CVPixelBuffer) async -> ScanQuad? {
        guard let paper = try? await DetectDocumentSegmentationRequest().perform(on: frame), paper.confidence > 0.5 else { return nil }
        func flip(_ point: NormalizedPoint) -> CGPoint { CGPoint(x: min(1, max(0, point.x)), y: min(1, max(0, 1 - point.y))) }
        let quad = ScanQuad(topLeft: flip(paper.topLeft), topRight: flip(paper.topRight), bottomRight: flip(paper.bottomRight), bottomLeft: flip(paper.bottomLeft))
        return quad.convex && quad.area > 0.05 ? quad : nil
    }
}

/// 跟着纸张走的框。识别每秒十几次，中间由显示刷新补成连续移动，偶尔漏认一两次不闪。
private final class ScanOutline: UIView {
    private(set) var quad: ScanQuad?
    private var shown: ScanQuad?
    private var missed = Date.distantPast
    private let shade = CAShapeLayer()
    private let edge = CAShapeLayer()
    private let target = CAShapeLayer()
    private var link: CADisplayLink?

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        let blue = UIColor.codaBlue.resolvedColor(with: UITraitCollection(userInterfaceStyle: .dark))
        shade.fillColor = UIColor.black.withAlphaComponent(0.28).cgColor
        shade.fillRule = .evenOdd
        edge.fillColor = blue.withAlphaComponent(0.16).cgColor
        edge.strokeColor = blue.cgColor
        edge.lineWidth = 3
        edge.lineJoin = .round
        target.fillColor = nil
        target.strokeColor = UIColor.white.cgColor
        target.lineWidth = 1.5
        target.opacity = 0
        for part in [shade, edge, target] { layer.addSublayer(part) }
        for part in [shade, edge] { part.opacity = 0 }
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        link?.invalidate()
        link = nil
        guard window != nil else { return }
        let next = CADisplayLink(target: self, selector: #selector(tick))
        next.add(to: .main, forMode: .common)
        link = next
    }

    func aim(_ next: ScanQuad?) {
        if let next {
            if quad == nil { shown = next }
            quad = next
            missed = .distantFuture
        } else if missed == .distantFuture { missed = Date() }
    }

    @objc private func tick(_ link: CADisplayLink) {
        // 半秒都没认到才算离开画面。
        if quad != nil, Date().timeIntervalSince(missed) > 0.5 { quad = nil }
        let visible: Float = quad == nil ? 0 : 1
        if edge.opacity != visible { for part in [shade, edge] { part.opacity = visible } }
        guard let quad, var now = shown else { return }
        let ratio = CGFloat(1 - exp(-(link.targetTimestamp - link.timestamp) * 16))
        now.corners = zip(now.corners, quad.corners).map { CGPoint(x: $0.x + ($1.x - $0.x) * ratio, y: $0.y + ($1.y - $0.y) * ratio) }
        shown = now
        let path = CGMutablePath()
        path.addLines(between: now.corners.map { CGPoint(x: $0.x * bounds.width, y: $0.y * bounds.height) })
        path.closeSubpath()
        let outside = CGMutablePath()
        outside.addRect(bounds)
        outside.addPath(path)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        edge.path = path
        shade.path = outside
        CATransaction.commit()
    }

    /// 点按对焦的提示圈。
    func ring(at point: CGPoint) {
        target.path = UIBezierPath(roundedRect: CGRect(x: point.x - 34, y: point.y - 34, width: 68, height: 68), cornerRadius: 34).cgPath
        let fade = CAKeyframeAnimation(keyPath: "opacity")
        fade.values = [0, 1, 1, 0]
        fade.keyTimes = [0, 0.15, 0.7, 1]
        fade.duration = 0.9
        target.add(fade, forKey: "ring")
    }
}

/// 快门。外圈不动，里面的圆按下时缩一点。
private final class ScanShutter: UIControl {
    private let core = UIView()

    init() {
        super.init(frame: .zero)
        layer.borderColor = UIColor.white.cgColor
        layer.borderWidth = 4
        core.backgroundColor = .white
        core.isUserInteractionEnabled = false
        addSubview(core)
        isAccessibilityElement = true
        accessibilityTraits = .button
    }
    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        layer.cornerRadius = bounds.width / 2
        let size = bounds.width - 16
        core.bounds = CGRect(x: 0, y: 0, width: size, height: size)
        core.center = CGPoint(x: bounds.midX, y: bounds.midY)
        core.layer.cornerRadius = size / 2
    }

    override var isEnabled: Bool { didSet { alpha = isEnabled ? 1 : 0.4 } }
    override var isHighlighted: Bool {
        didSet {
            UIView.animate(springDuration: 0.25, bounce: 0.2, options: [.allowUserInteraction, .beginFromCurrentState]) {
                self.core.transform = self.isHighlighted ? CGAffineTransform(scaleX: 0.86, y: 0.86) : .identity
            }
        }
    }
}
