import Accelerate
import CoreGraphics
import simd

/// 扫描件的画面清理：按纸面光照逐色归一，再降噪、锐化、定墨色。
enum ScanClean {
    /// 抹平邻近像素的两级权重。第二级隔点取样，范围加倍。
    private static let near: [Float] = [1, 4, 6, 4, 1].map { $0 / 16 }
    private static let wide: [Float] = [1, 0, 4, 0, 6, 0, 4, 0, 1].map { $0 / 16 }
    private static let margin = near.count / 2 + wide.count / 2

    /// rim 是裁边框外的颜色，用来认出页边残留的桌面。written 表示页面上认得出字。
    static func run(_ page: CGContext, _ look: ScanLook, rim: [[SIMD3<Float>?]], written: Bool) -> CGImage? {
        let width = page.width, height = page.height
        guard width >= 64, height >= 64, let result = ScanPhoto.canvas(CGSize(width: width, height: height), gray: look != .clear) else { return page.makeImage() }
        let (mean, low) = ScanLight.sample(page.pixels)
        if look != .ink, ScanLight.pristine(mean, low) {
            guard look == .gray, let image = page.makeImage() else { return page.makeImage() }
            result.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return result.makeImage()
        }
        let light = ScanLight(mean, low, rim, written: written, ink: look == .ink), rows = 96, source = page.pixels, target = result.pixels
        DispatchQueue.concurrentPerform(iterations: (height + rows - 1) / rows) { part in
            strip(source, target, part * rows..<min(height, (part + 1) * rows), light, look)
        }
        return result.makeImage()
    }

    /// 处理几行像素。上下多取几行供抹平时参考。
    private static func strip(_ source: vImage_Buffer, _ target: vImage_Buffer, _ rows: Range<Int>, _ light: ScanLight, _ look: ScanLook) {
        typealias M = ScanMath
        let width = Int(source.width), top = max(0, rows.lowerBound - margin), tall = min(Int(source.height), rows.upperBound + margin) - top, n = vDSP_Length(width)
        let luma = ScanLayer(width, tall), red = ScanLayer(width, tall), blue = ScanLayer(width, tall), grain = ScanLayer(width, tall)
        let zoom = ScanZoom(width, from: light.black.width, cell: ScanLight.cell), line = (0..<8).map { _ in ScanLayer(width, 1) }, base = line[0].data, green = line[1].data
        for y in 0..<tall {
            let at = y * width, from = (source.data + (top + y) * source.rowBytes).assumingMemoryBound(to: UInt8.self)
            for (channel, out) in [red.data + at, green, blue.data + at].enumerated() {
                zoom.row(light.paper[channel], top + y, base)
                M.linear(base, 255, 0, base, width)
                vDSP_vfltu8(from + channel, 4, out, 1, n)
                M.over(out, base, out, width)
                // 越暗的地方放大越多，噪点门槛跟着提高。
                if channel == 1 { var k = light.grain * 255; vDSP_svdiv(&k, base, 1, grain.data + at, 1, n) }
            }
            M.linear(green, 0.587, 0, luma.data + at, width)
            M.scaled(red.data + at, 0.299, plus: luma.data + at, luma.data + at, width)
            M.scaled(blue.data + at, 0.114, plus: luma.data + at, luma.data + at, width)
            M.minus(red.data + at, luma.data + at, red.data + at, width)
            M.minus(blue.data + at, luma.data + at, blue.data + at, width)
        }
        // 拆成大轮廓、笔画和细节三层，抹掉小于噪点的起伏，再分别加强。
        let soft = luma.blurred(near), body = soft.blurred(wide)
        M.minus(luma.data, soft.data, luma.data, luma.count)
        M.minus(soft.data, body.data, soft.data, soft.count)
        shrink(luma, grain)
        M.linear(grain.data, 0.5, 0, grain.data, grain.count)
        shrink(soft, grain)
        M.plus(soft.data, body.data, body.data, body.count)
        let cool = blue.blurred(near), warm = red.blurred(near)
        let tone = line[2].data, chroma = line[3].data, dark = line[4].data, white = line[5].data, depth = line[6].data, picture = line[7].data
        for y in rows {
            let at = (y - top) * width, u = cool.data + at, v = warm.data + at, stroke = soft.data + at, fine = luma.data + at, calm = body.data + at
            // 文字处锐化更强，图片处只略微提清。
            zoom.row(light.picture, y, picture)
            M.linear(picture, -0.2, 1.4, base, width)
            M.times(base, fine, tone, width)
            M.linear(picture, -0.55, 0.6, base, width)
            M.times(base, stroke, base, width)
            M.plus(tone, base, tone, width)
            M.plus(tone, calm, tone, width)
            // 浅色底上的字，旁边不许比底色还亮，否则会有一圈白边。
            zoom.row(light.ground, y, base)
            M.higher(base, calm, base, width)
            M.lower(tone, base, tone, width)
            // 颜色够明显才保留，其余归为中性，纸面和黑字不带色边。越深的笔画允许的色边越大。
            vDSP_vdist(u, 1, v, 1, chroma, 1, n)
            M.scaled(tone, 0.07, plus: chroma, chroma, width)
            M.linear(chroma, 1 / 0.035, -0.09 / 0.035, chroma, width)
            M.clip(chroma, 0, 1, chroma, width)
            zoom.row(light.black, y, dark)
            // 彩色的笔画少往黑里压。
            if look != .ink {
                M.linear(chroma, -0.6, 1, base, width)
                M.times(dark, base, dark, width)
            }
            // 图片和浅色底上再淡的颜色也留着。
            M.higher(chroma, picture, chroma, width)
            zoom.row(light.tint, y, base)
            M.higher(chroma, base, chroma, width)
            zoom.row(light.white, y, white)
            M.minus(white, dark, white, width)
            M.minus(tone, dark, tone, width)
            M.over(tone, white, tone, width)
            M.clip(tone, 0, 1, tone, width)
            var out = vImage_Buffer(data: target.data + y * target.rowBytes, height: 1, width: vImagePixelCount(width), rowBytes: target.rowBytes)
            if look == .ink {
                // 只在分界附近留一点过渡，笔画边缘不起锯齿。
                M.linear(tone, 3.5, 0.5 - ScanLight.divide * 3.5, tone, width)
            } else {
                // 压深中间调，正文更浓。
                M.times(tone, tone, base, width)
                M.linear(tone, 0.75, 0, tone, width)
                M.scaled(base, 0.25, plus: tone, tone, width)
            }
            guard look == .clear else {
                var gray = line[2].image
                vImageConvert_PlanarFtoPlanar8(&gray, &out, 1, 0, vImage_Flags(kvImageDoNotTile))
                continue
            }
            // 墨色加深多少，颜色就跟着加深多少，蓝黑墨水不会变成纯黑，变白的地方也不留颜色。
            M.linear(calm, -1, 1.06, depth, width)
            M.clip(depth, 0.06, 2, depth, width)
            M.linear(tone, -1, 1.06, base, width)
            M.over(base, depth, depth, width)
            M.clip(depth, 0, 2.2, depth, width)
            M.times(chroma, depth, chroma, width)
            M.linear(chroma, 1.1, 0, chroma, width)
            M.times(u, chroma, u, width)
            M.times(v, chroma, v, width)
            M.scaled(v, -0.299 / 0.587, plus: tone, green, width)
            M.scaled(u, -0.114 / 0.587, plus: green, green, width)
            M.plus(u, tone, u, width)
            M.plus(v, tone, v, width)
            var r = line[1].image, g = r, b = r, spare = r
            (r.data, b.data) = (UnsafeMutableRawPointer(v), UnsafeMutableRawPointer(u))
            vImageConvert_PlanarFToARGB8888(&r, &g, &b, &spare, &out, [1, 1, 1, 1], [0, 0, 0, 0], vImage_Flags(kvImageDoNotTile))
        }
    }

    /// 起伏小于门槛的细节归零，其余减去门槛。
    private static func shrink(_ detail: ScanLayer, _ limit: ScanLayer) {
        typealias M = ScanMath
        let n = detail.count, part = ScanLayer(detail.width, detail.height), floor = ScanLayer(detail.width, detail.height)
        M.linear(limit.data, -1, 0, floor.data, n)
        M.lower(detail.data, limit.data, part.data, n)
        M.higher(part.data, floor.data, part.data, n)
        M.minus(detail.data, part.data, detail.data, n)
    }
}

/// 页面的光照、墨色和图片位置。四个像素一格，跟得上阴影边缘，整页也能很快算完。
struct ScanLight {
    static let cell = 4
    /// 黑白画面的分界，取在全黑到白点之间的这个位置，细笔画才不断。
    static let divide: Float = 0.72
    /// 白纸在各处的红绿蓝亮度。图片和色块下方由四周的纸面推算。
    let paper: ScanColors
    /// 低于它算全黑，高于 white 算纸面。
    let black: ScanLayer
    let white: ScanLayer
    /// 浅色底处为 1，字照常处理，底色留住。
    let tint: ScanLayer
    /// 图片和深色块处为 1，只校正光照，不当成文字处理。
    let picture: ScanLayer
    /// 浅色底的亮度，其余处为 1。
    let ground: ScanLayer
    /// 噪点的幅度，除以当地亮度使用。
    let grain: Float

    init(_ mean: ScanColors, _ low: ScanColors, _ desk: [[SIMD3<Float>?]], written: Bool, ink: Bool) {
        typealias M = ScanMath
        let width = mean.width, height = mean.height, count = width * height
        // 先涨后缩，抹掉比窗口窄的笔画，阴影边缘的位置不变。取对数后，光照的变化就是加减。
        let tones = mean.map { layer -> ScanLayer in
            let closed = layer.highest(11).lowest(11)
            M.clip(closed.data, 0.02, 1, closed.data, count)
            vvlogf(closed.data, closed.data, [Int32(count)])
            return closed
        }
        let part = ScanLayer(width, height), regions = ScanRegions(tones, written: written, ink: ink), (fill, hidden) = regions.under(tones), rim = hidden.highest(3)
        tint = regions.tint.doubled(width, height)
        picture = regions.picture.doubled(width, height)
        // 色块外侧的纸面仍按纸面处理，不留一圈灰边。
        M.times(tint.data, rim.data, tint.data, count)
        M.times(picture.data, rim.data, picture.data, count)
        let shade = ScanLayer(width, height)
        for (c, share) in [Float(0.299), 0.587, 0.114].enumerated() {
            M.minus(tones[c].data, fill[c].data, part.data, count)
            vvexpf(part.data, part.data, [Int32(count)])
            M.scaled(part.data, share, plus: shade.data, shade.data, count)
        }
        M.clip(shade.data, 0.6, 1, shade.data, count)
        paper = tones.zip(fill) { tone, fill in
            tone.blend(fill, hidden)
            let smooth = tone.blurred([0.25, 0.5, 0.25])
            vvexpf(smooth.data, smooth.data, [Int32(count)])
            return smooth
        }
        // 扫掉的桌面不再算色块。
        let swept = Self.sweep(paper, low, mean, desk)
        M.linear(swept.data, -1, 1, part.data, count)
        M.times(tint.data, part.data, tint.data, count)
        M.times(picture.data, part.data, picture.data, count)
        ground = ScanLayer(width, height, 1)
        ground.blend(shade, tint)

        // 每格平均与最暗处之差只在清楚的笔画上才大，纸纹、透字和阴影都是缓慢变化。
        let depth = ScanLayer(width, height), darkest = ScanLayer(width, height, 1)
        for c in 0..<3 {
            M.over(low[c].data, paper[c].data, part.data, count)
            M.lower(darkest.data, part.data, darkest.data, count)
            M.minus(mean[c].data, low[c].data, part.data, count)
            M.over(part.data, paper[c].data, part.data, count)
            M.higher(depth.data, part.data, depth.data, count)
        }
        // 三成分位处多半是空白纸面，那里的起伏就是噪点。整页都是字时取到的是笔画，要封顶，否则浅灰的字会断。
        let noise = min(0.03, max(0.004, depth.ranked(0.3) / 1.7))
        grain = noise * paper[1].ranked(0.5)
        let level = darkest.lowest(9).blurred([1, 2, 3, 4, 5, 4, 3, 2, 1].map { $0 / 25 })
        // 墨色浅的地方少压一些，浅色格线不会变成黑线。
        black = ScanLayer(width, height)
        M.linear(level.data, -1.6, 1.88, part.data, count)
        M.clip(part.data, 0.3, 1, part.data, count)
        M.clip(level.data, 0.04, 0.42, black.data, count)
        M.times(black.data, part.data, black.data, count)
        // 没有清楚笔画的浅痕连同纸面一起变白，够深的仍是内容。
        let keen = depth.highest(5), sharp = ScanLayer(width, height)
        M.linear(keen.data, 1 / max(0.035, noise * 3.2), -1, sharp.data, count)
        M.linear(level.data, -12, 9.4, part.data, count)
        M.higher(sharp.data, part.data, sharp.data, count)
        M.clip(sharp.data, 0, 1, sharp.data, count)
        // 越暗的地方噪点越大，白点跟着降低。
        let clear = ScanLayer(width, height)
        var share = grain * 1.6
        vDSP_svdiv(&share, paper[1].data, 1, clear.data, 1, vDSP_Length(count))
        M.linear(clear.data, -1, 0.97, clear.data, count)
        M.clip(clear.data, 0.8, 1, clear.data, count)
        white = ScanLayer(width, height)
        M.clip(level.data, 0.62, 0.95, white.data, count)
        M.lower(white.data, clear.data, white.data, count)
        white.blend(clear, sharp.blurred([0.25, 0.5, 0.25]))
        var gate = ScanLayer(width, height, 0.99)
        if ink {
            // 拍虚的笔画边缘很宽，分界要往深处取，否则会糊成一团。
            M.linear(level.data, -1, 1.05, part.data, count)
            M.over(keen.data, part.data, part.data, count)
            M.linear(part.data, 1, 0.68, part.data, count)
            M.clip(part.data, 0.84, 1, part.data, count)
            let ease = part.blurred([0.25, 0.5, 0.25])
            M.minus(white.data, black.data, white.data, count)
            M.times(white.data, ease.data, white.data, count)
            M.plus(white.data, black.data, white.data, count)
            // 色块按各自的分界反推白点。
            gate = regions.gate.doubled(width, height)
            M.linear(gate.data, 1 / Self.divide, 0, gate.data, count)
        }
        // 浅色底上有字和没字的地方黑点不同，白点跟着调，底色才处处一样深。黑白画面里把底色当成白纸。
        if ink {
            M.times(clear.data, ground.data, part.data, count)
        } else {
            M.over(black.data, ground.data, part.data, count)
            M.minus(black.data, part.data, part.data, count)
            M.linear(part.data, 1, 0.99, part.data, count)
        }
        white.blend(part, tint)
        // 图片和深色块不往黑里压。
        white.blend(gate, picture)
        black.blend(ScanLayer(width, height, ink ? 0 : 0.03), picture)
        // 要扫掉的位置把两个界限都压到零以下，无论多暗都成白纸。
        black.blend(ScanLayer(width, height, -4), swept)
        white.blend(ScanLayer(width, height, -0.5), swept)
    }

    /// 每格取平均值和最小值。先轻微柔化，单个噪点不会被当成最暗处。
    static func sample(_ page: vImage_Buffer) -> (mean: ScanColors, low: ScanColors) {
        let width = Int(page.width) / cell, height = Int(page.height) / cell, size = page.rowBytes * Int(page.height)
        let store = UnsafeMutableRawPointer.allocate(byteCount: size * 2, alignment: 64)
        defer { store.deallocate() }
        var source = page, soft = page, result = page
        (soft.data, result.data) = (store, store + size)
        func pick() -> ScanColors {
            ScanColors { channel in
                let layer = ScanLayer(width, height), middle = cell / 2
                for y in 0..<height {
                    let row = result.data + (y * cell + middle) * page.rowBytes + middle * 4 + channel
                    vDSP_vfltu8(row.assumingMemoryBound(to: UInt8.self), cell * 4, layer.data + y * width, 1, vDSP_Length(width))
                }
                ScanMath.linear(layer.data, 1 / 255, 0, layer.data, layer.count)
                return layer
            }
        }
        vImageTentConvolve_ARGB8888(&source, &soft, nil, 0, 0, 3, 3, nil, vImage_Flags(kvImageEdgeExtend))
        vImageBoxConvolve_ARGB8888(&soft, &result, nil, 0, 0, 5, 5, nil, vImage_Flags(kvImageEdgeExtend))
        let mean = pick()
        vImageMin_ARGB8888(&soft, &result, nil, 0, 0, 5, 5, vImage_Flags(kvImageNoFlags))
        return (mean, pick())
    }

    /// 截图和电子文档本来就干净：底色一个数值到底，没有拍摄的噪点和渐变。
    static func pristine(_ mean: ScanColors, _ low: ScanColors) -> Bool {
        var colors: [SIMD3<Int32>: Int] = [:], smooth = 0, exact = 0, seen = 0
        for i in stride(from: 0, to: mean.count, by: 13) {
            let color = mean[at: i] * 255, gap = (color - low[at: i] * 255).max()
            seen += 1
            if gap < 4.5 { smooth += 1 }
            if gap < 0.5 { exact += 1; colors[SIMD3<Int32>(color, rounding: .toNearestOrEven), default: 0] += 1 }
        }
        return (colors.values.max() ?? 0) * 4 > seen && exact * 10 > smooth * 7
    }

    /// 页边残留的桌面细条：从边界往里很快就遇到白纸的暗格，颜色与裁边框外的桌面接得上。没有裁边框时没有桌面，不扫。
    private static func sweep(_ paper: ScanColors, _ low: ScanColors, _ mean: ScanColors, _ rim: [[SIMD3<Float>?]]) -> ScanLayer {
        let width = paper.width, height = paper.height, reach = 12, swept = ScanLayer(width, height)
        guard rim.count == 4, min(width, height) > reach * 4 else { return swept }
        func dark(_ i: Int) -> Bool { (low[at: i] - paper[at: i] * 0.86).min() < 0 }
        for (side, (count, start, along, inward)) in [(width, 0, 1, width), (height, width - 1, width, -1), (width, (height - 1) * width, 1, -width), (height, 0, width, 1)].enumerated() {
            // 印在页边的色带也是贴边的一条，不能擦：它整条一样宽，桌面残边两头渐窄；颜色也和框外不同。只有一两格的暗线不算内容。
            func printed(_ run: Range<Int>, _ depths: [Int]) -> Bool {
                let sorted = run.map { depths[$0] }.sorted(), middle = sorted[sorted.count / 2]
                guard middle > 2 else { return false }
                if run.count >= 20, sorted[sorted.count * 9 / 10] - sorted[sorted.count / 10] < 2 { return true }
                var strip = SIMD3<Float>.zero, outer = strip, seen: Float = 0
                for k in run where depths[k] > 1 {
                    let place = (Float(k) + 0.5) / Float(count), spots = rim[side]
                    guard let color = spots[min(spots.count - 1, Int((side < 2 ? place : 1 - place) * Float(spots.count)))] else { continue }
                    strip += mean[at: start + k * along + inward]
                    outer += color
                    seen += 1
                }
                // 影子会让残边偏暗，挨着纸又会偏亮，主要比色调。
                let gap = (strip - outer) / max(1, seen), shift = gap.sum() / 3, tint = gap - shift
                return seen * 2 < Float(run.count) || max(tint.max(), -tint.min()) > 0.06 || shift > 0.2 || strip.sum() < outer.sum() * 0.45
            }
            var depths = [Int](repeating: 0, count: count)
            ScanMath.each(count) { k in
                while depths[k] < reach, dark(start + k * along + depths[k] * inward) { depths[k] += 1 }
                if depths[k] == reach { depths[k] = 0 }
            }
            // 桌面是连续的一条。贴边的字断断续续，不能擦。
            for run in depths.indices.split(whereSeparator: { depths[$0] == 0 }) {
                if run.count < 20 && run.first! > 0 && run.last! < count - 1 || printed(run, depths) {
                    for k in run { depths[k] = 0 }
                }
            }
            ScanMath.each(count) { k in
                // 两侧各带上一格，斜边的锯齿不会漏掉。
                let depth = max(depths[max(0, k - 1)], depths[k], depths[min(count - 1, k + 1)])
                guard depth > 0 else { return }
                for step in 0...depth { swept.data[start + k * along + step * inward] = 1 }
            }
        }
        return swept
    }
}

/// 在对数亮度图上分出纸面、色块和图片。阴影边缘总有过渡，印刷的边缘一两格就变完，以此区分。
/// 每格对应光照图的两格，只有判断归属用这么粗，边缘最后再收回到细格上。
struct ScanRegions {
    /// 浅色底，如荧光笔和表格底纹。
    let tint: ScanLayer
    /// 深色底和图片。
    let picture: ScanLayer
    /// 黑白画面在这些位置的分界：有反白字的色块取底色与白之间，照片取正中。
    let gate: ScanLayer
    /// 各处的光照。色块和图片下方由四周纸面推算，底色均匀的色块还跟随它自身的明暗。
    private let light: ScanColors
    /// 只由白纸推算的光照，用来比较颜色。
    private let bare: ScanColors
    /// 不能直接当纸面的位置，和其中离边缘两格以上的内部。
    private let hidden: ScanLayer
    private let core: ScanLayer
    /// 各处归哪块底色，没有时为负。
    private let owner: [Int32]
    private let plates: [Plate]
    /// 浅色底在黑白画面里要变白，直接当纸面。
    private let ink: Bool

    init(_ tones: ScanColors, written: Bool, ink: Bool) {
        typealias M = ScanMath
        self.ink = ink
        let coarse = tones.map { $0.halved() }, width = coarse.width, height = coarse.height, total = coarse.count
        // 从最大最亮的一片开始当作纸面。
        let open = Self.edges(tones).highest(3).halved(), foreign = Self.foreign(coarse)
        M.higher(open.data, foreign.data, open.data, total)
        M.linear(open.data, -1, 0, open.data, total)
        let (labels, parts) = Self.connect(open, diagonal: false), known = ScanLayer(width, height)
        var scores = [Float](repeating: 0, count: parts)
        M.each(total) { i in if labels[i] >= 0 { scores[Int(labels[i])] += exp(2 * coarse[1].data[i]) } }
        let main = Int32(scores.indices.max { scores[$0] < scores[$1] } ?? 0)
        M.each(total) { i in if labels[i] == main { known.data[i] = 1 } }
        var guess = Self.spread(coarse, known)
        // 与推算的纸面颜色几乎一样的，是被色带隔开的另一片纸面。
        for _ in 0..<2 {
            var sums = [Tally](repeating: Tally(), count: parts)
            M.each(total) { i in if labels[i] >= 0, known.data[i] == 0 { sums[Int(labels[i])].add(coarse[at: i] - guess[at: i]) } }
            let same = sums.map { $0.count > 0 && $0.spread < 0.012 && $0.tone > -0.08 && $0.tone < 0.3 }
            guard same.contains(true) else { break }
            M.each(total) { i in if labels[i] >= 0, same[Int(labels[i])] { known.data[i] = 1 } }
            guess = Self.spread(coarse, known)
        }
        bare = guess
        // 深色或艳色的底上有更亮的字，说明这是封面、海报，没有可以当白纸的地方。
        var sheet = Tally(), lit = 0
        M.each(total) { i in
            if known.data[i] > 0 { sheet.add(coarse[at: i]) }
            if (coarse[at: i] - guess[at: i]).max() > 0.3 { lit += 1 }
        }
        guard lit * 250 < total || sheet.tone > -0.75 && sheet.spread < 0.35 else {
            (light, hidden) = Self.cover(coarse)
            // 去掉亮字剩下底色，分界取得比底色亮一些，黑白画面里是黑底白字。
            let base = tones.map { $0.lowest(41).highest(41).halved() }, level = light[1].data[0]
            gate = ScanLayer(width, height)
            M.each(total) { [gate] i in let color = base[at: i]; gate.data[i] = 0.3 + 0.7 * min(1, exp(-level) * (0.299 * exp(color.x) + 0.587 * exp(color.y) + 0.114 * exp(color.z))) }
            (core, picture, tint, owner, plates) = (hidden, hidden, ScanLayer(width, height), .init(repeating: -1, count: total), [])
            return
        }

        // 剩下连成一片的逐个判断：阴影和折痕归还给纸面，其余是印上去的。
        let rest = ScanLayer(width, height)
        M.linear(known.data, -1, 1, rest.data, total)
        var (blobs, spans) = Self.blobs(rest, coarse, guess)
        let shades = spans.map { $0.shade(width, height) }
        M.each(total) { i in if blobs[i] >= 0, shades[Int(blobs[i])] { known.data[i] = 1; rest.data[i] = 0; blobs[i] = -1 } }

        // 去掉反白文字后再按边缘切开，颜色均匀的一块是色块，它自身的明暗就是光照。
        let opened = tones.map { $0.lowest(11).highest(11) }, base = opened.map { $0.halved() }, cuts = Self.edges(opened).highest(3).halved(), inner = ScanLayer(width, height)
        M.each(total) { i in inner.data[i] = cuts.data[i] > 0 ? 0 : rest.data[i] }
        let (patches, pieces) = Self.connect(inner, diagonal: false)
        var plates = [Plate](repeating: Plate(), count: pieces)
        M.each(total) { i in if patches[i] >= 0 { plates[Int(patches[i])].gather(i % width, i / width, base[at: i] - guess[at: i], guess[1].data[i], Int(blobs[i])) } }
        for i in plates.indices { plates[i].settle(spans[plates[i].blob].area) }
        M.each(total) { i in if patches[i] >= 0 { plates[Int(patches[i])].measure(base[at: i] - guess[at: i]) } }
        let sound = Self.judge(plates, &spans)

        // 字和边缘处跟随旁边的底色，整块才不会花。
        var owner = [Int32](repeating: -1, count: total), front: [Int] = []
        func spill(_ allowed: (Int) -> Bool) {
            var next: [Int] = []
            for i in front {
                let x = i % width
                for (inside, j) in [(x > 0, i - 1), (x < width - 1, i + 1), (i >= width, i - width), (i < total - width, i + width)] where inside && owner[j] < 0 && allowed(j) {
                    owner[j] = owner[i]
                    next.append(j)
                }
            }
            front = next
        }
        M.each(total) { i in if patches[i] >= 0, sound[Int(patches[i])] { owner[i] = patches[i]; front.append(i) } }
        let seeds = front
        while !front.isEmpty { spill { rest.data[$0] > 0 } }

        let pale = ScanLayer(width, height), deep = ScanLayer(width, height), split = ScanLayer(width, height)
        M.each(total) { i in
            guard rest.data[i] > 0 else { return }
            let blob = spans[Int(blobs[i])], follow = owner[i] >= 0
            // 字号很大的黑字也会留到这里，照文字处理。
            guard follow || !blob.mark else { return }
            var level = follow ? plates[Int(owner[i])].level : blob.level ?? (blob.bright * 10 > blob.area * 9 ? 1 : nil)
            // 浅色底上的深色标牌自成一块，不跟着变浅。
            if let base = level, patches[i] >= 0, case let own = plates[Int(patches[i])], own.count > 12, own.level < min(0.5, base * 0.7) { level = own.level }
            if let level, level >= 0.64 { pale.data[i] = 1; return }
            deep.data[i] = 1
            split.data[i] = level.map { max(0.55, $0 / 2 + 0.5) } ?? 0.5
        }
        // 一个字都没有，图案又占大半或一直铺到页边：是满版的照片，天空和花瓣不能当白纸提白。
        var images = 0, border = 0
        M.each(total) { i in
            if deep.data[i] > 0 { images += 1 }
            let x = i % width, y = i / width
            if known.data[i] > 0, x == 0 || y == 0 || x == width - 1 || y == height - 1 { border += 1 }
        }
        let framed = Float(border) > 0.65 * Float((width + height) * 2 - 4)
        guard written || images * 20 < total * 9 && (framed || images * 12 < total) else {
            (light, hidden, gate) = (Self.cover(coarse).light, ScanLayer(width, height, 1), ScanLayer(width, height, 0.5))
            (core, picture, tint, self.owner, self.plates) = (hidden, hidden, ScanLayer(width, height), .init(repeating: -1, count: total), [])
            return
        }

        // 边缘外侧两格也要知道旁边是什么底色。
        M.each(total) { i in if owner[i] >= 0 { front.append(i) } }
        for _ in 0..<2 { spill { rest.data[$0] == 0 } }
        (tint, picture, gate) = (pale.highest(3), deep.highest(3), split.highest(3))
        (hidden, core) = (rest.highest(3), rest.lowest(5))
        // 边缘一格混着两边的颜色，不能当纸面。
        M.each(total) { [hidden] i in if hidden.data[i] > 0 { known.data[i] = 0 } }
        for i in seeds {
            let plate = plates[Int(owner[i])]
            known.data[i] = 1
            if !(ink && plate.pale) { coarse[at: i] = guess[at: i] + (base[at: i] - guess[at: i] - plate.color)[plate.lead] }
        }
        light = Self.spread(coarse, known)
        (self.owner, self.plates) = (owner, plates)
    }

    /// 封面、海报和照片没有可以当白纸的地方，整页只统一校正亮度。
    private static func cover(_ coarse: ScanColors) -> (light: ScanColors, whole: ScanLayer) {
        let level = max(-0.35, coarse[1].ranked(0.99))
        return (coarse.map { _ in ScanLayer(coarse.width, coarse.height, level) }, ScanLayer(coarse.width, coarse.height, 1))
    }

    /// 各处该垫什么光照，以及哪些地方要用它代替原来的亮度。靠近边缘的逐格比较，更像纸面还是更像那块底色。
    func under(_ tones: ScanColors) -> (fill: ScanColors, hidden: ScanLayer) {
        let width = tones.width, height = tones.height, result = ScanLayer(width, height)
        let fill = light.map { $0.doubled(width, height) }, bare = bare.map { $0.doubled(width, height) }
        // 光照推算会有出入，明暗差别只算三成，主要看颜色。
        func far(_ gap: SIMD3<Float>) -> Float { abs(gap.x - gap.y) + abs(gap.z - gap.y) + 0.1 * abs(gap.sum()) }
        ScanMath.each(tones.count) { i in
            let x = i % width, y = i / width, at = min(hidden.height - 1, y / 2) * hidden.width + min(hidden.width - 1, x / 2)
            guard hidden.data[at] > 0 else { return }
            let plate = owner[at] >= 0 ? plates[Int(owner[at])] : nil, color = plate?.color ?? .zero, soft = ink && plate?.pale == true
            guard core.data[at] == 0 || soft else { result.data[i] = 1; return }
            let gap = tones[at: i] - bare[at: i], paper = far(gap) < max(0.05, min(far(gap - color), far(color) * 0.35))
            if paper || soft && far(gap - color) < 0.12 { return }
            result.data[i] = 1
            // 浅色底里的深色字和标牌，下面垫的还是这块底色。
            if soft { fill[at: i] = bare[at: i] + color }
        }
        return (fill, result)
    }

    // MARK: 归类

    /// 一片区域与纸面的平均差别。
    private struct Tally {
        var sum = SIMD3<Float>.zero, count: Float = 0
        mutating func add(_ gap: SIMD3<Float>) { sum += gap; count += 1 }
        var tone: Float { sum.sum() / 3 / max(1, count) }
        var spread: Float { let gap = sum / max(1, count) - tone; return max(gap.max(), -gap.min()) }
    }

    /// 没有归进纸面的一片。
    private struct Blob {
        var left = Int.max, top = Int.max, right = -1, bottom = -1, area = 0, corners = 0, outline = 0
        var total = Tally(), colored: Float = 0, bright = 0
        /// 整片的亮度，由占大半的底色决定。没有主体又不是几乎处处明亮的，是照片。
        var level: Float?
        mutating func add(_ x: Int, _ y: Int, _ gap: SIMD3<Float>) {
            left = min(left, x); right = max(right, x); top = min(top, y); bottom = max(bottom, y)
            area += 1
            total.add(gap)
            if gap.sum() > -1.3 { bright += 1 }
            let part = gap - gap.sum() / 3
            colored += max(part.max(), -part.min())
        }
        /// 横平竖直、少有拐弯的是印上去的，褶皱和影子的轮廓是斜的。
        private var boxy: Bool { corners * 6 <= outline + 8 && min(right - left, bottom - top) > 3 }
        /// 颜色不变、只是暗了一些：碰到页边的是阴影，不碰页边的浅痕是折痕。方正的则是印上去的底纹。
        func shade(_ width: Int, _ height: Int) -> Bool {
            let tone = total.tone, tint = colored / Float(area), border = left == 0 || top == 0 || right == width - 1 || bottom == height - 1
            return tint < 0.05 + 0.16 * abs(tone) && tone > -1.1 && (!boxy || tint < 0.012 && tone > -0.03) && (border || tone > -0.22)
        }
        /// 不成块的，通常是大字、印章和小图标。
        var mark: Bool { !boxy && area < 400 }
    }

    /// 切开后的一块。以最亮的通道当明暗，其余通道随它变化的就是同一种底色。
    private struct Plate {
        private(set) var color = SIMD3<Float>.zero, lead = 0, count: Float = 0, blob = 0
        private var left = Int.max, top = Int.max, right = -1, bottom = -1, whole = 0
        private var low = Float.greatestFiniteMagnitude, high = -Float.greatestFiniteMagnitude
        private var sum = SIMD3<Float>.zero, squares = SIMD3<Float>.zero, swing: Float = 0
        mutating func gather(_ x: Int, _ y: Int, _ gap: SIMD3<Float>, _ light: Float, _ blob: Int) {
            left = min(left, x); right = max(right, x); top = min(top, y); bottom = max(bottom, y)
            color += gap; count += 1; self.blob = blob
            low = min(low, light); high = max(high, light)
        }
        mutating func settle(_ whole: Int) {
            self.whole = whole
            color /= max(1, count)
            lead = (0..<3).max { color[$0] < color[$1] }!
        }
        mutating func measure(_ gap: SIMD3<Float>) {
            let shift = gap[lead] - color[lead], value = SIMD3(exp(gap.x - shift), exp(gap.y - shift), exp(gap.z - shift))
            sum += value; squares += value * value; swing += shift * shift
        }
        private var wobble: Float { let rest = squares / count - sum * sum / (count * count); return max(0, rest.max()).squareRoot() }
        private var unrest: Float { (swing / count).squareRoot() }
        private var solid: Float { count / Float((right - left + 1) * (bottom - top + 1)) }
        /// 归一后的亮度，白纸为 1。
        var level: Float { (sum / count * SIMD3(0.299, 0.587, 0.114)).sum() }
        var pale: Bool { level >= 0.64 }
        /// 照片切出来的碎块不方正，自身明暗变化也超出周围光照的变化。太暗处按比例推算不准，不当色块。
        var even: Bool { count > 6 && level > 0.3 && wobble < 0.015 && unrest < 0.06 + (high - low) * 0.5 && (solid > 0.8 || count > Float(whole) * 0.3) }
        /// 渐变底色和深浅不一的荧光笔。
        var smooth: Bool { wobble < 0.045 && unrest < 0.11 + (high - low) * 0.5 }
        /// 被字隔开的底色，切出来是方正的。
        var printed: Bool { solid > 0.75 && wobble < 0.03 && smooth }
        func near(_ other: Plate) -> Bool { let gap = sum / count - other.sum / other.count; return max(gap.max(), -gap.min()) < 0.12 }
    }

    /// 挑出靠得住的底色，并给每片定一个整体亮度。
    private static func judge(_ plates: [Plate], _ spans: inout [Blob]) -> [Bool] {
        var sound = plates.map(\.even), groups = [[Int]](repeating: [], count: spans.count)
        for (i, plate) in plates.enumerated() { groups[plate.blob].append(i) }
        for (blob, group) in groups.enumerated() where !group.isEmpty {
            let pieced = group.reduce(Float(0)) { $0 + plates[$1].count }, larger: (Int, Int) -> Bool = { plates[$0].count < plates[$1].count }
            var solid: Float = 0
            if let main = group.filter({ sound[$0] }).max(by: larger).map({ plates[$0] }) {
                for i in group where sound[i] {
                    // 夹在字间的小碎块颜色不准，不算数。与主底色差得远又不大的，是连成一条的反白大字。
                    sound[i] = plates[i].count * 2 > main.count && (plates[i].count * 7 > pieced || plates[i].near(main))
                    if sound[i] { solid += plates[i].count }
                }
            }
            // 大半由均匀底色组成的才是色块。
            if solid * 5 <= pieced * 3 { for i in group { sound[i] = false } }
            let printed = group.filter { plates[$0].printed }
            if let most = group.max(by: larger), plates[most].count * 2 > pieced, plates[most].smooth { spans[blob].level = plates[most].level }
            else if printed.reduce(Float(0), { $0 + plates[$1].count }) * 2 > pieced { spans[blob].level = plates[printed.max(by: larger)!].level }
        }
        return sound
    }

    // MARK: 图上运算

    /// 两格之内就变完的地方记为正数。
    private static func edges(_ tones: ScanColors) -> ScanLayer {
        typealias M = ScanMath
        let width = tones.width, height = tones.height, count = width * height, result = ScanLayer(width, height, -1)
        guard width > 6, height > 6 else { return result }
        let gap = ScanLayer(width, height)
        for step in [1, width] {
            let first = step * 3, n = count - step * 6, near = ScanLayer(width, height), far = ScanLayer(width, height)
            for c in 0..<3 {
                for (reach, best) in [(step, near), (step * 3, far)] {
                    M.minus(tones[c].data + first + reach, tones[c].data + first - reach, gap.data, n)
                    vDSP_vabs(gap.data, 1, gap.data, 1, vDSP_Length(n))
                    M.higher(best.data, gap.data, best.data, n)
                }
            }
            M.scaled(far.data, -0.65, plus: near.data, far.data, n)
            M.linear(near.data, 1, -0.04, near.data, n)
            M.lower(near.data, far.data, near.data, n)
            M.higher(result.data + first, near.data, result.data + first, n)
        }
        // 最外三格算不出变化，沿用里侧的结果。通栏色带的边要一直连到页边，否则会从缝里漏过去。
        for y in 0..<height {
            let row = result.data + y * width
            for x in 0..<3 { row[x] = row[3]; row[width - 1 - x] = row[width - 4] }
        }
        for y in 0..<3 {
            (result.data + y * width).update(from: result.data + 3 * width, count: width)
            (result.data + (height - 1 - y) * width).update(from: result.data + (height - 4) * width, count: width)
        }
        return result
    }

    /// 颜色或明暗不可能是纸面的格子记为正数。纸面的偏色随灯光缓慢变化，按平面拟合，偏离太多就是印上去的颜色。
    private static func foreign(_ coarse: ScanColors) -> ScanLayer {
        typealias M = ScanMath
        let width = coarse.width, height = coarse.height, total = coarse.count, bright = coarse[1].highest(max(3, width * 2 / 5 | 1))
        var cells: [(at: SIMD3<Float>, color: SIMD2<Float>, weight: Float)] = [], bins: [SIMD2<Int32>: Float] = [:]
        for i in stride(from: 0, to: total, by: max(1, total / 4000)) {
            let color = coarse[at: i], weight = exp(2 * (color.y - bright.data[i])), cast = SIMD2(color.x, color.z) - color.y
            cells.append((SIMD3(1, Float(i % width) / Float(width), Float(i / width) / Float(height)), cast, weight))
            bins[SIMD2<Int32>(cast / 0.06, rounding: .toNearestOrEven), default: 0] += weight
        }
        let mode = bins.max { ($0.value, $0.key.x, $0.key.y) < ($1.value, $1.key.x, $1.key.y) }!.key
        // 从最常见的偏色起步，逐步收紧，离群的颜色越来越不起作用。
        var plane = [SIMD3(Float(mode.x) * 0.06, 0, 0), SIMD3(Float(mode.y) * 0.06, 0, 0)]
        for reach in [0.14, 0.1, 0.08, 0.08] as [Float] {
            var square = simd_float3x3(), sides = [SIMD3<Float>](repeating: .zero, count: 2)
            for cell in cells {
                let miss = SIMD2(cell.color.x - simd_dot(plane[0], cell.at), cell.color.y - simd_dot(plane[1], cell.at)), far = 1 + simd_length_squared(miss) / (reach * reach)
                let part = cell.at * (cell.weight / (far * far))
                square += simd_float3x3(part, part * cell.at.y, part * cell.at.z)
                sides[0] += part * cell.color.x
                sides[1] += part * cell.color.y
            }
            // 倾斜项加一点约束，只有局部纸面可用时不会外推过头。
            square[1][1] += square[0][0] * 0.02
            square[2][2] += square[0][0] * 0.02
            guard abs(square.determinant) > 1e-9 else { break }
            plane = sides.map { square.inverse * $0 }
        }
        let result = ScanLayer(width, height), casts = [ScanLayer(width, 1), ScanLayer(width, 1)], gap = ScanLayer(width, 1)
        for y in 0..<height {
            let at = y * width, out = result.data + at
            // 比附近最亮处暗太多的也不是纸。
            M.minus(bright.data + at, coarse[1].data + at, out, width)
            M.linear(out, 1, -1.25, out, width)
            for (k, channel) in [0, 2].enumerated() {
                var start = plane[k].x + plane[k].z * Float(y) / Float(height), step = plane[k].y / Float(width)
                vDSP_vramp(&start, &step, gap.data, 1, vDSP_Length(width))
                M.plus(gap.data, coarse[1].data + at, gap.data, width)
                M.minus(coarse[channel].data + at, gap.data, casts[k].data, width)
            }
            M.minus(casts[0].data, casts[1].data, gap.data, width)
            for cast in [casts[0], casts[1], gap] {
                vDSP_vabs(cast.data, 1, cast.data, 1, vDSP_Length(width))
                M.linear(cast.data, 1, -0.18, cast.data, width)
                M.higher(out, cast.data, out, width)
            }
        }
        return result
    }

    /// 把连着的正数格编成一片一片。逐格并入左边和上边的片，最后把编号压紧。
    private static func connect(_ open: ScanLayer, diagonal: Bool) -> (labels: [Int32], count: Int) {
        let width = open.width
        var labels = [Int32](repeating: -1, count: open.count), parent: [Int32] = []
        func root(_ label: Int32) -> Int32 {
            var label = label
            while parent[Int(label)] != label { label = parent[Int(label)] }
            return label
        }
        ScanMath.each(open.count) { i in
            guard open.data[i] > 0 else { return }
            let x = i % width, up = i >= width
            var best: Int32 = -1
            func join(_ label: Int32) {
                guard label >= 0, label != best else { return }
                let found = root(label)
                if best < 0 { best = found } else if found != best { parent[Int(max(best, found))] = min(best, found); best = min(best, found) }
            }
            if x > 0 { join(labels[i - 1]) }
            if up { join(labels[i - width]) }
            if diagonal, up, x > 0 { join(labels[i - width - 1]) }
            if diagonal, up, x < width - 1 { join(labels[i - width + 1]) }
            if best < 0 { best = Int32(parent.count); parent.append(best) }
            labels[i] = best
        }
        var names = [Int32](repeating: -1, count: parent.count), count: Int32 = 0
        for i in parent.indices where parent[i] == Int32(i) { names[i] = count; count += 1 }
        for i in parent.indices { names[i] = names[Int(root(Int32(i)))] }
        ScanMath.each(labels.count) { i in if labels[i] >= 0 { labels[i] = names[Int(labels[i])] } }
        return (labels, Int(count))
    }

    private static func blobs(_ rest: ScanLayer, _ coarse: ScanColors, _ guess: ScanColors) -> ([Int32], [Blob]) {
        let width = rest.width, (labels, count) = connect(rest, diagonal: true)
        var spans = [Blob](repeating: Blob(), count: count)
        ScanMath.each(labels.count) { i in if labels[i] >= 0 { spans[Int(labels[i])].add(i % width, i / width, coarse[at: i] - guess[at: i]) } }
        // 沿边界走一圈，每拐一次弯记一个角。
        ScanMath.each(labels.count - width) { i in
            guard i % width < width - 1 else { return }
            let a = labels[i], b = labels[i + 1], c = labels[i + width], d = labels[i + width + 1]
            guard a != b || a != c || a != d else { return }
            for blob in Set([a, b, c, d]) where blob >= 0 {
                let inside = [a, b, c, d].filter { $0 == blob }.count
                spans[Int(blob)].corners += inside == 2 ? 0 : 1
                spans[Int(blob)].outline += 1
            }
        }
        return (labels, spans)
    }

    /// 已知处照抄，未知处由四周逐级补平。
    private static func spread(_ values: ScanColors, _ known: ScanLayer) -> ScanColors {
        typealias M = ScanMath
        guard known.count > 1 else { return values }
        let weight = known.summed(), divisor = ScanLayer(weight.width, weight.height)
        M.linear(weight.data, 1, 1e-6, divisor.data, weight.count)
        let small = values.map { value -> ScanLayer in
            let part = ScanLayer(value.width, value.height)
            M.times(value.data, known.data, part.data, value.count)
            let sum = part.summed()
            M.over(sum.data, divisor.data, sum.data, sum.count)
            return sum
        }
        M.clip(weight.data, 0, 1, weight.data, weight.count)
        return spread(small, weight).zip(values) { smooth, value in
            let result = smooth.doubled(value.width, value.height)
            result.blend(value, known)
            return result
        }
    }
}

// MARK: 图层

/// 一层浮点像素，逐行紧排。用引用传递，大块数据不反复复制。
final class ScanLayer {
    let width: Int
    let height: Int
    let data: UnsafeMutablePointer<Float>
    var count: Int { width * height }

    init(_ width: Int, _ height: Int, _ value: Float = 0) {
        (self.width, self.height) = (width, height)
        data = .allocate(capacity: width * height)
        data.initialize(repeating: value, count: width * height)
    }
    deinit { data.deallocate() }

    var image: vImage_Buffer { vImage_Buffer(data: data, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: width * 4) }

    private func filtered(_ body: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> vImage_Error) -> ScanLayer {
        let result = ScanLayer(width, height)
        var source = image, target = result.image
        _ = body(&source, &target)
        return result
    }
    func highest(_ size: Int) -> ScanLayer {
        filtered { vImageMax_PlanarF($0, $1, nil, 0, 0, vImagePixelCount(size), vImagePixelCount(size), vImage_Flags(kvImageNoFlags)) }
    }
    func lowest(_ size: Int) -> ScanLayer {
        filtered { vImageMin_PlanarF($0, $1, nil, 0, 0, vImagePixelCount(size), vImagePixelCount(size), vImage_Flags(kvImageNoFlags)) }
    }
    func blurred(_ kernel: [Float]) -> ScanLayer {
        let size = UInt32(kernel.count)
        return filtered { vImageSepConvolve_PlanarF($0, $1, nil, 0, 0, kernel, size, kernel, size, 0, 0, vImage_Flags(kvImageEdgeExtend)) }
    }
    /// 隔一格取一个。
    func halved() -> ScanLayer {
        let result = ScanLayer(max(1, width / 2), max(1, height / 2)), first = width > 1 ? 1 : 0
        for y in 0..<result.height { ScanMath.linear(data + min(height - 1, y * 2 + 1) * width + first, 1, 0, result.data + y * result.width, result.width, step: 2) }
        return result
    }
    /// 两两相加，宽高各减半。
    func summed() -> ScanLayer {
        let result = ScanLayer((width + 1) / 2, (height + 1) / 2)
        for y in 0..<height {
            let from = data + y * width, to = result.data + y / 2 * result.width
            vDSP_vadd(to, 1, from, 2, to, 1, vDSP_Length((width + 1) / 2))
            vDSP_vadd(to, 1, from + 1, 2, to, 1, vDSP_Length(width / 2))
        }
        return result
    }
    /// 放大一倍，中间平滑过渡。
    func doubled(_ width: Int, _ height: Int) -> ScanLayer {
        let result = ScanLayer(width, height), zoom = ScanZoom(width, from: self.width, cell: 2)
        for y in 0..<height { zoom.row(self, y, result.data + y * width) }
        return result
    }
    /// 按 share 向另一层过渡。
    func blend(_ other: ScanLayer, _ share: ScanLayer) {
        let n = vDSP_Length(count)
        ScanMath.minus(data, other.data, data, count)
        vDSP_vmsb(data, 1, share.data, 1, data, 1, data, 1, n)
        ScanMath.minus(other.data, data, data, count)
    }
    /// 从低到高排在 share 处的数值，隔几格取一个就够准。
    func ranked(_ share: Float) -> Float {
        var values = stride(from: 0, to: count, by: max(1, count / 10_000)).map { data[$0] }
        vDSP_vsort(&values, vDSP_Length(values.count), 1)
        return values[Int(Float(values.count - 1) * share)]
    }
}

/// 红绿蓝三层，逐格取成一个向量。
struct ScanColors {
    private let layers: [ScanLayer]
    private let red: ScanLayer, green: ScanLayer, blue: ScanLayer
    var width: Int { red.width }
    var height: Int { red.height }
    var count: Int { red.count }

    init(_ make: (Int) -> ScanLayer) {
        layers = (0..<3).map(make)
        (red, green, blue) = (layers[0], layers[1], layers[2])
    }
    subscript(channel: Int) -> ScanLayer { layers[channel] }
    subscript(at i: Int) -> SIMD3<Float> {
        get { SIMD3(red.data[i], green.data[i], blue.data[i]) }
        nonmutating set { (red.data[i], green.data[i], blue.data[i]) = (newValue.x, newValue.y, newValue.z) }
    }
    func map(_ change: (ScanLayer) -> ScanLayer) -> ScanColors { ScanColors { change(layers[$0]) } }
    func zip(_ other: ScanColors, _ change: (ScanLayer, ScanLayer) -> ScanLayer) -> ScanColors { ScanColors { change(layers[$0], other[$0]) } }
}

/// 按行放大一层小图，每格对应 cell 个像素。
struct ScanZoom {
    private let cell: Float
    private let spots: ScanLayer
    private let narrow: ScanLayer

    init(_ width: Int, from small: Int, cell: Int) {
        self.cell = Float(cell)
        spots = ScanLayer(width, 1)
        narrow = ScanLayer(small + 1, 1)
        var start = 0.5 / Float(cell) - 0.5, step = 1 / Float(cell)
        vDSP_vramp(&start, &step, spots.data, 1, vDSP_Length(width))
        ScanMath.clip(spots.data, 0, Float(small - 1), spots.data, width)
    }
    func row(_ layer: ScanLayer, _ y: Int, _ out: ScanMath.Out) {
        let place = min(Float(layer.height - 1), max(0, (Float(y) + 0.5) / cell - 0.5)), top = Int(place), next = min(layer.height - 1, top + 1), width = layer.width
        var share = place - Float(top)
        vDSP_vintb(layer.data + top * width, 1, layer.data + next * width, 1, &share, narrow.data, 1, vDSP_Length(width))
        narrow.data[width] = narrow.data[width - 1]
        vDSP_vlint(narrow.data, spots.data, 1, out, 1, vDSP_Length(spots.count), vDSP_Length(width))
    }
}

/// 整行整页的运算都交给系统的向量库，没有优化的调试版也一样快。
enum ScanMath {
    typealias In = UnsafePointer<Float>
    typealias Out = UnsafeMutablePointer<Float>
    static func times(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vmul(a, 1, b, 1, out, 1, vDSP_Length(n)) }
    static func plus(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vadd(a, 1, b, 1, out, 1, vDSP_Length(n)) }
    static func minus(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vsub(b, 1, a, 1, out, 1, vDSP_Length(n)) }
    static func over(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vdiv(b, 1, a, 1, out, 1, vDSP_Length(n)) }
    static func lower(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vmin(a, 1, b, 1, out, 1, vDSP_Length(n)) }
    static func higher(_ a: In, _ b: In, _ out: Out, _ n: Int) { vDSP_vmax(a, 1, b, 1, out, 1, vDSP_Length(n)) }
    static func clip(_ a: In, _ low: Float, _ high: Float, _ out: Out, _ n: Int) { var low = low, high = high; vDSP_vclip(a, 1, &low, &high, out, 1, vDSP_Length(n)) }
    /// a × k + c
    static func linear(_ a: In, _ k: Float, _ c: Float, _ out: Out, _ n: Int, step: Int = 1) { var k = k, c = c; vDSP_vsmsa(a, step, &k, &c, out, 1, vDSP_Length(n)) }
    /// a × k + b
    static func scaled(_ a: In, _ k: Float, plus b: In, _ out: Out, _ n: Int) { var k = k; vDSP_vsma(a, 1, &k, b, 1, out, 1, vDSP_Length(n)) }
    /// 逐格循环。调试版里 for-in 每走一步都很慢，几十万格累计起来看得出来。
    static func each(_ count: Int, _ body: (Int) -> Void) {
        var i = 0
        while i < count { body(i); i += 1 }
    }
}
