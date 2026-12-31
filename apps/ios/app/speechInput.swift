import Accelerate
import AVFoundation
import Speech
import UIKit

/// 一次录音的全文。离线识别停顿后会从头给出下一句，最后一条结果也可能为空，按句累计才不会丢掉前文。
struct SpeechText {
    private var sentences: [String] = []
    private var current = ""

    var value: String { (sentences + [current]).reduce("", Self.join) }

    mutating func take(_ text: String, ended: Bool) {
        let next = text.trimmed
        if !next.isEmpty {
            if current.isEmpty, let last = sentences.last, Self.bare(next).hasPrefix(Self.bare(last)) {
                sentences.removeLast()
            } else if next.count * 2 <= current.count, next.first != current.first {
                sentences.append(current)
            }
            current = next
        }
        if ended, !current.isEmpty {
            sentences.append(current)
            current = ""
        }
    }

    private static func bare(_ text: String) -> String { text.filter { $0.isLetter || $0.isNumber } }

    /// 接上下一段。英文补空格，中文在缺少标点时补逗号。
    static func join(_ text: String, _ next: String) -> String {
        guard let tail = text.last, let head = next.first else { return text + next }
        if head.isPunctuation { return text + next }
        if tail.isASCII { return text + " " + next }
        return text + (tail.isPunctuation ? "" : "，") + next
    }
}

/// 麦克风缓冲在音频线程到达，识别和原声文件都从这里取。识别器就绪前的声音先留着，开头的话不会丢。
private final class AudioTap: @unchecked Sendable {
    private let lock = NSLock()
    private var file: AVAudioFile?
    private var waiting: [AVAudioPCMBuffer] = []
    private var send: ((AVAudioPCMBuffer) -> Void)?
    private var broken = false
    var intact: Bool { lock.withLock { !broken } }

    init(_ format: AVAudioFormat, saving url: URL?) throws {
        guard let url else { return }
        file = try AVAudioFile(forWriting: url, settings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: format.sampleRate,
            AVNumberOfChannelsKey: format.channelCount, AVEncoderAudioQualityKey: AVAudioQuality.medium.rawValue
        ], commonFormat: format.commonFormat, interleaved: format.isInterleaved)
        try FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUnlessOpen], ofItemAtPath: url.path)
    }

    /// 返回这一段的音量，0 到 1 之外由显示端截断。
    func take(_ buffer: AVAudioPCMBuffer) -> CGFloat {
        lock.withLock {
            if let file {
                do { try file.write(from: buffer) } catch { broken = true; self.file = nil }
            }
            if let send { send(buffer) } else { waiting.append(buffer) }
        }
        guard let samples = buffer.floatChannelData?.pointee, buffer.frameLength > 0 else { return 0 }
        var rms: Float = 0
        vDSP_rmsqv(samples, 1, &rms, vDSP_Length(buffer.frameLength))
        return CGFloat((20 * log10(max(0.00001, rms)) + 55) / 45)
    }

    func connect(_ next: @escaping (AVAudioPCMBuffer) -> Void) {
        lock.withLock {
            waiting.forEach(next)
            waiting = []
            send = next
        }
    }

    /// 释放文件对象才会写完 m4a 的索引。
    func close() { lock.withLock { file = nil } }
}

/// 对话输入和备忘录共用的语音输入。update 的文字始终是本次录音的全文，最后一次回调的 Bool 为 true。
@MainActor
final class SpeechInput {
    private let engine = AVAudioEngine()
    private var generation = UUID()
    /// 本次录音。停止收音后仍保留到识别交完，识别器还没接好的声音也在里面。
    private var tap: AudioTap?
    private(set) var recording = false
    /// 来电或切换耳机后系统会停掉引擎，需要收尾后由本人重新开始。
    var stalled: Bool { recording && !engine.isRunning }
    private var saving = false
    /// 只用本机识别，不把声音发给联网服务。
    private var local = false
    private var hints: [String] = []
    private var attached = false
    private var heard = ""
    private var words = SpeechText()
    private var update: ((String?, Bool, Error?) -> Void)?
    private var recognizer: SFSpeechRecognizer?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var recognition: SFSpeechRecognitionTask?
    private var analyzer: SpeechAnalyzer?
    private var input: AsyncStream<AnalyzerInput>.Continuation?
    private var reader: Task<Void, Never>?
    /// 最近一次原声是否完整写入，停止收音后可读。
    private(set) var clipIntact = true

    /// 传入 url 时同时保存原声。此时识别不可用也继续录音，原因经 update 给出。
    /// local 为真时只用本机识别，hints 是容易听错的词。
    func begin(saving url: URL? = nil, local: Bool = false, hints: [String] = [], level: @escaping @MainActor (CGFloat) -> Void,
               update: @escaping (String?, Bool, Error?) -> Void) async throws {
        cancel()
        let id = UUID()
        generation = id
        let access = await withCheckedContinuation { resume in
            SFSpeechRecognizer.requestAuthorization { resume.resume(returning: $0) }
        }
        guard generation == id else { throw CancellationError() }
        guard access == .authorized || url != nil, await AVAudioApplication.requestRecordPermission() else {
            throw ServiceError(url == nil ? "请在系统设置中允许麦克风和语音识别" : "请在系统设置中允许使用麦克风")
        }
        // 刚关掉权限弹窗时应用可能还没回到活跃状态，只排除后台。
        guard generation == id, UIApplication.shared.applicationState != .background else { throw CancellationError() }
        let session = AVAudioSession.sharedInstance()
        // 只做识别时用测量模式，保存原声时保留系统的增益处理。
        try session.setCategory(.record, mode: url == nil ? .measurement : .default)
        try session.setActive(true)
        let node = engine.inputNode
        let format = node.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            deactivate()
            throw ServiceError("没有可用的麦克风")
        }
        let tap: AudioTap
        do { tap = try AudioTap(format, saving: url) } catch { deactivate(); throw error }
        self.tap = tap
        self.update = update
        self.local = local
        self.hints = hints
        saving = url != nil
        node.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in
            let value = tap.take(buffer)
            Task { @MainActor in level(value) }
        }
        recording = true
        engine.prepare()
        do { try engine.start() } catch { cancel(); throw error }
        if access != .authorized {
            fail(ServiceError("未开启语音识别"))
        } else if !(await dictate(id, tap, format)) {
            guard generation == id else { throw CancellationError() }
            do { try recognize(id, tap) } catch {
                guard saving else { cancel(); throw error }
                fail(error)
            }
        }
        guard generation == id else { throw CancellationError() }
        attached = true
        if !recording { endRecognition() }
    }

    /// 停止收音。识别交完剩下的内容后给出最后一次回调。
    func finish() {
        guard recording else { return }
        closeMicrophone()
        if attached { endRecognition() }
    }

    func cancel() {
        generation = UUID()
        closeMicrophone()
        recognition?.cancel()
        reader?.cancel()
        if let analyzer { Task { await analyzer.cancelAndFinishNow() } }
        detach()
        tap = nil
        heard = ""
        words = SpeechText()
        update = nil
        attached = false
        saving = false
    }

    private func detach() {
        recognition = nil
        request = nil
        recognizer = nil
        input?.finish()
        input = nil
        reader = nil
        analyzer = nil
    }

    private func deactivate() {
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func closeMicrophone() {
        guard recording, let tap else { return }
        recording = false
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
        tap.close()
        clipIntact = tap.intact
        deactivate()
    }

    private func endRecognition() {
        if let request { request.endAudio() }
        else if let analyzer {
            input?.finish()
            Task { try? await analyzer.finalizeAndFinishThroughEndOfInput() }
        } else { complete(nil) }
    }

    private func complete(_ error: Error?) {
        let report = update, text = heard
        cancel()
        report?(text.nilIfEmpty, true, error)
    }

    /// 正在保存原声时，识别出错只停止转写，录音继续。
    private func fail(_ error: Error) {
        guard saving, recording, let tap else { complete(error); return }
        detach()
        tap.connect { _ in }
        update?(heard.nilIfEmpty, false, error)
    }

    /// 系统听写模型在本机逐字出结果，停顿不影响前文。这台设备没装对应语言的模型时返回 false。
    private func dictate(_ id: UUID, _ tap: AudioTap, _ natural: AVAudioFormat) async -> Bool {
        guard let locale = await DictationTranscriber.supportedLocale(equivalentTo: .current),
              await DictationTranscriber.installedLocales.contains(where: { $0.identifier(.bcp47) == locale.identifier(.bcp47) }),
              (try? await AssetInventory.reserve(locale: locale)) != nil else { return false }
        let module = DictationTranscriber(locale: locale, contentHints: [], transcriptionOptions: [.punctuation],
                                          reportingOptions: [.volatileResults, .frequentFinalization], attributeOptions: [])
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module], considering: natural),
              let converter = AVAudioConverter(from: natural, to: format) else { return false }
        converter.primeMethod = .none
        let analyzer = SpeechAnalyzer(modules: [module])
        if !hints.isEmpty {
            let context = AnalysisContext()
            context.contextualStrings[.general] = hints
            try? await analyzer.setContext(context)
        }
        let (stream, input) = AsyncStream<AnalyzerInput>.makeStream()
        do { try await analyzer.start(inputSequence: stream) } catch { return false }
        guard generation == id else {
            await analyzer.cancelAndFinishNow()
            return false
        }
        self.analyzer = analyzer
        self.input = input
        reader = Task { [weak self] in
            var settled = ""
            do {
                for try await result in module.results {
                    let part = String(result.text.characters)
                    if result.isFinal { settled += part }
                    guard let self, generation == id else { return }
                    heard = settled + (result.isFinal ? "" : part)
                    update?(heard.nilIfEmpty, false, nil)
                }
                guard let self, generation == id else { return }
                complete(nil)
            } catch {
                guard let self, generation == id else { return }
                fail(error)
            }
        }
        let ratio = format.sampleRate / natural.sampleRate
        tap.connect { buffer in
            let size = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 16
            guard let next = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: size) else { return }
            var used = false
            converter.convert(to: next, error: nil) { _, status in
                if used { status.pointee = .noDataNow; return nil }
                used = true
                status.pointee = .haveData
                return buffer
            }
            if next.frameLength > 0 { input.yield(AnalyzerInput(buffer: next)) }
        }
        return true
    }

    /// 系统识别。优先离线，离线模型不可用时改为联网。
    private func recognize(_ id: UUID, _ tap: AudioTap, offline: Bool = true) throws {
        guard let recognizer = SFSpeechRecognizer(locale: .current), recognizer.isAvailable else {
            throw ServiceError("系统语音识别暂时不可用")
        }
        guard !local || recognizer.supportsOnDeviceRecognition else {
            throw ServiceError("这台设备还没有离线听写，请先在系统设置的键盘里打开听写")
        }
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.contextualStrings = hints
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        request.requiresOnDeviceRecognition = offline && recognizer.supportsOnDeviceRecognition
        self.recognizer = recognizer
        self.request = request
        let began = Date()
        recognition = recognizer.recognitionTask(with: request) { [weak self] result, error in
            let text = result?.bestTranscription.formattedString ?? ""
            let done = result?.isFinal == true || error != nil
            let ended = done || result?.speechRecognitionMetadata != nil
            Task { @MainActor in
                guard let self, self.generation == id, self.request === request else { return }
                self.words.take(text, ended: ended)
                self.heard = self.words.value
                guard done else { self.update?(self.heard.nilIfEmpty, false, nil); return }
                // 麦克风还开着就接着识别。联网识别每段约一分钟，离线识别久未说话也会自行结束。
                let retry = !self.local && request.requiresOnDeviceRecognition && error != nil && self.heard.isEmpty
                if self.recording, retry || began.timeIntervalSinceNow < -5 {
                    do {
                        try self.recognize(id, tap, offline: offline && !retry)
                        self.update?(self.heard.nilIfEmpty, false, nil)
                        return
                    } catch { self.fail(error); return }
                }
                if let error { self.fail(error) } else { self.complete(nil) }
            }
        }
        tap.connect { request.append($0) }
    }
}
