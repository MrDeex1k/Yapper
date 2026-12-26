import Foundation

/// Temporary copies of files. They never outlive the session that needed them.
final class LocalFiles {
    private static let keptImageBytes: Int64 = 64 * 1024 * 1024
    private let directory: URL
    /// Ordered from the least to the most recently shown image.
    private var images: [(id: String, bytes: Int64)] = []

    init(cache: String) {
        directory = URL(filePath: cache, directoryHint: .isDirectory).appending(path: "attachments", directoryHint: .isDirectory)
        clear()
    }

    func clear() {
        images = []
        try? FileManager.default.removeItem(at: directory)
    }

    /// A failure to make the directory shows up when the app writes to the file.
    func create() -> String {
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory.appending(path: UUID().uuidString).path(percentEncoded: false)
    }

    /// Keeps the name of the file, because the system uses it in the folder that the person chooses.
    func createNamed(_ name: String) -> String {
        let parent = URL(filePath: create(), directoryHint: .isDirectory)
        try? FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
        let safe = name.replacing("/", with: "_")
        return parent.appending(path: ["", ".", ".."].contains(safe) ? "file" : safe).path(percentEncoded: false)
    }

    func remove(_ path: String) { try? FileManager.default.removeItem(atPath: path) }

    /// Removes the directory that `createNamed` made, together with the file.
    func removeNamed(_ path: String) {
        let parent = URL(filePath: path).deletingLastPathComponent()
        if parent.deletingLastPathComponent().standardizedFileURL == directory.standardizedFileURL {
            remove(parent.path(percentEncoded: false))
        }
    }

    func size(_ path: String) -> Int64? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: path),
              attributes[.type] as? FileAttributeType == .typeRegular else { return nil }
        return (attributes[.size] as? NSNumber)?.int64Value
    }

    private func imagePath(_ id: String) -> String { directory.appending(path: "image-" + pathSegment(id)).path(percentEncoded: false) }

    func image(_ id: String) -> String? {
        guard let index = images.firstIndex(where: { $0.id == id }) else { return nil }
        let kept = images.remove(at: index)
        // The system can empty the cache of an app at any time.
        guard size(imagePath(id)) == kept.bytes else { return nil }
        images.append(kept)
        return imagePath(id)
    }

    func keepImage(_ id: String, _ path: String) throws -> String {
        let target = imagePath(id)
        remove(target)
        try FileManager.default.moveItem(atPath: path, toPath: target)
        images.removeAll { $0.id == id }
        images.append((id, size(target) ?? 0))
        while images.count > 1 && images.map(\.bytes).reduce(0, +) > Self.keptImageBytes {
            remove(imagePath(images.removeFirst().id))
        }
        return target
    }
}
