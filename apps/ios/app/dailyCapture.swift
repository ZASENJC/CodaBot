import UIKit
import VisionKit

extension LifePage: VNDocumentCameraViewControllerDelegate {
    func scanDocument() {
        guard VNDocumentCameraViewController.isSupported else {
            showError(ServiceError("当前设备不支持扫描，请选择照片或已有 PDF"))
            return
        }
        let scanner = VNDocumentCameraViewController()
        scanner.delegate = self
        present(scanner, animated: true)
    }

    func documentCameraViewControllerDidCancel(_ controller: VNDocumentCameraViewController) {
        controller.dismiss(animated: true)
    }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFailWithError error: Error) {
        controller.dismiss(animated: true) { [weak self] in self?.showError(error) }
    }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFinishWith scan: VNDocumentCameraScan) {
        controller.dismiss(animated: true) { [weak self] in
            self?.performTask { [weak self] in
                guard let self else { return }
                guard (1...20).contains(scan.pageCount) else { throw ServiceError("每次最多扫描 20 页") }
                var total = 0
                var pages: [LifeUpload] = []
                var lines: [String] = []
                defer { self.navigationItem.prompt = nil }
                for index in 0..<scan.pageCount {
                    try Task.checkCancellation()
                    self.navigationItem.prompt = "识别扫描件 \(index + 1)/\(scan.pageCount)"
                    let data = autoreleasepool { () -> Data in
                        let image = scan.imageOfPage(at: index)
                        let ratio = min(1.0, 2300 / max(image.size.width, image.size.height))
                        let size = CGSize(width: image.size.width * ratio, height: image.size.height * ratio)
                        let format = UIGraphicsImageRendererFormat()
                        format.scale = 1
                        format.opaque = true
                        return UIGraphicsImageRenderer(size: size, format: format).jpegData(withCompressionQuality: 0.9) { _ in
                            image.draw(in: CGRect(origin: .zero, size: size))
                        }
                    }
                    total += data.count
                    guard total <= 32 * 1024 * 1024 else { throw ServiceError("扫描件超过 32 MB，请分批扫描") }
                    let name = "扫描\(index + 1).jpg"
                    pages.append(LifeUpload(name: name, content: data.base64EncodedString()))
                    lines.append(await LifeRecognition.recognize(name, data) ?? "")
                }
                let result = try await Life.run(LifeCommand(action: "scan", text: lines.joined(separator: "\n\n"), pages: pages))
                guard let file = result.file else { throw ServiceError("无法生成扫描件") }
                let input = LifeCommand(action: "save", upload: LifeUpload(name: "扫描件.pdf", content: file))
                let review = CollectionReview(command: input, rows: result.items, conflicts: [], pending: nil)
                review.changed = { [weak self] in self?.reload() }
                self.push(review)
            }
        }
    }
}

final class LifeVoice: UIViewController {
    private let speech = SpeechInput()
    private let field = UITextView()
    private let toggle = UIButton(type: .system)
    private let write: (LifeCommand) async throws -> Void
    private var active = false
    private var current = UUID()

    init(write: @escaping (LifeCommand) async throws -> Void) {
        self.write = write
        super.init(nibName: nil, bundle: nil)
        title = "语音记录"
        navigationItem.leftBarButtonItem = buttonItem("xmark", "取消") { [weak self] in
            guard let self else { return }
            if field.text.isEmpty { dismiss(animated: true) }
            else { confirm("丢弃未保存的语音文字？", button: "丢弃", destructive: true) { [weak self] in self?.dismiss(animated: true) } }
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationController?.isModalInPresentation = true
        view.backgroundColor = .systemBackground
        field.font = .preferredFont(forTextStyle: .body)
        field.adjustsFontForContentSizeCategory = true
        field.accessibilityLabel = "语音识别文字"
        toggle.configuration = .tinted()
        toggle.setTitle("开始录音", for: .normal)
        toggle.addAction(touchAction { [weak self] _ in self?.record() }, for: .touchUpInside)
        let keep = UIButton(primaryAction: touchAction(title: "存入语音收集箱") { [weak self] _ in self?.save(kind: "voice") })
        let sort = UIButton(primaryAction: touchAction(title: "整理为记录") { [weak self] _ in self?.save(kind: nil) })
        let stack = UIStackView(arrangedSubviews: [field, toggle, keep, sort])
        stack.axis = .vertical
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: view.layoutMarginsGuide.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: view.layoutMarginsGuide.trailingAnchor),
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            stack.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -12)
        ])
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed || navigationController?.isBeingDismissed == true { speech.cancel() }
    }

    private func stopped() {
        active = false
        field.isEditable = true
        toggle.isEnabled = true
        toggle.setTitle("继续录音", for: .normal)
    }

    private func record() {
        if active {
            speech.finish()
            toggle.isEnabled = false
            toggle.setTitle("正在识别", for: .normal)
            return
        }
        let id = UUID()
        current = id
        let prefix = field.text ?? ""
        active = true
        field.isEditable = false
        toggle.isEnabled = false
        performTask { [weak self] in
            guard let self else { return }
            do {
                try await speech.begin(level: { _ in }) { [weak self] text, final, error in
                    guard let self, self.current == id else { return }
                    if let text { self.field.text = prefix + text }
                    if final { self.stopped() }
                    if let error { self.showError(error) }
                }
                if active {
                    toggle.isEnabled = true
                    toggle.setTitle("结束录音", for: .normal)
                }
            } catch { stopped(); throw error }
        }
    }

    private func save(kind: String?) {
        guard !active, !field.text.trimmed.isEmpty else {
            showError(ServiceError(active ? "请先结束录音" : "请先录入内容"))
            return
        }
        let command = LifeCommand(action: "capture", text: field.text, kind: kind, origin: "voice")
        performTask { [self] in
            navigationController?.view.isUserInteractionEnabled = false
            defer { navigationController?.view.isUserInteractionEnabled = true }
            try await write(command)
            dismiss(animated: true)
        }
    }
}
