import CryptoKit
import Darwin
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum LifeQueue {
    static func folder() throws -> URL {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "lifeGroup") as? String,
              let container = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw CocoaError(.fileNoSuchFile) }
        var directory = container.appendingPathComponent("pending", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        var properties = URLResourceValues()
        properties.isExcludedFromBackup = true
        try directory.setResourceValues(properties)
        return directory
    }

    static func image(_ data: Data) throws -> LifeUpload {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let type = CGImageSourceGetType(source),
              let ext = UTType(type as String)?.preferredFilenameExtension?.lowercased(),
              ["png", "jpg", "jpeg", "gif", "webp", "heic", "heif"].contains(ext)
        else { throw CocoaError(.fileReadCorruptFile) }
        return LifeUpload(name: "图片." + ext, content: data.base64EncodedString())
    }

    // NSFileCoordinator 只覆盖同步回调。跨宿主提交期间保留文件锁，进程退出时由系统释放。
    final class Reservation: Sendable {
        let directory: URL
        private let descriptor: Int32

        fileprivate init(_ directory: URL) throws {
            let path = directory.appendingPathComponent("historyLock").path
            let fd = Darwin.open(path, O_CREAT | O_RDWR | O_EXLOCK | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC, 0o600)
            guard fd >= 0 else { throw CocoaError(.fileLocking) }
            self.directory = directory
            descriptor = fd
        }

        deinit { Darwin.close(descriptor) }

        func clear() throws {
            let epoch = directory.appendingPathComponent("generation")
            try Data(UUID().uuidString.utf8).write(to: epoch, options: [.atomic, .completeFileProtection])
            for file in try LifeQueue.targets(directory) {
                try FileManager.default.removeItem(at: file)
            }
        }
    }

    private static func coordinated<T>(_ block: (URL) throws -> T) throws -> T {
        var failure: NSError?
        var result: Result<T, Error>?
        NSFileCoordinator().coordinate(writingItemAt: try folder(), options: .forMerging, error: &failure) { directory in
            result = Result {
                let lock = try Reservation(directory)
                return try withExtendedLifetime(lock) { try block(directory) }
            }
        }
        if let failure { throw failure }
        guard let result else { throw CocoaError(.fileWriteUnknown) }
        return try result.get()
    }

    private static func generation(_ directory: URL) throws -> Data {
        let epoch = directory.appendingPathComponent("generation")
        if !FileManager.default.fileExists(atPath: epoch.path) {
            try Data(UUID().uuidString.utf8).write(to: epoch, options: [.atomic, .completeFileProtection])
        }
        return try Data(contentsOf: epoch)
    }

    static func begin() throws -> Data { try coordinated(generation) }

    static func publish(_ overview: LifeOverview, token: Data) throws -> Bool {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        let bytes = try encoder.encode(overview)
        return try coordinated { directory in
            guard try generation(directory) == token else { return false }
            let url = directory.appendingPathComponent("overview.json")
            if (try? Data(contentsOf: url)) == bytes { return false }
            try bytes.write(to: url, options: [.atomic, .completeFileProtection])
            return true
        }
    }

    static func enqueue(_ token: Data, text: String?, upload: LifeUpload?) throws {
        let id = UUID().uuidString
        let pending = LifeCommand(action: "suggest", requestId: id, text: text, upload: upload, origin: "share")
        let data = try JSONEncoder().encode(pending)
        try coordinated { directory in
            guard try generation(directory) == token else { throw CocoaError(.userCancelled) }
            let url = directory.appendingPathComponent(id).appendingPathExtension("json")
            try data.write(to: url, options: [.atomic, .completeFileProtection])
        }
    }

    static func confirm(_ command: LifeCommand, at url: URL) throws {
        let data = try JSONEncoder().encode(command)
        try coordinated { directory in
            let file = directory.appendingPathComponent(url.lastPathComponent)
            guard FileManager.default.fileExists(atPath: file.path) else { throw CocoaError(.fileNoSuchFile) }
            try data.write(to: file, options: [.atomic, .completeFileProtection])
        }
    }

    static func pending() throws -> [URL] {
        let list = try FileManager.default.contentsOfDirectory(at: folder(), includingPropertiesForKeys: [.creationDateKey])
        return list.filter { $0.pathExtension == "json" && UUID(uuidString: $0.deletingPathExtension().lastPathComponent) != nil }
            .sorted { left, right in
                let a = try? left.resourceValues(forKeys: [.creationDateKey]).creationDate
                let b = try? right.resourceValues(forKeys: [.creationDateKey]).creationDate
                return (a ?? .distantPast) < (b ?? .distantPast)
            }
    }

    static func remove(_ url: URL) throws {
        try coordinated { directory in
            try FileManager.default.removeItem(at: directory.appendingPathComponent(url.lastPathComponent))
        }
    }

    struct Snapshot: Encodable, Equatable {
        let stamp: String
        let pending: Int
        let overview: Int
    }

    private static func targets(_ directory: URL) throws -> [URL] {
        try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .filter { $0.lastPathComponent == "overview.json" ||
                ($0.pathExtension == "json" && UUID(uuidString: $0.deletingPathExtension().lastPathComponent) != nil) }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    private static func snapshot(_ directory: URL) throws -> Snapshot {
        var digest = SHA256()
        digest.update(data: try generation(directory))
        let files = try targets(directory)
        for file in files {
            digest.update(data: Data(file.lastPathComponent.utf8))
            digest.update(data: Data(SHA256.hash(data: try Data(contentsOf: file, options: .mappedIfSafe))))
        }
        let overview = files.contains { $0.lastPathComponent == "overview.json" } ? 1 : 0
        return Snapshot(stamp: Data(digest.finalize()).base64EncodedString(),
                        pending: files.count - overview, overview: overview)
    }

    static func snapshot() throws -> Snapshot { try coordinated(snapshot) }

    static func reserve(_ expected: Snapshot) throws -> Reservation {
        let lock = try Reservation(folder())
        guard try snapshot(lock.directory) == expected else { throw CocoaError(.fileWriteFileExists) }
        return lock
    }
}
