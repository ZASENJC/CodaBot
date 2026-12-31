import CoreText
import PDFKit
import UIKit

/// 把图片逐页排成 PDF。带识别结果时叠一层隐形文字，任何阅读器里都能搜索和选取。
enum PagedPDF {
    /// 坐标以页面左上为原点，范围 0 到 1。
    struct Line { let text: String; let box: CGRect }
    struct Page {
        let image: Data
        var lines: [Line] = []
    }
    /// A4 在 72 点每英寸下的短边和长边。
    private static let paper = CGSize(width: 595, height: 842)

    nonisolated static func make(_ pages: [Page]) throws -> Data {
        var failed = false
        let renderer = UIGraphicsPDFRenderer(bounds: CGRect(origin: .zero, size: paper))
        let data = renderer.pdfData { context in
            for page in pages {
                autoreleasepool {
                    guard let image = compact(page.image), image.size.width > 0 else { failed = true; return }
                    let ratio = image.size.height / image.size.width
                    // PDF 单页边长上限约 14400，超长图整体缩小页面，像素不变。
                    let width = min(ratio >= 1 ? paper.width : paper.height, 14_000 / ratio)
                    let bounds = CGRect(x: 0, y: 0, width: width, height: (width * ratio).rounded())
                    context.beginPage(withBounds: bounds, pageInfo: [:])
                    image.draw(in: bounds)
                    lay(page.lines, in: bounds, context.cgContext)
                }
            }
        }
        guard !failed, !data.isEmpty else { throw ServiceError("生成 PDF 失败，请换一张图片再试") }
        return data
    }

    /// 超过上限时逐级压缩画面，文字层不受影响。
    nonisolated static func fit(_ pages: [Page], limit: Int) throws -> Data {
        let data = try make(pages)
        if data.count <= limit { return data }
        for (scale, quality) in [(0.7, 0.6), (0.5, 0.5), (0.36, 0.42)] as [(CGFloat, CGFloat)] {
            let small = pages.map { page in
                autoreleasepool {
                    let image = UIImage(data: page.image)
                    let jpeg = image.flatMap { $0.preparingThumbnail(of: $0.size.bounded(budget($0.size) * scale)) }?.jpegData(compressionQuality: quality)
                    return Page(image: jpeg ?? page.image, lines: page.lines)
                }
            }
            let data = try make(small)
            if data.count <= limit { return data }
        }
        throw ServiceError("扫描件超过 16 MB，请分成两份保存")
    }

    nonisolated static func cover(_ data: Data, width: CGFloat) -> UIImage? {
        guard let page = PDFDocument(data: data)?.page(at: 0) else { return nil }
        let size = page.bounds(for: .cropBox).size
        guard size.width > 0 else { return nil }
        return page.thumbnail(of: CGSize(width: width, height: width * size.height / size.width), for: .cropBox)
    }

    /// PDF 直接内嵌 JPEG。其他格式先转换，否则会按无损数据写入，文件大出十几倍。
    private nonisolated static func compact(_ data: Data) -> UIImage? {
        guard let image = UIImage(data: data) else { return nil }
        if data.starts(with: [0xff, 0xd8, 0xff]), image.size.width * image.size.height <= budget(image.size) { return image }
        let small = image.preparingThumbnail(of: image.size.bounded(budget(image.size))) ?? image
        return small.jpegData(compressionQuality: 0.82).flatMap(UIImage.init(data:))
    }

    /// 每页的像素预算。普通页约合 A4 每英寸 240 点，长截图放宽，保证横向仍能看清。
    nonisolated static func budget(_ size: CGSize) -> CGFloat {
        max(size.width, size.height) > min(size.width, size.height) * 2.5 ? 14_000_000 : 5_600_000
    }

    private nonisolated static func lay(_ lines: [Line], in bounds: CGRect, _ context: CGContext) {
        guard !lines.isEmpty else { return }
        context.saveGState()
        context.setTextDrawingMode(.invisible)
        context.textMatrix = .identity
        context.translateBy(x: 0, y: bounds.height)
        context.scaleBy(x: 1, y: -1)
        for line in lines {
            let height = line.box.height * bounds.height
            let text = CTLineCreateWithAttributedString(NSAttributedString(string: line.text, attributes: [
                .font: UIFont.systemFont(ofSize: max(1, height * 0.8))
            ]))
            let width = CTLineGetTypographicBounds(text, nil, nil, nil)
            guard width > 0 else { continue }
            context.saveGState()
            context.translateBy(x: line.box.minX * bounds.width, y: (1 - line.box.maxY) * bounds.height + height * 0.2)
            context.scaleBy(x: line.box.width * bounds.width / width, y: 1)
            context.textPosition = .zero
            CTLineDraw(text, context)
            context.restoreGState()
        }
        context.restoreGState()
    }
}
