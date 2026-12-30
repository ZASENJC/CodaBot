import UIKit
import PhotosUI
import Vision
import ImageIO
import UniformTypeIdentifiers
import CryptoKit

enum LifeRecognition {
    static func preview(_ input: LifeCommand) async throws -> LifeResult {
        var command = input
        if let file = input.upload, input.text == nil, let bytes = Data(base64Encoded: file.content) {
            command.text = await recognize(file.name, bytes)
        }
        return try await Life.run(command)
    }

    static func recognize(_ name: String, _ bytes: Data) async -> String? {
        await Task.detached(priority: .userInitiated) { () -> String? in
            if name.hasSuffix(".txt") || name.hasSuffix(".md") {
                return String(data: bytes, encoding: .utf8)
            }
            guard let observations = try? read(bytes, correction: true) else { return nil }
            return observations.compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
        }.value
    }

    private static func read(_ bytes: Data, correction: Bool) throws -> [VNRecognizedTextObservation] {
        guard let source = CGImageSourceCreateWithData(bytes as CFData, nil),
              let type = CGImageSourceGetType(source), UTType(type as String)?.conforms(to: .image) == true,
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = props[kCGImagePropertyPixelWidth] as? Int, width > 0,
              let height = props[kCGImagePropertyPixelHeight] as? Int, height > 0, width <= 32_000_000 / height
        else { throw ServiceError("请选择不超过 3200 万像素的图片") }
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]
        request.usesLanguageCorrection = correction
        let orientation = CGImagePropertyOrientation(rawValue: (props[kCGImagePropertyOrientation] as? UInt32) ?? 1) ?? .up
        try VNImageRequestHandler(data: bytes, orientation: orientation, options: [:]).perform([request])
        return request.results ?? []
    }

    static func receipt(_ bytes: Data, keepImage: Bool) async throws -> LifeCommand {
        try await Task.detached(priority: .userInitiated) {
            guard !bytes.isEmpty, bytes.count <= 16 * 1024 * 1024 else { throw ServiceError("请传入 16 MB 以内的截图") }
            let observations = try read(bytes, correction: false)
            guard observations.count <= 256 else { throw ServiceError("请只截取一笔交易") }
            func units(_ value: CGFloat) -> Int { Int((min(1, max(0, value)) * 10_000).rounded()) }
            let lines = observations.compactMap { observation -> LifeReceiptLine? in
                let candidates = observation.topCandidates(3).map {
                    LifeReceiptCandidate(text: $0.string, confidence: units(CGFloat($0.confidence)))
                }
                guard !candidates.isEmpty else { return nil }
                let box = observation.boundingBox
                let x = units(box.minX)
                let y = units(1 - box.maxY)
                return LifeReceiptLine(x: x, y: y, width: units(box.maxX) - x, height: units(1 - box.minY) - y,
                                       candidates: candidates)
            }
            let digest = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
            let upload = keepImage ? try LifeQueue.image(bytes) : nil
            return LifeCommand(action: "receipt", requestId: UUID().uuidString, upload: upload, origin: "shortcut",
                               receipt: LifeReceipt(digest: digest, lines: lines))
        }.value
    }
}

extension LifePage: PHPickerViewControllerDelegate {
    func choosePhoto() {
        var configuration = PHPickerConfiguration()
        configuration.filter = .images
        configuration.selectionLimit = 1
        configuration.preferredAssetRepresentationMode = .current
        let picker = PHPickerViewController(configuration: configuration)
        picker.delegate = self
        present(picker, animated: true)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        guard let provider = results.first?.itemProvider else { return }
        let identifier = provider.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: .image) == true } ?? UTType.image.identifier
        provider.loadDataRepresentation(forTypeIdentifier: identifier) { [weak self] data, error in
            Task { @MainActor in
                guard let self else { return }
                guard let data, data.count <= 16 * 1024 * 1024 else {
                    self.showError(error ?? ServiceError("请选择 16 MB 以内的图片"))
                    return
                }
                do {
                    let upload = try LifeQueue.image(data)
                    self.review(LifeCommand(action: "suggest", upload: upload))
                } catch { self.showError(error) }
            }
        }
    }

    func review(_ command: LifeCommand, pending: URL? = nil) {
        performTask { [weak self] in
            let preview = try await LifeRecognition.preview(command)
            guard let self else { return }
            let page = CollectionReview(command: command, rows: preview.items, conflicts: preview.conflicts, pending: pending)
            page.changed = { [weak self] in self?.reload() }
            self.push(page)
        }
    }

    func openPending(_ url: URL) {
        let menu = UIAlertController(title: "待收纳", message: nil, preferredStyle: .alert)
        menu.addAction(dialogAction(title: "打开", style: .default) { [weak self] _ in self?.loadPending(url) })
        menu.addAction(dialogAction(title: "丢弃这次分享", style: .destructive) { [weak self] _ in
            self?.confirm("丢弃这次分享？", button: "丢弃", destructive: true) { [weak self] in
                do { try LifeQueue.remove(url); self?.reload() }
                catch { self?.showError(error) }
            }
        })
        menu.addAction(dialogAction(title: "取消", style: .cancel))
        present(menu, animated: true)
    }

    private func loadPending(_ url: URL) {
        performTask { [weak self] in
            let command = try await Task.detached {
                let data = try Data(contentsOf: url)
                let command = try JSONDecoder().decode(LifeCommand.self, from: data)
                guard ["suggest", "save"].contains(command.action), command.origin == "share",
                      command.requestId == url.deletingPathExtension().lastPathComponent else {
                    throw ServiceError("分享内容无法读取")
                }
                return command
            }.value
            if command.action == "save" {
                guard let items = command.items, !items.isEmpty else { throw ServiceError("分享记录无法读取") }
                let page = CollectionReview(command: command, rows: items, conflicts: [], pending: url)
                page.changed = { [weak self] in self?.reload() }
                self?.push(page)
            } else { self?.review(command, pending: url) }
        }
    }
}

final class CollectionReview: ListPage {
    let command: LifeCommand
    let pending: URL?
    let conflicts: [String]
    var rows: [LifeEntry]
    var changed: (() -> Void)?
    private var saving = false
    private var requestId: String
    private var confirmedRows: Set<Int>

    init(command: LifeCommand, rows: [LifeEntry], conflicts: [String], pending: URL?) {
        self.command = command
        self.pending = pending
        self.conflicts = conflicts
        self.rows = rows
        self.requestId = command.requestId ?? UUID().uuidString
        self.confirmedRows = Set(command.confirmedRows ?? [])
        super.init("确认收纳")
        updateRows()
    }
    required init?(coder: NSCoder) { nil }

    private func updateRows() {
        var items = rows.enumerated().map { index, entry in
            let detail = [Life.label(entry.kind), entry.cents.map(Life.money), entry.body].compactMap { $0 }.joined(separator: " · ")
            return Item(entry.title, detail) { [weak self] in self?.edit(index) }
        }
        if let file = command.upload {
            items.append(Item(file.name, symbol: "paperclip") { [weak self] in
                self?.performTask { [weak self] in
                    guard let data = Data(base64Encoded: file.content) else { throw ServiceError("无法预览") }
                    let page = try await Preview.make(data, name: file.name)
                    self?.present(page, animated: true)
                }
            })
        }
        let warning = conflicts.isEmpty ? nil : "已有相同的附件：" + conflicts.joined(separator: "、")
        var actions = [Item("保存 \(rows.count) 条", symbol: "checkmark") { [weak self] in self?.save() }]
        if let pending {
            actions.append(Item("丢弃这次分享", symbol: "trash") { [weak self] in
                self?.confirm("丢弃这次分享？", button: "丢弃", destructive: true) { [weak self] in
                    do { try LifeQueue.remove(pending); self?.finish() }
                    catch { self?.showError(error) }
                }
            })
        }
        sections = [Section("识别结果", items, footer: warning), Section("", actions)]
    }

    private func edit(_ index: Int) {
        let editor = LifeEditor(rows[index]) { [weak self] change in
            guard let self, let item = change.items?.first else { throw CancellationError() }
            self.rows[index] = item
            if change.confirmed == true { self.confirmedRows.insert(index) }
            else { self.confirmedRows.remove(index) }
            self.updateRows()
        }
        sheet(editor)
    }

    private func save() {
        guard !saving else { return }
        saving = true
        tableView.isUserInteractionEnabled = false
        performTask { [self] in
            defer { saving = false; tableView.isUserInteractionEnabled = true }
            var save = LifeCommand(action: "save", items: rows, requestId: requestId, upload: command.upload, origin: command.origin)
            if !confirmedRows.isEmpty { save.confirmedRows = confirmedRows.sorted() }
            if let pending { try LifeQueue.confirm(save, at: pending) }
            let result = try await Life.run(save)
            LifeNotifications.refresh(request: result.items.contains { $0.alert != nil })
            if let pending { try LifeQueue.remove(pending) }
            finish()
        }
    }

    private func finish() {
        changed?()
        navigationController?.popViewController(animated: true)
    }
}
