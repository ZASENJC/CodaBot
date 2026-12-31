import UIKit

/// 手动调整纸张四角。拖动时左上角放大显示手指下方的位置，不被手指挡住。
final class ScanCrop: UIViewController {
    private let source: Data
    private let done: (ScanQuad?) -> Void
    private var quad: ScanQuad
    private var image: UIImage?
    private let photo = UIImageView()
    private let shade = CAShapeLayer()
    private let edge = CAShapeLayer()
    private let handles = (0..<4).map { _ in CropHandle() }
    private let loupe = CropLoupe()

    init(_ source: Data, quad: ScanQuad?, done: @escaping (ScanQuad?) -> Void) {
        self.source = source
        self.quad = quad ?? ScanQuad()
        self.done = done
        super.init(nibName: nil, bundle: nil)
        title = "裁边"
        isModalInPresentation = true
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        // 导航栏和工具栏一起用深色，按钮才看得清。
        (navigationController ?? self).overrideUserInterfaceStyle = .dark
        view.backgroundColor = .black
        navigationItem.leftBarButtonItem = buttonItem("xmark", "取消") { [weak self] in self?.dismiss(animated: true) }
        navigationItem.rightBarButtonItem = buttonItem("checkmark", "完成") { [weak self] in self?.finish() }
        navigationItem.rightBarButtonItem?.style = .prominent
        photo.contentMode = .scaleAspectFit
        view.addSubview(photo)
        shade.fillColor = UIColor.black.withAlphaComponent(0.5).cgColor
        shade.fillRule = .evenOdd
        edge.fillColor = nil
        edge.strokeColor = UIColor.codaBlue.resolvedColor(with: UITraitCollection(userInterfaceStyle: .dark)).cgColor
        edge.lineWidth = 2
        edge.lineJoin = .round
        view.layer.addSublayer(shade)
        view.layer.addSublayer(edge)
        for (index, handle) in handles.enumerated() {
            handle.accessibilityLabel = ["左上角", "右上角", "右下角", "左下角"][index]
            let pan = UIPanGestureRecognizer(target: self, action: #selector(dragged))
            handle.addGestureRecognizer(pan)
            handle.tag = index
            view.addSubview(handle)
        }
        loupe.isHidden = true
        view.addSubview(loupe)
        toolbarItems = [
            .flexibleSpace(),
            UIBarButtonItem(primaryAction: touchAction(title: "自动找边") { [weak self] _ in self?.detect() }), .fixedSpace(12),
            UIBarButtonItem(primaryAction: touchAction(title: "整张图") { [weak self] _ in self?.set(ScanQuad()) }),
            .flexibleSpace()
        ]
        navigationController?.isToolbarHidden = false
        Task { [weak self, source] in
            let image = await Task.detached(priority: .userInitiated) { UIImage(data: source).flatMap { $0.preparingThumbnail(of: $0.size.bounded(2_800_000)) } }.value
            guard let self else { return }
            self.image = image
            photo.image = image
            loupe.image = image
            view.setNeedsLayout()
        }
    }

    private var area: CGRect {
        guard let size = image?.size, size.width > 0 else { return .zero }
        let safe = view.bounds.inset(by: view.safeAreaInsets).insetBy(dx: 26, dy: 22)
        let ratio = min(safe.width / size.width, safe.height / size.height)
        let fit = CGSize(width: size.width * ratio, height: size.height * ratio)
        return CGRect(x: safe.midX - fit.width / 2, y: safe.midY - fit.height / 2, width: fit.width, height: fit.height)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        photo.frame = area
        draw()
    }

    private func draw() {
        let area = area, hidden = area.isEmpty
        handles.forEach { $0.isHidden = hidden }
        guard !hidden else { return }
        let points = quad.corners.map { CGPoint(x: area.minX + $0.x * area.width, y: area.minY + $0.y * area.height) }
        let path = UIBezierPath()
        for (index, point) in points.enumerated() { if index == 0 { path.move(to: point) } else { path.addLine(to: point) } }
        path.close()
        let outside = UIBezierPath(rect: area)
        outside.append(path)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        edge.path = path.cgPath
        shade.path = outside.cgPath
        CATransaction.commit()
        for (handle, point) in zip(handles, points) { handle.center = point }
    }

    private func set(_ next: ScanQuad) {
        quad = next
        draw()
    }

    @objc private func dragged(_ gesture: UIPanGestureRecognizer) {
        guard let handle = gesture.view, area.width > 0 else { return }
        let shift = gesture.translation(in: view)
        gesture.setTranslation(.zero, in: view)
        var next = quad.corners
        next[handle.tag].x = min(1, max(0, next[handle.tag].x + shift.x / area.width))
        next[handle.tag].y = min(1, max(0, next[handle.tag].y + shift.y / area.height))
        var candidate = quad
        candidate.corners = next
        // 四角交叉时无法拉正，停在原处。
        if candidate.convex { set(candidate) }
        let corner = quad.corners[handle.tag]
        loupe.isHidden = [.ended, .cancelled, .failed].contains(gesture.state)
        loupe.focus = corner
        let left = view.bounds.inset(by: view.safeAreaInsets)
        loupe.center = CGPoint(x: corner.x < 0.5 && corner.y < 0.4 ? left.maxX - 70 : left.minX + 70, y: left.minY + 70)
        if gesture.state == .began { TouchFeedback.play(.tap) }
    }

    private func detect() {
        Task { [weak self, source] in
            let found = await ScanStudio.detect(source)
            guard let self else { return }
            if let found { set(found) } else { LifeToast.show("没有找到纸张边缘，请拖动四角", in: view) }
        }
    }

    private func finish() {
        let whole = quad == ScanQuad()
        dismiss(animated: true) { [done, quad] in done(whole ? nil : quad) }
    }
}

private final class CropHandle: UIView {
    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 48, height: 48))
        let dot = UIView(frame: CGRect(x: 13, y: 13, width: 22, height: 22))
        dot.backgroundColor = .white
        dot.layer.cornerRadius = 11
        dot.isUserInteractionEnabled = false
        addSubview(dot)
        isAccessibilityElement = true
        accessibilityTraits = .allowsDirectInteraction
    }
    required init?(coder: NSCoder) { nil }
}

/// 三倍放大镜，中心十字对准正在拖动的角。
private final class CropLoupe: UIView {
    var image: UIImage? { didSet { picture.contents = image?.cgImage } }
    var focus = CGPoint.zero { didSet { aim() } }
    private let picture = CALayer()
    private let cross = CAShapeLayer()

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 112, height: 112))
        isUserInteractionEnabled = false
        clipsToBounds = true
        backgroundColor = .black
        layer.cornerRadius = 56
        layer.borderColor = UIColor.white.withAlphaComponent(0.85).cgColor
        layer.borderWidth = 2
        layer.addSublayer(picture)
        let path = UIBezierPath()
        path.move(to: CGPoint(x: 56, y: 44)); path.addLine(to: CGPoint(x: 56, y: 68))
        path.move(to: CGPoint(x: 44, y: 56)); path.addLine(to: CGPoint(x: 68, y: 56))
        cross.path = path.cgPath
        cross.strokeColor = UIColor.codaBlue.cgColor
        cross.lineWidth = 1.5
        layer.addSublayer(cross)
    }
    required init?(coder: NSCoder) { nil }

    private func aim() {
        guard let size = image?.size, size.width > 0 else { return }
        let ratio = 900 / max(size.width, size.height)
        let scaled = CGSize(width: size.width * ratio, height: size.height * ratio)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        picture.frame = CGRect(x: 56 - focus.x * scaled.width, y: 56 - focus.y * scaled.height, width: scaled.width, height: scaled.height)
        CATransaction.commit()
    }
}
