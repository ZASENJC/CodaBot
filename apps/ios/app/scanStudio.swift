import Accelerate
import os
import PDFKit
import simd
import UIKit
import UniformTypeIdentifiers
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
              let result = CFDataCreateMutable(nil, 0),
              let target = CGImageDestinationCreateWithData(result, UTType.jpeg.identifier as CFString, 1, nil) else { throw ServiceError("这张图片打不开") }
        // 等效焦距留给拉正时算真实长宽比，位置等其他拍摄信息不带走。
        let lens = (info[kCGImagePropertyExifDictionary] as? [CFString: Any])?[kCGImagePropertyExifFocalLenIn35mmFilm]
        CGImageDestinationAddImage(target, image, [
            kCGImageDestinationLossyCompressionQuality: 0.92,
            kCGImagePropertyExifDictionary: lens.map { [kCGImagePropertyExifFocalLenIn35mmFilm: $0] } ?? [:]
        ] as CFDictionary)
        guard CGImageDestinationFinalize(target) else { throw ServiceError("这张图片打不开") }
        return result as Data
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
        func flip(_ point: NormalizedPoint) -> CGPoint { CGPoint(x: min(1, max(0, point.x)), y: min(1, max(0, 1 - point.y))) }
        func quad(_ shape: any QuadrilateralProviding) -> ScanQuad {
            ScanQuad(topLeft: flip(shape.topLeft), topRight: flip(shape.topRight), bottomRight: flip(shape.bottomRight), bottomLeft: flip(shape.bottomLeft))
        }
        // 白纸放在白桌上几乎看不出边，纸张识别很有把握时照样相信。
        var found = (await shapes ?? []).map { (quad: quad($0), sure: false) }
        if let paper = await paper, paper.confidence > 0.6 { found.append((quad(paper), paper.confidence > 0.9)) }
        found = found.filter { $0.quad.convex && $0.quad.area > 0.12 && $0.quad.area < 0.97 }
        guard !found.isEmpty, let photo = ScanPhoto(image)?.reduced(1_900_000), min(photo.size.width, photo.size.height) >= 64 else { return nil }
        // 按纸张识别偶尔只圈到一角，按直线识别可能认成页内的表格框。逐个贴边核对，边缘越实、面积越大越可信。
        return found.compactMap { ScanShape.fit($0.quad, photo, sure: $0.sure) }.max { $0.score < $1.score }?.quad
    }

    /// 识别模型首次装载要几秒，打开扫描时先装好，第一页不用等。
    static func warm() {
        Task.detached(priority: .utility) {
            guard let blank = ScanPhoto.canvas(CGSize(width: 256, height: 256))?.makeImage() else { return }
            await ScanShape.warm(blank)
        }
    }

    /// 换画面时几何不变，记住上次的判断，不必重新认字。
    private static let poses = OSAllocatedUnfairLock(initialState: [UUID: ScanPose]())

    static func render(_ page: ScanPage) async -> (jpeg: Data, preview: UIImage)? {
        await Task.detached(priority: .userInitiated) { () -> (jpeg: Data, preview: UIImage)? in
            guard let photo = page.source.flatMap({ ScanPhoto($0) }) else { return nil }
            var pose = poses.withLock { $0[page.id] }
            if pose == nil || pose?.quad != page.quad {
                let before = pose?.turns
                pose = await ScanShape.pose(photo, page.quad)
                // 手动转过的页面重新裁边时沿用原来的朝向，改判会和手动的方向叠加出错。
                if page.turns != 0, let before { pose?.turns = before }
                poses.withLock { [pose] in
                    if $0.count > pageLimit * 2 { $0.removeAll() }
                    $0[page.id] = pose
                }
            }
            guard let pose, let flat = ScanShape.flatten(photo, pose, turns: page.turns),
                  let pixels = page.look == .original ? flat.makeImage() : ScanClean.run(flat, page.look, rim: ScanShape.rim(photo, pose, turns: page.turns), written: pose.written),
                  let jpeg = encode(pixels, page.look), let shown = UIImage(data: jpeg) else { return nil }
            return (jpeg, shown.preparingThumbnail(of: shown.size.bounded(1_100_000)) ?? shown)
        }.value
    }

    /// 二十页要装进 16 MB，每页约 700 KB，长截图按像素放宽。字很密的页面超出时再压一次，字形看不出差别。
    private static func encode(_ pixels: CGImage, _ look: ScanLook) -> Data? {
        let image = UIImage(cgImage: pixels), quality = look == .ink ? 0.5 : 0.72, limit = max(700_000, Double(pixels.width * pixels.height) / 8)
        guard let jpeg = image.jpegData(compressionQuality: quality), Double(jpeg.count) > limit else { return image.jpegData(compressionQuality: quality) }
        return image.jpegData(compressionQuality: max(0.3, quality * limit / Double(jpeg.count)))
    }

    /// 段落按阅读顺序换行，表格按行列用制表符分隔，之后可直接导出成表格。
    static func read(_ jpeg: Data) async -> ScanReading {
        guard let image = softened(jpeg) else { return ScanReading() }
        var request = RecognizeDocumentsRequest()
        request.textRecognitionOptions.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].map { Locale.Language(identifier: $0) }
        request.textRecognitionOptions.useLanguageCorrection = true
        guard let document = try? await request.perform(on: image).first?.document else { return await plain(image) }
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

    /// 识别不适应锐化过的小字，读之前先把边缘放缓一点。画面不大时小字经不起，照原样读。
    private static func softened(_ jpeg: Data) -> CGImage? {
        guard let photo = ScanPhoto(jpeg) else { return nil }
        guard photo.canvas.width * photo.canvas.height > 3_000_000, let result = ScanPhoto.canvas(photo.size) else { return photo.canvas.makeImage() }
        var from = photo.canvas.pixels, to = result.pixels
        vImageBoxConvolve_ARGB8888(&from, &to, nil, 0, 0, 3, 3, nil, vImage_Flags(kvImageEdgeExtend))
        return result.makeImage()
    }

    private static func plain(_ image: CGImage) async -> ScanReading {
        var request = RecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].map { Locale.Language(identifier: $0) }
        let found = (try? await request.perform(on: image)) ?? []
        let lines = found.compactMap { line in
            line.topCandidates(1).first.map { PagedPDF.Line(text: $0.string, box: line.boundingBox.verticallyFlipped().cgRect) }
        }
        return ScanReading(text: lines.map(\.text).joined(separator: "\n"), lines: lines)
    }
}

// MARK: 几何

/// 解开的一张图，每像素四字节，红绿蓝在前。
struct ScanPhoto {
    let canvas: CGContext
    /// 以像素计的焦距，拍摄信息里没有时为空。
    let focal: CGFloat?
    var size: CGSize { CGSize(width: canvas.width, height: canvas.height) }

    init?(_ data: Data) {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
              let canvas = Self.canvas(CGSize(width: image.width, height: image.height)) else { return nil }
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        self.canvas = canvas
        let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let lens = (info?[kCGImagePropertyExifDictionary] as? [CFString: Any])?[kCGImagePropertyExifFocalLenIn35mmFilm] as? CGFloat
        // 等效焦距按底片对角线 43.27 毫米换算。
        focal = lens.flatMap { $0 > 8 ? $0 / 43.27 * hypot(CGFloat(image.width), CGFloat(image.height)) : nil }
    }
    private init(_ canvas: CGContext) { (self.canvas, focal) = (canvas, nil) }

    /// 缩小一份，找边和认字够用。
    func reduced(_ limit: CGFloat) -> ScanPhoto? {
        let small = size.bounded(limit)
        guard small.width < size.width else { return self }
        guard let result = Self.canvas(small) else { return nil }
        var from = canvas.pixels, to = result.pixels
        return vImageScale_ARGB8888(&from, &to, nil, vImage_Flags(kvImageNoFlags)) == kvImageNoError ? ScanPhoto(result) : nil
    }
    static func canvas(_ size: CGSize, gray: Bool = false) -> CGContext? {
        CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
                  space: CGColorSpace(name: gray ? CGColorSpace.genericGrayGamma2_2 : CGColorSpace.sRGB)!,
                  bitmapInfo: (gray ? CGImageAlphaInfo.none : .noneSkipLast).rawValue)
    }
}

extension CGContext {
    var pixels: vImage_Buffer { vImage_Buffer(data: data, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: bytesPerRow) }
}

/// 一页的摆放：纸在原图里的形状、拉正后的大小、转正的次数和文字行的倾角。
struct ScanPose {
    let quad: ScanQuad?
    let sheet: ScanSheet
    let size: CGSize
    var turns: Int
    let tilt: Double
    /// 页面上认得出字。没有字、又有大片图案的当照片处理。
    let written: Bool
}

/// 从拉正后的页面（宽高都为 1）回到原图的对应关系。
struct ScanSheet {
    private let map: simd_double3x3

    init(_ quad: ScanQuad) {
        let p = quad.corners.map { SIMD2(Double($0.x), Double($0.y)) }, a = p[1] - p[2], b = p[3] - p[2], c = p[0] - p[1] + p[2] - p[3]
        let turn = a.x * b.y - b.x * a.y, g = (c.x * b.y - b.x * c.y) / turn, h = (a.x * c.y - c.x * a.y) / turn
        let u = p[1] - p[0] + g * p[1], v = p[3] - p[0] + h * p[3]
        map = simd_double3x3(columns: (SIMD3(u.x, u.y, g), SIMD3(v.x, v.y, h), SIMD3(p[0].x, p[0].y, 1)))
    }

    func place(_ page: SIMD2<Double>) -> SIMD2<Double> {
        let point = map * SIMD3(page, 1)
        return SIMD2(point.x, point.y) / point.z
    }
}

/// 纸张的几何：贴边、真实长宽比、文字朝向和倾斜，最后一次取样拉正。
enum ScanShape {
    private typealias Vector = SIMD2<Double>

    /// 判断一页怎么摆正。裁边框为空时按整张图处理。
    static func pose(_ photo: ScanPhoto, _ quad: ScanQuad?) async -> ScanPose? {
        let natural = size(quad ?? ScanQuad(), photo), sheet = ScanSheet(quad ?? ScanQuad())
        guard let small = photo.reduced(1_900_000), let draft = warp(small, sheet, natural.bounded(1_300_000), turns: 0, tilt: 0),
              let image = draft.makeImage() else { return nil }
        let dots = strokes(draft), text = await direction(image, dots), slant = tilt(dots, CGSize(width: image.width, height: image.height), sideways: text.sideways)
        // 取整后不能超出预算，否则生成 PDF 时又要重新压缩。
        let limit = PagedPDF.budget(natural)
        var fit = natural.bounded(limit)
        if fit.width * fit.height > limit { fit.height = (limit / fit.width).rounded(.down) }
        // 不到四分之一度看不出来，不值得多取样一次。
        return ScanPose(quad: quad, sheet: sheet, size: fit, turns: text.turns, tilt: abs(slant) > 0.004 ? slant : 0, written: text.written)
    }

    /// 拉正、纠斜、转正合成一次取样，只损失一次清晰度。
    static func flatten(_ photo: ScanPhoto, _ pose: ScanPose, turns: Int) -> CGContext? {
        warp(photo, pose.sheet, pose.size, turns: ((pose.turns + turns) % 4 + 4) % 4, tilt: pose.tilt)
    }

    /// 裁边框外紧挨着的颜色，按成品的上、右、下、左顺时针各取 64 处。没有裁边框时为空，画面外的位置也为空。
    static func rim(_ photo: ScanPhoto, _ pose: ScanPose, turns: Int) -> [[SIMD3<Float>?]] {
        guard let quad = pose.quad else { return [] }
        let points = quad.corners.map { Vector($0.x * photo.size.width, $0.y * photo.size.height) }, far = max(photo.size.width, photo.size.height) / 400
        let sides = (0..<4).map { i -> [SIMD3<Float>?] in
            let side = Side(points[i], points[(i + 1) % 4])
            return (0..<Side.count).map { k in
                let spots = [1.0, 1.5, 2].map { side.base(k) - side.inward * (far * $0) }
                guard spots.allSatisfy({ $0.x >= 0 && $0.y >= 0 && $0.x < photo.size.width && $0.y < photo.size.height }) else { return nil }
                return spots.reduce(SIMD3<Float>.zero) { $0 + pixel($1, photo) } / Float(spots.count * 255)
            }
        }
        let turn = ((pose.turns + turns) % 4 + 4) % 4
        return (0..<4).map { sides[($0 - turn + 4) % 4] }
    }

    private static func warp(_ photo: ScanPhoto, _ sheet: ScanSheet, _ size: CGSize, turns: Int, tilt: Double) -> CGContext? {
        guard let result = ScanPhoto.canvas(turns % 2 == 0 ? size : CGSize(width: size.height, height: size.width)) else { return nil }
        let middle = Vector(Double(result.width), Double(result.height)) / 2, page = turns % 2 == 0 ? middle * 2 : Vector(middle.y, middle.x) * 2, sine = sin(tilt), cosine = cos(tilt)
        // 从成品的像素位置倒推到原图。系统接口以左下角为原点。
        func origin(_ x: Int, _ y: Int) -> (Float, Float) {
            var at = Vector(Double(x), Double(y)) - middle
            for _ in 0..<(4 - turns) % 4 { at = Vector(-at.y, at.x) }
            let point = sheet.place(Vector(at.x * cosine - at.y * sine, at.x * sine + at.y * cosine) / page + 0.5)
            return (Float(point.x * photo.size.width), Float((1 - point.y) * photo.size.height))
        }
        let right = result.width, bottom = result.height, wide = Float(right), tall = Float(bottom)
        var map = vImage_PerpsectiveTransform(), blank: [UInt8] = [255, 255, 255, 255], input = photo.canvas.pixels, output = result.pixels
        vImageGetPerspectiveWarp([origin(0, 0), origin(right, 0), origin(right, bottom), origin(0, bottom)], [(0, tall), (wide, tall), (wide, 0), (0, 0)], &map, 0)
        vImagePerspectiveWarp_ARGB8888(&input, &output, nil, &map, vImage_WarpInterpolation(kvImageInterpolationLinear), &blank, vImage_Flags(kvImageEdgeExtend))
        return result
    }

    // MARK: 长宽比

    /// 按透视关系恢复纸张真实的宽高。尺寸取得不小于原图里各边的长度。
    private static func size(_ quad: ScanQuad, _ photo: ScanPhoto) -> CGSize {
        let p = quad.corners.map { Vector(($0.x - 0.5) * photo.size.width, ($0.y - 0.5) * photo.size.height) }
        let across = max(simd_distance(p[0], p[1]), simd_distance(p[3], p[2])), down = max(simd_distance(p[0], p[3]), simd_distance(p[1], p[2]))
        guard quad != ScanQuad() else { return CGSize(width: across, height: down) }
        // 由四角解出纸面两条边在相机坐标里的方向，焦距已知时长度之比就是长宽比。
        let m = [0, 1, 3, 2].map { SIMD3(p[$0], 1) }, diagonal = simd_cross(m[0], m[3])
        let u = m[1] * (simd_dot(diagonal, m[2]) / simd_dot(simd_cross(m[1], m[3]), m[2])) - m[0]
        let v = m[2] * (simd_dot(diagonal, m[1]) / simd_dot(simd_cross(m[2], m[3]), m[1])) - m[0]
        // 拍摄信息里没有焦距，或图片裁过对不上时，两个方向都有透视就从形状反推，否则按手机主摄估计。
        let usual = 27 / 43.27 * hypot(photo.size.width, photo.size.height), square = -(u.x * v.x + u.y * v.y) / (u.z * v.z), guess = square > 0 ? square.squareRoot() : 0
        let steep = min(abs(u.z) / hypot(u.x, u.y), abs(v.z) / hypot(v.x, v.y)) * usual > 0.06 && guess > usual * 0.7 && guess < usual * 3.5
        var focal = photo.focal ?? (steep ? guess : usual)
        if steep, abs(guess / focal - 1) > 0.35 { focal = guess }
        let ratio = simd_length(SIMD3(u.x, u.y, u.z * focal)) / simd_length(SIMD3(v.x, v.y, v.z * focal))
        guard ratio.isFinite, ratio > 0.05, ratio < 20 else { return CGSize(width: across, height: down) }
        // 接近 A 系与 B 系、信纸的比例时取准值，小票等照实。
        let long = max(ratio, 1 / ratio), paper = [2.squareRoot(), 11 / 8.5].first { abs(long / $0 - 1) < 0.03 } ?? long, exact = ratio > 1 ? paper : 1 / paper
        return down * exact >= across ? CGSize(width: down * exact, height: down) : CGSize(width: across, height: across / exact)
    }

    // MARK: 贴边

    /// 一条边上等距取样的位置，记到弦的距离，向里为正。
    private struct Side {
        static let count = 64
        let from: Vector, along: Vector, length: Double
        var offsets = [Double](repeating: 0, count: Side.count)
        /// 贴得住的比例。
        var support = 0.0
        /// 两侧大范围的颜色差，纸边皱得贴不成线时用它判断。
        var contrast = 0.0
        var inward: Vector { Vector(-along.y, along.x) }
        init(_ a: Vector, _ b: Vector) {
            (from, length) = (a, max(1, simd_distance(a, b)))
            along = (b - a) / length
        }
        func base(_ i: Int) -> Vector { from + along * (length * (0.015 + 0.97 * Double(i) / Double(Self.count - 1))) }
        func point(_ i: Int) -> Vector { base(i) + inward * offsets[i] }
    }
    /// 剖面上颜色突变的一处。clear 是边缘本身的清楚程度，weight 还计入离候选边的远近。
    private typealias Peak = (offset: Double, weight: Double, clear: Double)

    /// 沿候选的四条边找纸和桌面的分界，两头延长线的交点就是四角。圈错了返回 nil。
    static func fit(_ quad: ScanQuad, _ photo: ScanPhoto, sure: Bool) -> (quad: ScanQuad, score: CGFloat)? {
        let size = photo.size, sides = trace(quad, photo), last = Side.count - 1
        // 一侧贴不出边缘，颜色也没有分别，又不在画面边上，就是圈到了纸的内部，会把内容切掉。
        for (i, side) in sides.enumerated() where !sure && side.support < 0.45 && side.contrast < 4.5 {
            let a = quad.corners[i], b = quad.corners[(i + 1) % 4]
            guard [max(a.y, b.y), 1 - min(a.x, b.x), 1 - min(a.y, b.y), max(a.x, b.x)][i] < 0.06 else { return nil }
        }
        var better = quad
        better.corners = (0..<4).map { i in
            let before = sides[(i + 3) % 4], after = sides[i], a = before.point(last - 4), c = after.point(0), u = before.point(last) - a, v = after.point(4) - c, turn = u.x * v.y - u.y * v.x
            let at = abs(turn) < 1e-6 ? c : a + u * (((c - a).x * v.y - (c - a).y * v.x) / turn)
            return CGPoint(x: min(1, max(0, at.x / size.width)), y: min(1, max(0, at.y / size.height)))
        }
        let moved = zip(better.corners, quad.corners).map { hypot(($0.x - $1.x) * size.width, ($0.y - $1.y) * size.height) }.max()!
        // 有一边找不到实在的边缘，可信度大减。
        let supports = sides.map(\.support), score = (0.15 + supports.reduce(0, +) / 4) * (0.4 + 0.6 * supports.min()!) * sqrt(quad.area)
        return (better.convex && moved < hypot(size.width, size.height) * 0.06 ? better : quad, score)
    }

    private static func trace(_ quad: ScanQuad, _ photo: ScanPhoto) -> [Side] {
        let points = quad.corners.map { Vector($0.x * photo.size.width, $0.y * photo.size.height) }
        return (0..<4).map { i in
            var side = Side(points[i], points[(i + 1) % 4])
            side.contrast = contrast(side, photo)
            let peaks = (0..<Side.count).map { Self.peaks(side, $0, photo) }
            guard let (line, support) = straight(peaks) else { return side }
            side.support = support
            // 几乎处处贴得住才挪，纸边弯着时硬套直线会切掉内容。往里让一点，不留纸边的暗线。
            if support > 0.85 { side.offsets = line.map { $0 + 1.2 } }
            return side
        }
    }

    /// 取垂直于边的一条颜色剖面，找两侧平均颜色相差最大的几处。
    private static func peaks(_ side: Side, _ i: Int, _ photo: ScanPhoto) -> [Peak] {
        let long = max(photo.size.width, photo.size.height), reach = max(4, Int(long * 0.028)), box = 5, base = side.base(i), inward = side.inward
        var sums = [SIMD3<Float>](repeating: .zero, count: (reach + box) * 2 + 2)
        for j in 1..<sums.count {
            let at = base + inward * Double(j - 1 - reach - box)
            sums[j] = sums[j - 1] + (pixel(at - side.along * 4, photo) + pixel(at - side.along * 2, photo) + pixel(at, photo) + pixel(at + side.along * 2, photo) + pixel(at + side.along * 4, photo)) / 5
        }
        // 里外各 span 个像素的平均颜色之差。
        func step(_ j: Int, _ span: Int) -> Double {
            let gap = (sums[j + box + 1 + span] - sums[j + box + 1]) - (sums[j + box] - sums[j + box - span])
            return Double(simd_reduce_add(simd_abs(gap))) / Double(span * 3)
        }
        let steps = (0...(reach * 2)).map { step($0, box) }, floor = max(5, min(steps.max()!, 60) * 0.35)
        let found = (1..<steps.count - 1).filter { steps[$0] > floor && steps[$0] >= steps[$0 - 1] && steps[$0] > steps[$0 + 1] }.map { j -> Peak in
            let bend = steps[j - 1] - 2 * steps[j] + steps[j + 1], offset = Double(j - reach) + (bend < 0 ? 0.5 * (steps[j - 1] - steps[j + 1]) / bend : 0)
            // 纸边在一两个像素内变完，影子的边是渐变，按紧邻处已占的变化量区分。
            let clear = min(steps[j], 60) * min(1, max(0.1, step(j, 2) / steps[j] * 5 - 3.5))
            // 往里挪会切到内容，离候选边越远越不可信。
            let far = offset / (offset > 0 ? long * 0.013 : Double(reach))
            return (offset, clear * max(0, 1 - 0.6 * far * far), clear)
        }
        return found.sorted { $0.clear > $1.clear }.prefix(5).filter { peak in
            // 表格线两侧都是纸，只有纸边两侧的颜色真正不同。取中位数，不受细线影响。
            let j = Int(peak.offset.rounded()) + reach + box
            func middle(_ range: Range<Int>, _ channel: Int) -> Float { range.map { sums[$0 + 1][channel] - sums[$0][channel] }.sorted()[range.count / 2] }
            return (0..<3).reduce(Float(0)) { $0 + abs(middle(j..<min(sums.count - 1, j + 9), $1) - middle(max(0, j - 9)..<j, $1)) } > 12
        }
    }

    /// 取两处连成直线，看有多少处落在线上，选支持最多的一条再细化。
    private static func straight(_ peaks: [[Peak]]) -> (line: [Double], support: Double)? {
        let count = peaks.count
        var lines: [(from: Double, to: Double, score: Double)] = []
        for i in 0..<count / 2 {
            for one in peaks[i] { for two in peaks[i + count / 2] {
                let slope = (two.offset - one.offset) / Double(count / 2), start = one.offset - slope * Double(i)
                var score = 0.0
                for (k, spot) in peaks.enumerated() { score += spot.map { $0.weight * max(0, 1 - abs($0.offset - start - slope * Double(k)) / 3) }.max() ?? 0 }
                lines.append((start, start + slope * Double(count - 1), score))
            } }
        }
        guard var best = lines.max(by: { $0.score < $1.score }), best.score > 0 else { return nil }
        // 页边的通栏色带会形成里外两条平行的边，取靠外的一条，宁可多留也不切掉内容。
        if let outer = lines.filter({ $0.score > best.score * 0.5 && max($0.from - best.from, $0.to - best.to) < -4 }).max(by: { $0.score < $1.score }) { best = outer }
        var held = 0
        for _ in 0..<2 {
            var w = 0.0, x = 0.0, y = 0.0, xx = 0.0, xy = 0.0
            held = 0
            for (i, spot) in peaks.enumerated() {
                let u = Double(i) / Double(count - 1), line = best.from + (best.to - best.from) * u
                guard let near = spot.min(by: { abs($0.offset - line) < abs($1.offset - line) }), abs(near.offset - line) < 3 else { continue }
                held += 1
                w += near.weight; x += near.weight * u; y += near.weight * near.offset; xx += near.weight * u * u; xy += near.weight * u * near.offset
            }
            let spread = w * xx - x * x
            guard held > 4, spread > 1e-6 else { break }
            let slope = (w * xy - x * y) / spread
            best.from = (y - slope * x) / w
            best.to = best.from + slope
        }
        return ((0..<count).map { best.from + (best.to - best.from) * Double($0) / Double(count - 1) }, Double(held) / Double(count))
    }

    /// 边的里外各取一条宽带，逐处比较平均颜色，取中位数。
    private static func contrast(_ side: Side, _ photo: ScanPhoto) -> Double {
        let unit = side.inward * max(photo.size.width, photo.size.height) / 1000
        let gaps = stride(from: 0, to: Side.count, by: 2).map { i -> Float in
            var gap = SIMD3<Float>.zero
            for step in 6...20 { gap += pixel(side.base(i) + unit * Double(step), photo) - pixel(side.base(i) - unit * Double(step), photo) }
            return simd_reduce_add(simd_abs(gap)) / 45
        }
        return Double(gaps.sorted()[gaps.count / 2])
    }

    private static func pixel(_ at: Vector, _ photo: ScanPhoto) -> SIMD3<Float> {
        let x = min(photo.canvas.width - 1, max(0, Int(at.x))), y = min(photo.canvas.height - 1, max(0, Int(at.y)))
        let p = photo.canvas.data!.assumingMemoryBound(to: UInt8.self) + y * photo.canvas.bytesPerRow + x * 4
        return SIMD3(Float(p[0]), Float(p[1]), Float(p[2]))
    }

    // MARK: 朝向与倾斜

    /// 比周围纸面暗的细笔画。隔点取样时行和列都要取全，否则量倾角时零度会平白占优。
    private static func strokes(_ draft: CGContext) -> [SIMD2<Float>] {
        let width = draft.width, height = draft.height, light = ScanLayer(width, height), from = draft.data!.assumingMemoryBound(to: UInt8.self)
        for y in 0..<height { vDSP_vfltu8(from + y * draft.bytesPerRow + 1, 4, light.data + y * width, 1, vDSP_Length(width)) }
        let paper = light.highest(15).lowest(15)
        ScanMath.scaled(paper.data, -0.78, plus: light.data, light.data, light.count)
        var dots: [SIMD2<Float>] = []
        ScanMath.each(light.count) { i in
            guard light.data[i] < 0 else { return }
            let x = i % width, y = i / width
            if (x + y) % 2 == 0 { dots.append(SIMD2(Float(x), Float(y))) }
        }
        return dots
    }

    /// 读几行字，看文字朝哪边，返回转正需要的顺时针次数。认不出或意见不一时不转。
    private static func direction(_ image: CGImage, _ dots: [SIMD2<Float>]) async -> (turns: Int, sideways: Bool, written: Bool) {
        // 识别耗时随行数增加，先只读笔画最密的一小块。
        let width = CGFloat(image.width), height = CGFloat(image.height), side = sqrt(width * height) * 0.26, half = Float(side / 2)
        var places: [SIMD2<Int32>: Int] = [:]
        for dot in dots { places[SIMD2(Int32(dot.x / half), Int32(dot.y / half)), default: 0] += 1 }
        func amount(_ at: SIMD2<Int32>) -> Int { [SIMD2(0, 0), SIMD2(1, 0), SIMD2(0, 1), SIMD2(1, 1)].reduce(0) { $0 + (places[at &+ $1] ?? 0) } }
        let dense = places.keys.max { (amount($0), $0.y, $0.x) < (amount($1), $1.y, $1.x) } ?? .zero
        let whole = CGRect(x: 0, y: 0, width: 1, height: 1), near = CGRect(x: CGFloat(dense.x) * side / 2 / width, y: CGFloat(dense.y) * side / 2 / height, width: side / width, height: side / height)
        for part in [near.intersection(whole), whole] {
            var votes = [0.0, 0, 0, 0], rows = [0, 0, 0, 0], sample: (text: String, area: CGRect) = ("", .zero)
            for line in await lines(image, part) {
                votes[line.turn] += line.weight
                rows[line.turn] += 1
                if line.turn == 1, line.text.count > sample.text.count { sample = (line.text, line.area) }
            }
            let total = votes.reduce(0, +), most = votes.indices.max { votes[$0] < votes[$1] }!
            // 局部可能正好是页边的竖向标语，要转就得整页都这么说。
            guard total >= 8, most == 0 || part == whole else { continue }
            // 图纸上可能只有一条竖着的侧标，至少两行都这么说才转。
            guard most > 0, rows[most] > 1, votes[most] > total * 0.8 else { return (0, false, true) }
            let column = most == 1 ? await upright(image, sample.text, sample.area) : false
            return (column ? 0 : 4 - most, most % 2 == 1, true)
        }
        return (0, false, false)
    }

    /// 竖排的一列和横放的一行走向相同。把前几个字逐格取下、从左到右重排，还能读通就是竖排。
    private static func upright(_ image: CGImage, _ text: String, _ area: CGRect) async -> Bool {
        let letters = text.prefix(10), step = area.height / CGFloat(max(1, text.count)), side = max(step, area.width)
        guard letters.count > 2, side > 4, let row = ScanPhoto.canvas(CGSize(width: step * CGFloat(letters.count) + side, height: side * 2)) else { return false }
        row.setFillColor(UIColor.white.cgColor)
        row.fill(CGRect(x: 0, y: 0, width: row.width, height: row.height))
        for i in 0..<letters.count {
            guard let cell = image.cropping(to: CGRect(x: area.midX - side / 2, y: area.minY + step * CGFloat(i), width: side, height: step)) else { continue }
            row.draw(cell, in: CGRect(x: step * CGFloat(i) + (side - step) / 2, y: side - step / 2, width: step, height: step))
        }
        guard let joined = row.makeImage() else { return false }
        let found = Set(await lines(joined, CGRect(x: 0, y: 0, width: 1, height: 1)).filter { $0.turn == 0 }.flatMap(\.text))
        return letters.filter { found.contains($0) }.count * 2 >= letters.count
    }

    static func warm(_ blank: CGImage) async { _ = await lines(blank, CGRect(x: 0, y: 0, width: 1, height: 1)) }

    /// 读一块区域里的字。turn 是文字的走向，依次为右、下、左、上。
    private static func lines(_ image: CGImage, _ part: CGRect) async -> [(text: String, turn: Int, weight: Double, area: CGRect)] {
        var request = RecognizeTextRequest()
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"].map { Locale.Language(identifier: $0) }
        request.usesLanguageCorrection = false
        request.regionOfInterest = NormalizedRect(x: part.minX, y: 1 - part.maxY, width: part.width, height: part.height)
        let size = CGSize(width: CGFloat(image.width), height: CGFloat(image.height))
        return ((try? await request.perform(on: image)) ?? []).compactMap { line in
            guard let best = line.topCandidates(1).first else { return nil }
            let corners = [line.topLeft, line.topRight, line.bottomRight, line.bottomLeft].map {
                CGPoint(x: (part.minX + $0.x * part.width) * size.width, y: (part.minY + (1 - $0.y) * part.height) * size.height)
            }
            let turn = (Int((atan2(corners[1].y - corners[0].y, corners[1].x - corners[0].x) / .pi * 2).rounded()) + 4) % 4
            let area = corners.dropFirst().reduce(CGRect(origin: corners[0], size: .zero)) { $0.union(CGRect(origin: $1, size: .zero)) }
            return (best.string, turn, Double(best.string.count) * Double(best.confidence), area)
        }
    }

    /// 文字行的倾角，弧度，顺时针为正。让笔画按某个角度投影，成行的方向起伏最大。
    private static func tilt(_ dots: [SIMD2<Float>], _ size: CGSize, sideways: Bool) -> Double {
        guard dots.count > 400 else { return 0 }
        let thin = max(1, dots.count / 16_000 * 2 - 1), n = (dots.count + thin - 1) / thin, long = Float(max(size.width, size.height)), bins = Int(long * 1.5)
        let along = ScanLayer(n, 1), across = ScanLayer(n, 1), rows = ScanLayer(n, 1)
        ScanMath.each(n) { i in
            let dot = dots[i * thin]
            (along.data[i], across.data[i]) = sideways ? (dot.y, Float(size.width) - dot.x) : (dot.x, dot.y)
        }
        var counts = [vImagePixelCount](repeating: 0, count: bins)
        func score(_ angle: Float) -> Float {
            ScanMath.scaled(along.data, -tan(angle * .pi / 180), plus: across.data, rows.data, n)
            var image = rows.image
            vImageHistogramCalculation_PlanarF(&image, &counts, UInt32(bins), long * -0.25, long * 1.25, vImage_Flags(kvImageNoFlags))
            return counts.reduce(0) { $0 + Float($1 * $1) }
        }
        let coarse = stride(from: Float(-8), through: 8, by: 0.5).map { ($0, score($0)) }, peak = coarse.max { $0.1 < $1.1 }!.0
        let fine = stride(from: peak - 0.5, through: peak + 0.5, by: 0.05).map { ($0, score($0)) }.max { $0.1 < $1.1 }!
        // 手写和照片没有明显的行，峰值不突出就不转。
        return fine.1 > coarse.map(\.1).sorted()[coarse.count / 2] * 1.25 && abs(fine.0) < 7 ? Double(fine.0) * .pi / 180 : 0
    }
}
