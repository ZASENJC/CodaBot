import PDFKit
import UIKit

/// 备忘详情。原声在最上面，正文直接可改，图片排在正文之后。
final class MemoReader: UIViewController, UITextViewDelegate {
    private weak var home: LifePage?
    private var entry: LifeEntry
    private var saved: String
    private var saving = false
    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let field = UITextView()
    private let clip = ClipPlayer()
    private var file: URL?
    private lazy var talk = LifeDiscuss(on: self) { [weak self] in
        guard let self else { throw CancellationError() }
        try await store()
        return (field.text.trimmed, file)
    }
    /// 没有图片时留出整片可点的书写区。
    private lazy var room = field.heightAnchor.constraint(greaterThanOrEqualToConstant: 220)

    init(_ entry: LifeEntry, home: LifePage?) {
        self.entry = entry
        self.home = home
        saved = entry.body ?? entry.title
        super.init(nibName: nil, bundle: nil)
        navigationItem.title = Life.moment(entry.at)
    }
    required init?(coder: NSCoder) { nil }
    deinit { if let file { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) } }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        scroll.alwaysBounceVertical = true
        scroll.keyboardDismissMode = .interactive
        scroll.topEdgeEffect.style = .soft
        stack.axis = .vertical
        stack.spacing = 14
        for part in [scroll, stack] { part.translatesAutoresizingMaskIntoConstraints = false }
        view.addSubview(scroll)
        scroll.addSubview(stack)
        field.text = saved
        field.font = .preferredFont(forTextStyle: .body)
        field.adjustsFontForContentSizeCategory = true
        field.isScrollEnabled = false
        field.backgroundColor = .clear
        field.textContainerInset = .zero
        field.textContainer.lineFragmentPadding = 0
        field.delegate = self
        field.accessibilityLabel = "正文"
        field.isEditable = entry.conflict != true
        let guide = scroll.contentLayoutGuide, room = room
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.topAnchor), scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            stack.topAnchor.constraint(equalTo: guide.topAnchor, constant: 12), stack.bottomAnchor.constraint(equalTo: guide.bottomAnchor, constant: -40),
            stack.leadingAnchor.constraint(equalTo: view.readableContentGuide.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: view.readableContentGuide.trailingAnchor),
            room
        ])
        clip.isHidden = true
        stack.addArrangedSubview(clip)
        stack.addArrangedSubview(field)
        updateActions()
        loadAsset()
        scroll.contentInset.bottom = 64
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        // 返回时自动存下改动。没存成的文字留给本人复制，不静默丢弃。
        guard isMovingFromParent || navigationController?.isBeingDismissed == true, changed, !saving else { return }
        let text = field.text ?? "", home = home, entry = revised(text)
        Task { @MainActor [weak self] in
            do {
                try await home?.commit(LifeCommand(action: "save", items: [entry]))
                // 右划到一半又取消时页面还在，取回新修订才能继续改。
                self?.refresh()
            }
            catch {
                guard let page = home?.navigationController?.topViewController ?? home else { return }
                page.confirm("备忘没有存上", error.localizedDescription, button: "复制文字") { UIPasteboard.general.string = text }
            }
        }
    }

    private var changed: Bool { field.text.trimmed != saved.trimmed && !field.text.trimmed.isEmpty }

    private func revised(_ text: String) -> LifeEntry {
        var next = entry
        next.body = text.trimmed
        next.title = text.trimmed.split(whereSeparator: \.isNewline).first.map { String($0.prefix(100)) } ?? entry.title
        return next
    }

    private func updateActions() {
        // 打字时让出位置，键盘上方只留正文。
        talk.isHidden = field.isFirstResponder
        guard !field.isFirstResponder else {
            navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: touchAction { [weak self] _ in self?.save() })
            return
        }
        let pinned = entry.pinned == true
        let menu = UIMenu(children: [
            touchAction(title: pinned ? "取消置顶" : "置顶", image: icon(pinned ? "pin.slash" : "pin")) { [weak self] _ in
                guard let self else { return }
                entry.pinned = !pinned
                save(force: true)
            },
            touchAction(title: "编辑信息", image: icon("slider.horizontal.3")) { [weak self] _ in
                guard let self else { return }
                home?.edit(changed ? revised(field.text) : entry)
            },
            touchAction(title: entry.done == true ? "取消归档" : "归档", image: icon(entry.done == true ? "tray.and.arrow.up" : "archivebox")) { [weak self] _ in
                self?.archive()
            },
            touchAction(title: "删除", image: icon("trash"), attributes: .destructive) { [weak self] _ in
                guard let self else { return }
                home?.remove(entry) { [weak self] in
                    guard let self else { return }
                    saved = field.text
                    navigationController?.popViewController(animated: true)
                }
            }
        ])
        let more = UIBarButtonItem(image: icon("ellipsis"), menu: menu)
        more.accessibilityLabel = "更多"
        navigationItem.rightBarButtonItems = [more, buttonItem("square.and.arrow.up", "分享") { [weak self] in self?.share() }]
    }

    private func save(force: Bool = false) {
        field.resignFirstResponder()
        performTask { [self] in
            defer { updateActions() }
            try await store(force: force)
        }
    }

    /// 存下改动并取回新修订。没有改动时直接返回。
    private func store(force: Bool = false) async throws {
        guard changed || force else { return }
        guard !saving else { throw ServiceError("正在保存，请稍候") }
        saving = true
        defer { saving = false }
        let text = field.text ?? ""
        try await home?.commit(LifeCommand(action: "save", items: [revised(text)]))
        saved = text
        guard let id = entry.id else { return }
        let result = try await Life.run(LifeCommand(action: "list", query: id))
        if let latest = result.items.first(where: { $0.id == id }) { entry = latest }
    }

    /// 先把没存的文字单独存好再归档，之后撤销归档时文字还在。
    private func archive() {
        performTask { [self] in
            try await store()
            try await home?.file(entry)
            navigationController?.popViewController(animated: true)
        }
    }

    /// 在别处改过后取回新修订。正在改的文字保留，保存时由宿主核对版本。
    func refresh() {
        guard let id = entry.id, !saving else { return }
        Task { [weak self] in
            guard let latest = try? await Life.run(LifeCommand(action: "list", query: id)).items.first(where: { $0.id == id }),
                  let self, !saving else { return }
            let body = latest.body ?? latest.title
            // 正文也在别处变了而这里又有未存的文字时，保留旧修订，保存时会提示版本冲突。
            guard !changed || body == saved || body.trimmed == field.text.trimmed else { return }
            if !changed { field.text = body }
            entry = latest
            saved = body
            updateActions()
        }
    }

    private func share() {
        var items: [Any] = [field.text ?? ""]
        if let file { items.append(file) }
        let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
        sheet.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItems?.last
        present(sheet, animated: true)
    }

    private func loadAsset() {
        guard let asset = entry.asset, let id = entry.id else { return }
        // 原件读完才能带进对话，否则只剩一句文字。
        talk.isEnabled = false
        performTask { [weak self] in
            let data = try await Life.attachment(id)
            let folder = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            let url = folder.appendingPathComponent(asset.name)
            try data.write(to: url, options: [.atomic, .completeFileProtection])
            guard let self else { try? FileManager.default.removeItem(at: folder); return }
            file = url
            talk.isEnabled = true
            if asset.mime.hasPrefix("audio/") {
                try clip.load(url)
                clip.isHidden = false
                return
            }
            let images = await Task.detached(priority: .userInitiated) { () -> [UIImage] in
                if asset.mime == "application/pdf", let document = PDFDocument(data: data) {
                    // 收纳进来的长文档只展开开头几页，点开看全部。
                    return (0..<min(12, document.pageCount)).compactMap { index in
                        guard let page = document.page(at: index) else { return nil }
                        let size = page.bounds(for: .cropBox).size, width: CGFloat = 1100
                        return page.thumbnail(of: CGSize(width: width, height: width * size.height / max(1, size.width)).bounded(6_000_000), for: .cropBox)
                    }
                }
                return UIImage(data: data).flatMap { $0.preparingThumbnail(of: $0.size.bounded(6_000_000)) }.map { [$0] } ?? []
            }.value.map(Self.opening)
            room.constant = images.isEmpty ? 220 : 28
            for (index, image) in images.enumerated() {
                let view = UIImageView(image: image)
                view.contentMode = .scaleAspectFill
                view.clipsToBounds = true
                view.layer.cornerRadius = 18
                view.layer.cornerCurve = .continuous
                view.isUserInteractionEnabled = true
                view.isAccessibilityElement = true
                view.accessibilityLabel = "图片 \(index + 1)"
                view.accessibilityTraits = [.image, .button]
                view.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(openAsset)))
                view.heightAnchor.constraint(equalTo: view.widthAnchor, multiplier: image.size.height / max(1, image.size.width)).isActive = true
                stack.addArrangedSubview(view)
            }
        }
    }

    /// 长截图只露出开头一段，点开看全图。
    private nonisolated static func opening(_ image: UIImage) -> UIImage {
        guard let pixels = image.cgImage, CGFloat(pixels.height) > CGFloat(pixels.width) * 1.25 else { return image }
        let part = pixels.cropping(to: CGRect(x: 0, y: 0, width: pixels.width, height: Int(CGFloat(pixels.width) * 1.25)))
        return part.map { UIImage(cgImage: $0) } ?? image
    }

    @objc private func openAsset() {
        guard let file, let name = entry.asset?.name else { return }
        performTask { [weak self] in
            let page = try await Preview.make(try Data(contentsOf: file), name: name)
            self?.present(page, animated: true)
        }
    }

    func textViewDidBeginEditing(_ textView: UITextView) { updateActions() }
    func textViewDidEndEditing(_ textView: UITextView) { updateActions() }
}
