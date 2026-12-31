import CoreImage.CIFilterBuiltins
import PDFKit
import UIKit
import Vision

/// 纸张四角，以图片左上为原点，范围 0 到 1。
struct ScanQuad: Equatable {
    var topLeft = CGPoint(x: 0, y: 0)
    var topRight = CGPoint(x: 1, y: 0)
    var bottomRight = CGPoint(x: 1, y: 1)
    var bottomLeft = CGPoint(x: 0, y: 1)

    var corners: [CGPoint] {
        get { [topLeft, topRight, bottomRight, bottomLeft] }
        set { (topLeft, topRight, bottomRight, bottomLeft) = (newValue[0], newValue[1], newValue[2], newValue[3]) }
    }
    var area: CGFloat {
        let p = corners
        return abs((0..<4).reduce(0) { $0 + p[$1].x * p[($1 + 1) % 4].y - p[($1 + 1) % 4].x * p[$1].y }) / 2
    }
    /// 四角向中心收一点，裁掉纸边的阴影线。
    func inset(_ ratio: CGFloat) -> ScanQuad {
        let center = CGPoint(x: corners.map(\.x).reduce(0, +) / 4, y: corners.map(\.y).reduce(0, +) / 4)
        var result = self
        result.corners = corners.map { CGPoint(x: $0.x + (center.x - $0.x) * ratio, y: $0.y + (center.y - $0.y) * ratio) }
        return result
    }
    /// 四角按顺时针依次转折才是可以拉正的形状。
    var convex: Bool {
        let p = corners
        return (0..<4).allSatisfy { i in
            let a = p[i], b = p[(i + 1) % 4], c = p[(i + 2) % 4]
            return (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x) > 0.001
        }
    }
}

enum ScanLook: String, CaseIterable {
    case clear, original, gray, ink
    var title: String {
        switch self {
        case .clear: "增强"
        case .original: "原图"
        case .gray: "灰度"
        case .ink: "黑白"
        }
    }
    var symbol: String {
        switch self {
        case .clear: "wand.and.rays"
        case .original: "photo"
        case .gray: "circle.lefthalf.filled"
        case .ink: "doc.plaintext"
        }
    }
}

struct ScanReading {
    var title: String?
    var text = ""
    var lines: [PagedPDF.Line] = []
}

/// 一页扫描件。内存里只留压缩数据和小图，二十页高清图同时解码会超出手机可用内存。
struct ScanPage {
    let id = UUID()
    /// 原图。裁边、旋转和画面随时从它重做，读取完成前为空。
    var source: Data?
    var quad: ScanQuad?
    var turns = 0
    var look: ScanLook
    var jpeg: Data?
    var preview: UIImage?
    var reading: ScanReading?
}

/// 待加入的一页。逐页读取，前一页处理时后一页可以还没载入。
struct ScanInput {
    /// 相机拍的已由系统裁好，照片需要找纸张四角。
    let detect: Bool
    let load: () async throws -> Data
}

/// 扫描件的画面处理和文字识别，全部在本机后台完成。
enum ScanStudio {
    static let pageLimit = 20
    private static let context = CIContext(options: [.cacheIntermediates: false])

    /// 统一方向并限制像素总量。A4 约合每英寸 300 点，长小票和长截图也保住宽度。
    static func normalize(_ data: Data) throws -> Data {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = info[kCGImagePropertyPixelWidth] as? CGFloat, let height = info[kCGImagePropertyPixelHeight] as? CGFloat,
              case let size = CGSize(width: width, height: height),
              case let fit = size.bounded(max(8_600_000, PagedPDF.budget(size))),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: max(fit.width, fit.height)
              ] as CFDictionary),
              let result = UIImage(cgImage: image).jpegData(compressionQuality: 0.92) else { throw ServiceError("这张图片打不开") }
        return result
    }

    static func inputs(pdf data: Data) throws -> [ScanInput] {
        guard let document = PDFDocument(data: data), !document.isLocked, document.pageCount > 0 else { throw ServiceError("这份 PDF 打不开") }
        return (0..<document.pageCount).map { index in
            ScanInput(detect: false) {
                try await Task.detached(priority: .userInitiated) {
                    guard let page = document.page(at: index) else { throw ServiceError("第 \(index + 1) 页打不开") }
                    let size = page.bounds(for: .cropBox).size, ratio = 2500 / max(1, max(size.width, size.height))
                    let image = page.thumbnail(of: CGSize(width: size.width * ratio, height: size.height * ratio), for: .cropBox)
                    guard let jpeg = image.jpegData(compressionQuality: 0.92) else { throw ServiceError("第 \(index + 1) 页打不开") }
                    return jpeg
                }.value
            }
        }
    }

    /// 找出纸张四角。纸张已占满画面或找不到时返回 nil，按整张图处理。
    static func detect(_ image: Data) async -> ScanQuad? {
        var straight = DetectRectanglesRequest()
        straight.minimumSize = 0.3
        straight.minimumAspectRatio = 0.3
        straight.minimumConfidence = 0.6
        straight.quadratureToleranceDegrees = 35
        straight.maximumObservations = 4
        let lines = straight
        async let paper = try? DetectDocumentSegmentationRequest().perform(on: image)
        async let shapes = try? lines.perform(on: image)
        var found: [any QuadrilateralProviding] = await shapes ?? []
        if let paper = await paper, paper.confidence > 0.6 { found.append(paper) }
        func flip(_ point: NormalizedPoint) -> CGPoint { CGPoint(x: min(1, max(0, point.x)), y: min(1, max(0, 1 - point.y))) }
        // 按纸张识别偶尔只圈到一角，按直线识别可能认成页内的表格框。取面积最大的合理形状，互相补救。
        return found.map { shape in
            ScanQuad(topLeft: flip(shape.topLeft), topRight: flip(shape.topRight), bottomRight: flip(shape.bottomRight), bottomLeft: flip(shape.bottomLeft))
        }.filter { $0.convex && $0.area > 0.12 && $0.area < 0.97 }.max { $0.area < $1.area }?.inset(0.008)
    }

    static func render(_ page: ScanPage) async -> (jpeg: Data, preview: UIImage)? {
        await Task.detached(priority: .userInitiated) { () -> (jpeg: Data, preview: UIImage)? in
            guard var image = page.source.flatMap({ CIImage(data: $0) }) else { return nil }
            if let quad = page.quad {
                let size = image.extent.size, straighten = CIFilter.perspectiveCorrection()
                func pixel(_ point: CGPoint) -> CGPoint { CGPoint(x: point.x * size.width, y: (1 - point.y) * size.height) }
                straighten.inputImage = image
                straighten.topLeft = pixel(quad.topLeft)
                straighten.topRight = pixel(quad.topRight)
                straighten.bottomRight = pixel(quad.bottomRight)
                straighten.bottomLeft = pixel(quad.bottomLeft)
                image = straighten.outputImage ?? image
            }
            if page.turns % 4 != 0 { image = image.oriented([.up, .right, .down, .left][page.turns % 4]) }
            image = finish(image, page.look)
            let ratio = image.extent.size.bounded(PagedPDF.budget(image.extent.size)).width / image.extent.width
            if ratio < 1 { image = image.transformed(by: CGAffineTransform(scaleX: ratio, y: ratio), highQualityDownsample: true) }
            guard let pixels = context.createCGImage(image, from: image.extent.integral),
                  let jpeg = UIImage(cgImage: pixels).jpegData(compressionQuality: page.look == .ink ? 0.5 : 0.72),
                  let shown = UIImage(data: jpeg) else { return nil }
            return (jpeg, shown.preparingThumbnail(of: shown.size.bounded(1_100_000)) ?? shown)
        }.value
    }

    /// 增强去掉阴影和底色，黑白再按整页明暗取阈值。
    private static func finish(_ image: CIImage, _ look: ScanLook) -> CIImage {
        guard look != .original else { return image }
        let clean = CIFilter.documentEnhancer()
        clean.inputImage = image
        clean.amount = look == .clear ? 1 : 2
        let result = (clean.outputImage ?? image).cropped(to: image.extent)
        guard look != .clear else { return result }
        let gray = CIFilter.colorControls()
        gray.inputImage = result
        gray.saturation = 0
        gray.contrast = 1.08
        guard look == .ink, let input = gray.outputImage else { return gray.outputImage ?? result }
        let ink = CIFilter.colorThresholdOtsu()
        ink.inputImage = input
        return ink.outputImage?.cropped(to: image.extent) ?? input
    }

    /// 段落按阅读顺序换行，表格按行列用制表符分隔，之后可直接导出成表格。
    static func read(_ jpeg: Data) async -> ScanReading {
        var request = RecognizeDocumentsRequest()
        request.textRecognitionOptions.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].map { Locale.Language(identifier: $0) }
        request.textRecognitionOptions.useLanguageCorrection = true
        guard let document = try? await request.perform(on: jpeg).first?.document else { return await plain(jpeg) }
        let lines = document.text.lines.map { line in
            PagedPDF.Line(text: line.transcript, box: line.boundingBox.verticallyFlipped().cgRect)
        }
        let grids = document.tables.map { ($0, $0.boundingRegion.boundingBox.verticallyFlipped().cgRect) }
        var blocks: [(CGFloat, String)] = grids.map { table, box in
            let rows = table.rows.map { row in
                row.map { $0.content.text.transcript.replacingOccurrences(of: "\n", with: " ") }.joined(separator: "\t")
            }
            return (box.minY, rows.joined(separator: "\n"))
        }
        for part in document.paragraphs {
            let box = part.boundingRegion.boundingBox.verticallyFlipped().cgRect
            // 表格里的文字已经按行列取出。
            if grids.contains(where: { $0.1.insetBy(dx: -0.01, dy: -0.01).contains(CGPoint(x: box.midX, y: box.midY)) }) { continue }
            blocks.append((box.minY, part.transcript))
        }
        let text = blocks.sorted { $0.0 < $1.0 }.map(\.1).joined(separator: "\n")
        return ScanReading(title: document.title?.transcript, text: text.trimmed.nilIfEmpty ?? document.text.transcript, lines: lines)
    }

    private static func plain(_ jpeg: Data) async -> ScanReading {
        var request = RecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].map { Locale.Language(identifier: $0) }
        let found = (try? await request.perform(on: jpeg)) ?? []
        let lines = found.compactMap { line in
            line.topCandidates(1).first.map { PagedPDF.Line(text: $0.string, box: line.boundingBox.verticallyFlipped().cgRect) }
        }
        return ScanReading(text: lines.map(\.text).joined(separator: "\n"), lines: lines)
    }
}
