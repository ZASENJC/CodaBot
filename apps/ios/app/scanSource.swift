import PhotosUI
import UIKit

/// 扫描件的三种来源。相机和照片逐张找纸张四角，PDF 逐页取图。
@MainActor
final class ScanSource: NSObject {
    /// 每次使用时再取最上层页面，从列表页发起时也能正常弹出。
    private let front: () -> UIViewController?
    private let room: () -> Int
    /// 第二个参数说明哪些内容没有加入，由整理页提示，避免存出缺页的文件而不自知。
    private let receive: ([ScanInput], String?) -> Void

    init(front: @escaping () -> UIViewController?, room: @escaping () -> Int, receive: @escaping ([ScanInput], String?) -> Void) {
        self.front = front
        self.room = room
        self.receive = receive
    }

    private var host: UIViewController? { front() }
    static var camera: Bool { ScanCamera.available }

    func menu() -> UIMenu {
        var rows: [UIMenuElement] = []
        if Self.camera { rows.append(touchAction(title: "拍摄", image: icon("camera")) { [weak self] _ in self?.shoot() }) }
        rows.append(touchAction(title: "从照片选", image: icon("photo.on.rectangle")) { [weak self] _ in self?.pickPhotos() })
        rows.append(touchAction(title: "从文件选", image: icon("folder")) { [weak self] _ in self?.pickFiles() })
        return UIMenu(children: rows)
    }

    private var full: Bool {
        guard room() < 1 else { return false }
        host?.showError(ServiceError("每份最多 \(ScanStudio.pageLimit) 页"))
        return true
    }

    func shoot() {
        ScanStudio.warm()
        guard !full else { return }
        guard Self.camera else { pickPhotos(); return }
        host?.present(ScanCamera(room: room(), album: { [weak self] in self?.pickPhotos() }) { [weak self] in self?.finish($0) }, animated: true)
    }

    func pickPhotos() {
        ScanStudio.warm()
        guard !full else { return }
        var options = PHPickerConfiguration()
        options.filter = .images
        options.selection = .ordered
        options.selectionLimit = room()
        options.preferredAssetRepresentationMode = .current
        let picker = PHPickerViewController(configuration: options)
        picker.delegate = self
        host?.present(picker, animated: true)
    }

    func pickFiles() {
        ScanStudio.warm()
        guard !full else { return }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.pdf, .image], asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = self
        host?.present(picker, animated: true)
    }

    private func finish(_ inputs: [ScanInput], skipped: String? = nil) {
        guard !inputs.isEmpty else { return }
        let room = max(0, room())
        let extra = inputs.count > room ? "每份最多 \(ScanStudio.pageLimit) 页，后面 \(inputs.count - room) 页没有加入" : nil
        receive(Array(inputs.prefix(room)), [skipped, extra].compactMap { $0 }.joined(separator: "\n").nilIfEmpty)
    }
}

extension ScanSource: PHPickerViewControllerDelegate, UIDocumentPickerDelegate {
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true) { [weak self] in
            self?.finish(results.map(\.itemProvider).map { provider in
                ScanInput(detect: true) {
                    let type = provider.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: .image) == true } ?? UTType.image.identifier
                    let data: Data = try await withCheckedThrowingContinuation { resume in
                        _ = provider.loadDataRepresentation(forTypeIdentifier: type) { data, error in
                            resume.resume(with: data.map(Result.success) ?? .failure(error ?? ServiceError("照片读取失败")))
                        }
                    }
                    return try await Task.detached(priority: .userInitiated) { try ScanStudio.normalize(data) }.value
                }
            })
        }
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        host?.performTask { [weak self] in
            var inputs: [ScanInput] = []
            var failures: [String] = []
            // 一个文件有问题不影响其余文件，副本都要删掉。
            for url in urls {
                defer { try? FileManager.default.removeItem(at: url) }
                do {
                    guard let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= Attachment.byteLimit else {
                        throw ServiceError("文件超过 60 MB")
                    }
                    let data = try Data(contentsOf: url)
                    if url.pathExtension.lowercased() == "pdf" { inputs += try ScanStudio.inputs(pdf: data) }
                    else {
                        inputs.append(ScanInput(detect: true) { try await Task.detached(priority: .userInitiated) { try ScanStudio.normalize(data) }.value })
                    }
                } catch { failures.append("「\(url.lastPathComponent)」没有加入：" + error.localizedDescription) }
            }
            let skipped = failures.joined(separator: "\n").nilIfEmpty
            if inputs.isEmpty, let skipped { throw ServiceError(skipped) }
            self?.finish(inputs, skipped: skipped)
        }
    }
}

extension LifePage {
    func scanDocument() {
        if ScanSource.camera { scanner.shoot() } else { chooseScan() }
    }

    func scanMenu() -> UIMenu { scanner.menu() }

    /// 没有文档相机的设备从照片或文件导入。
    func chooseScan() {
        front.choose("扫描文档", rows: [Item("从照片选", symbol: "photo.on.rectangle", id: "photo"), Item("从文件选", symbol: "folder", id: "file")]) { [weak self] ids in
            if ids.first == "file" { self?.scanner.pickFiles() } else { self?.scanner.pickPhotos() }
        }
    }

    func openScan(_ inputs: [ScanInput], skipped: String?) {
        let editor = ScanEditor(inputs, skipped: skipped) { [weak self] command in
            guard let self else { throw CancellationError() }
            try await commit(command)
        }
        let navigation = PageNavigation(rootViewController: editor)
        navigation.modalPresentationStyle = .fullScreen
        front.present(navigation, animated: true)
    }
}
