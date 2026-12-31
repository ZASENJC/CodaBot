import PDFKit
import UIKit

/// 扫描件阅读页。PDF 带文字层，可以直接选取和查找，菜单里有复制全文和导出表格。
final class ScanReader: UIViewController {
    private weak var home: LifePage?
    private var entry: LifeEntry
    private let pdf = PDFView()
    private var file: URL? { didSet { talk.isEnabled = file != nil } }
    private lazy var talk = LifeDiscuss(on: self) { [weak self] in ("", self?.file) }

    init(_ entry: LifeEntry, home: LifePage?) {
        self.entry = entry
        self.home = home
        super.init(nibName: nil, bundle: nil)
        title = entry.title
    }
    required init?(coder: NSCoder) { nil }
    deinit { if let file { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) } }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        pdf.backgroundColor = .clear
        pdf.autoScales = true
        pdf.pageShadowsEnabled = false
        pdf.pageBreakMargins = UIEdgeInsets(top: 8, left: 12, bottom: 8, right: 12)
        pdf.isFindInteractionEnabled = true
        pdf.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(pdf)
        NSLayoutConstraint.activate([
            pdf.leadingAnchor.constraint(equalTo: view.leadingAnchor), pdf.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            pdf.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor), pdf.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        ])
        let more = UIBarButtonItem(image: icon("ellipsis"), menu: UIMenu(children: [
            UIMenu(options: .displayInline, children: [
                touchAction(title: "在文中查找", image: icon("magnifyingglass")) { [weak self] _ in
                    self?.pdf.findInteraction.presentFindNavigator(showingReplace: false)
                },
                touchAction(title: "复制全文", image: icon("doc.on.doc")) { [weak self] _ in self?.copyText() },
                touchAction(title: "导出表格", image: icon("tablecells")) { [weak self] _ in self?.exportTable() }
            ]),
            touchAction(title: "编辑信息", image: icon("slider.horizontal.3")) { [weak self] _ in
                guard let self else { return }
                home?.edit(entry)
            },
            touchAction(title: entry.done == true ? "取消归档" : "归档", image: icon(entry.done == true ? "tray.and.arrow.up" : "archivebox")) { [weak self] _ in
                self?.archive()
            },
            touchAction(title: "删除", image: icon("trash"), attributes: .destructive) { [weak self] _ in
                guard let self else { return }
                home?.remove(entry) { [weak self] in self?.navigationController?.popViewController(animated: true) }
            }
        ]))
        more.accessibilityLabel = "更多"
        navigationItem.rightBarButtonItems = [more, buttonItem("square.and.arrow.up", "分享 PDF") { [weak self] in self?.share() }]
        talk.isEnabled = false
        load()
    }

    private func archive() {
        performTask { [self] in
            try await home?.file(entry)
            navigationController?.popViewController(animated: true)
        }
    }

    private func load() {
        guard let id = entry.id else { return }
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        spinner.center = CGPoint(x: view.bounds.midX, y: view.bounds.midY)
        spinner.autoresizingMask = [.flexibleTopMargin, .flexibleBottomMargin, .flexibleLeftMargin, .flexibleRightMargin]
        view.addSubview(spinner)
        performTask { [weak self] in
            defer { spinner.removeFromSuperview() }
            let data = try await Life.attachment(id)
            guard let document = PDFDocument(data: data) else { throw ServiceError("这份扫描件打不开") }
            guard let self else { return }
            pdf.document = document
            // 首次排版后 PDFView 会停在偏下的位置，回到第一页页首。
            pdf.layoutDocumentView()
            DispatchQueue.main.async { [weak self] in
                guard let scroll = self?.pdf.subviews.lazy.compactMap({ $0 as? UIScrollView }).first else { return }
                scroll.contentOffset = CGPoint(x: scroll.contentOffset.x, y: -scroll.adjustedContentInset.top)
                // 滚到底时最后一页能让开右下角的按钮。
                scroll.contentInset.bottom += 64
            }
            let folder = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            let url = folder.appendingPathComponent(entry.asset?.name ?? "扫描件.pdf")
            try data.write(to: url, options: [.atomic, .completeFileProtection])
            file = url
        }
    }

    /// 在别处改过名称等信息后取回新修订，否则再次编辑或删除会报版本冲突。
    func refresh() {
        guard let id = entry.id else { return }
        Task { [weak self] in
            guard let latest = try? await Life.run(LifeCommand(action: "list", query: id)).items.first(where: { $0.id == id }), let self else { return }
            entry = latest
            title = latest.title
        }
    }

    private func share() {
        guard let file else { return }
        let sheet = UIActivityViewController(activityItems: [file], applicationActivities: nil)
        sheet.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItems?.last
        present(sheet, animated: true)
    }

    private func copyText() {
        // 正文按记录上限截断过时，从 PDF 的文字层取全文。
        let cut = (entry.body?.utf8.count ?? 0) >= Life.textLimit - 4
        let body = entry.body?.trimmed.nilIfEmpty, layer = pdf.document?.string?.trimmed.nilIfEmpty
        guard let text = cut ? layer ?? body : body ?? layer else {
            LifeToast.show("没有认出文字", in: view)
            return
        }
        UIPasteboard.general.string = text
        LifeToast.show("已复制全文", in: view)
    }

    private func exportTable() {
        performTask { [weak self] in
            // 识别到表格时，正文里的单元格以制表符分隔，只取这些行。
            let text = self?.entry.body ?? "", rows = text.split(whereSeparator: \.isNewline).filter { $0.contains("\t") }
            let result = try await Life.run(LifeCommand(action: "table", text: rows.isEmpty ? text : rows.joined(separator: "\n")))
            guard let bytes = result.file.flatMap({ Data(base64Encoded: $0) }) else { throw ServiceError("没有认出表格") }
            let preview = try await Preview.make(bytes, name: (self?.entry.title ?? "表格") + ".csv")
            self?.present(preview, animated: true)
        }
    }
}
