import UIKit
import UniformTypeIdentifiers

final class LifeShare: UIViewController {
    private var started = false

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !started else { return }
        started = true
        let progress = UIActivityIndicatorView(style: .large)
        progress.center = view.center
        progress.autoresizingMask = [.flexibleWidth, .flexibleHeight, .flexibleTopMargin, .flexibleBottomMargin]
        view.addSubview(progress)
        progress.startAnimating()
        Task { [weak self] in
            guard let self else { return }
            do {
                guard let inputs = extensionContext?.inputItems as? [NSExtensionItem],
                      let provider = inputs.flatMap({ $0.attachments ?? [] }).first else {
                    throw CocoaError(.fileReadUnknown)
                }
                let token = try LifeQueue.begin()
                try await receive(provider, token: token)
                extensionContext?.completeRequest(returningItems: nil)
            } catch {
                progress.stopAnimating()
                let alert = UIAlertController(title: "无法收纳到生活", message: "请共享一张图片、一份 PDF、链接或文字。文件最大 16 MB。", preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "关闭", style: .cancel) { [weak context = self.extensionContext] _ in
                    context?.cancelRequest(withError: error)
                })
                present(alert, animated: true)
            }
        }
    }

    private func receive(_ provider: NSItemProvider, token: Data) async throws {
        if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier),
           !provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            let url: URL = try await withCheckedThrowingContinuation { resume in
                provider.loadObject(ofClass: NSURL.self) { value, _ in
                    guard let value = value as? URL, ["http","https"].contains(value.scheme?.lowercased() ?? "") else {
                        resume.resume(throwing: CocoaError(.fileReadUnsupportedScheme))
                        return
                    }
                    resume.resume(returning: value)
                }
            }
            try LifeQueue.enqueue(token, text: url.absoluteString, upload: nil)
            return
        }
        guard let type = [UTType.image, .pdf, .plainText].first(where: { provider.hasItemConformingToTypeIdentifier($0.identifier) })
        else { throw CocoaError(.fileReadUnknown) }
        let data: Data = try await withCheckedThrowingContinuation { resume in
            let identifier = provider.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: type) == true } ?? type.identifier
            provider.loadDataRepresentation(forTypeIdentifier: identifier) { data, _ in
                guard let data, !data.isEmpty, data.count <= 16 * 1024 * 1024 else {
                    resume.resume(throwing: CocoaError(.fileReadTooLarge))
                    return
                }
                resume.resume(returning: data)
            }
        }
        if type == .plainText {
            guard let text = String(data: data, encoding: .utf8), data.count <= 65536 else { throw CocoaError(.fileReadTooLarge) }
            try LifeQueue.enqueue(token, text: text, upload: nil)
        } else {
            let upload = type == .image ? try LifeQueue.image(data) : LifeUpload(name: "文档.pdf", content: data.base64EncodedString())
            try LifeQueue.enqueue(token, text: nil, upload: upload)
        }
    }
}
