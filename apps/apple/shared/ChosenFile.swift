import CoreTransferable
import Foundation
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers
#if os(iOS)
import YapperShared
#endif

/// Something that the person picked, dropped or pasted. Its content is copied after its name is on screen.
struct ChosenFile {
    let name: String
    /// 0 if the system does not know it yet.
    var size: Int64 = 0
    /// Writes the content to a new file at this place.
    let copy: (URL) async throws -> Void

    init(url: URL) {
        let source = url.resolvingSymlinksInPath()
        name = url.lastPathComponent
        let access = source.startAccessingSecurityScopedResource()
        size = Int64((try? source.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0)
        if access { source.stopAccessingSecurityScopedResource() }
        copy = { target in try await Task.detached { try copyFile(source, to: target) }.value }
    }

    init(name: String, data: Data) {
        self.name = name
        size = Int64(data.count)
        copy = { try data.write(to: $0) }
    }

    init(photo: PhotosPickerItem) {
        name = fileName(nil, PhotoFile.type(among: photo.supportedContentTypes))
        copy = { target in
            guard let file = try await photo.loadTransferable(type: PhotoFile.self) else { throw CocoaError(.fileReadUnknown) }
            defer { file.remove() }
            try FileManager.default.moveItem(at: file.url, to: target)
        }
    }

    /// Text and web addresses are not files, unless a file holds them.
    init?(provider: NSItemProvider) {
        let types = provider.registeredTypeIdentifiers.compactMap { UTType($0) }
        guard let type = PhotoFile.shown.first(where: types.contains) ?? types.first(where: { $0.conforms(to: .data) }),
              provider.suggestedName != nil || !type.conforms(to: .text) && !type.conforms(to: .url) else { return nil }
        name = fileName(provider.suggestedName, type)
        copy = { target in
            try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
                _ = provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
                    // The system removes its file when this block ends.
                    done.resume(with: Result {
                        guard let url else { throw error ?? CocoaError(.fileReadUnknown) }
                        try copyFile(url, to: target)
                    })
                }
            }
        }
    }
}

/// A photo or video from the library. The first kinds are the ones that every client can show.
private struct PhotoFile: Transferable {
    static let shown: [UTType] = [.gif, .png, .webP, .jpeg]
    let url: URL

    static func type(among types: [UTType]) -> UTType? { shown.first(where: types.contains) ?? types.first }

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .gif, importing: keep)
        FileRepresentation(importedContentType: .png, importing: keep)
        FileRepresentation(importedContentType: .webP, importing: keep)
        FileRepresentation(importedContentType: .jpeg, importing: keep)
        FileRepresentation(importedContentType: .data, importing: keep)
    }

    @Sendable private static func keep(_ received: ReceivedTransferredFile) throws -> PhotoFile {
        let target = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try copyFile(received.file, to: target)
        return PhotoFile(url: target)
    }

    func remove() { try? FileManager.default.removeItem(at: url) }
}

private func fileName(_ suggested: String?, _ type: UTType?) -> String {
    let name = suggested ?? (type?.conforms(to: .image) == true ? "image" : type?.conforms(to: .movie) == true ? "video" : "file")
    guard let type, let ending = type.preferredFilenameExtension,
          UTType(filenameExtension: (name as NSString).pathExtension)?.conforms(to: type) != true else { return name }
    return name + "." + ending
}

/// Copies only the content, because a copied lock or permission would keep the file in the cache forever.
private func copyFile(_ source: URL, to target: URL) throws {
    let access = source.startAccessingSecurityScopedResource()
    defer { if access { source.stopAccessingSecurityScopedResource() } }
    var problem: NSError?
    var result = Result<Void, Error> { throw CocoaError(.fileReadUnknown) }
    // Coordination also downloads a file that is still only in iCloud.
    NSFileCoordinator().coordinate(readingItemAt: source, options: [], error: &problem) { url in
        result = Result {
            guard try url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true,
                  FileManager.default.createFile(atPath: target.path(percentEncoded: false), contents: nil)
            else { throw CocoaError(.fileReadUnknown) }
            let input = try FileHandle(forReadingFrom: url)
            defer { try? input.close() }
            let output = try FileHandle(forWritingTo: target)
            defer { try? output.close() }
            var total: Int64 = 0
            // One byte over the limit is enough to refuse the file.
            while total <= maxFileBytes, let part = try input.read(upToCount: 1024 * 1024), !part.isEmpty {
                try output.write(contentsOf: part)
                total += Int64(part.count)
            }
        }
    }
    if let problem { throw problem }
    try result.get()
}

extension CommunityModel {
    func add(_ files: [ChosenFile]) {
        guard !files.isEmpty else { return }
        let keys = client.addFiles(chosen: files.map { PickedFile(name: $0.name, size: $0.size) })
        for (key, file) in zip(keys, files) where file.size <= maxFileBytes {
            let path = client.newLocalFile()
            Task {
                do {
                    try await file.copy(URL(filePath: path))
                    client.provideFile(key: key, path: path)
                } catch {
                    try? FileManager.default.removeItem(atPath: path)
                    client.failFile(key: key)
                }
            }
        }
    }

    /// Files from the Finder and other apps arrive as their address, content from the web as data.
    func add(_ providers: [NSItemProvider]) {
        Task {
            var files: [ChosenFile] = []
            for provider in providers {
                if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                    let url = await withCheckedContinuation { (done: CheckedContinuation<URL?, Never>) in
                        _ = provider.loadObject(ofClass: URL.self) { url, _ in done.resume(returning: url) }
                    }
                    if let url, url.isFileURL { files.append(ChosenFile(url: url)) }
                } else if let file = ChosenFile(provider: provider) { files.append(file) }
            }
            add(files)
        }
    }
}
