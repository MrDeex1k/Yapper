import Foundation

// Run against a disposable, open-admission loopback server. Keep the two test identities in memory.
final class SmokeStore: CredentialStore {
    var secrets: [String: String] = [:]
    var settings: [String: String] = [:]
    func readSecret(key: String) -> String? { secrets[key] }
    func saveSecret(key: String, value: String) -> Bool { secrets[key] = value; return true }
    func removeSecret(key: String) { secrets.removeValue(forKey: key) }
    func readSetting(key: String) -> String? { settings[key] }
    func saveSetting(key: String, value: String) { settings[key] = value }
}

@main @MainActor
enum CommunitySmoke {
    struct Failure: Error { let step: String }

    static func wait(_ step: String, until ready: () -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(15))
        while !ready() {
            guard ContinuousClock.now < deadline else { throw Failure(step: step) }
            try await Task.sleep(for: .milliseconds(40))
        }
    }

    /// Sends an image and a larger file without text, reads both as another person and deletes them.
    static func files(_ author: CommunityClient, _ reader: CommunityClient) async throws {
        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")!
        let large = Data((0..<3_000_000).map { UInt8(truncatingIfNeeded: $0 &* 31 >> 3) })
        let chosen = [("pixel.png", png), ("raport ż.bin", large)]
        let picked = chosen.map { PickedFile(name: $0.0, size: Int64($0.1.count)) }
        guard author.addFiles(chosen: picked + picked + picked).count == maxFiles, author.state.error == "tooManyFiles"
        else { throw Failure(step: "at most four files") }
        for file in author.state.files { author.removeFile(key: file.key) }
        let huge = author.addFiles(chosen: [PickedFile(name: "huge.iso", size: maxFileBytes + 1), PickedFile(name: "gone.txt", size: 1)])
        author.failFile(key: huge[1])
        guard author.state.files.map(\.error) == ["attachment_too_large", "fileUnreadable"], !canSend("text", author.state.files)
        else { throw Failure(step: "unusable files block sending") }
        for key in huge { author.removeFile(key: key) }

        for (key, file) in zip(author.addFiles(chosen: picked), chosen) {
            let path = author.newLocalFile()
            try file.1.write(to: URL(filePath: path))
            author.provideFile(key: key, path: path)
        }
        try await wait("uploaded files") { canSend("", author.state.files) }
        author.send(body: "") { _ in }
        try await wait("peer received files") { reader.state.messages?.last?.attachments.map(\.name) == chosen.map(\.0) && !author.state.sending }
        guard author.state.files.isEmpty, let message = reader.state.messages?.last, message.body.isEmpty,
              message.attachments[0].image?.width == 1, message.attachments[1].image == nil else { throw Failure(step: "file details") }

        guard let shown = try await reader.image(attachment: message.attachments[0]),
              FileManager.default.fileExists(atPath: shown) else { throw Failure(step: "image content") }
        var saved: String?
        reader.download(attachment: message.attachments[1]) { saved = $0 }
        guard reader.state.received(message.attachments[1].id) == 0 else { throw Failure(step: "download progress") }
        try await wait("downloaded file") { reader.state.downloads.isEmpty }
        guard let saved, URL(filePath: saved).lastPathComponent == chosen[1].0, try Data(contentsOf: URL(filePath: saved)) == large
        else { throw Failure(step: "downloaded content") }
        reader.removeDownload(path: saved)
        guard !FileManager.default.fileExists(atPath: saved) else { throw Failure(step: "temporary copy removed") }

        guard let own = author.state.messages?.last(where: { $0.id == message.id }) else { throw Failure(step: "own files") }
        author.delete(message: own)
        try await wait("peer received deletion of files") { reader.state.messages?.contains { $0.id == own.id } == false && !author.state.busy }
        reader.download(attachment: message.attachments[1]) { _ in }
        try await wait("deleted file refused") { reader.state.downloads.isEmpty }
        guard reader.state.error != nil else { throw Failure(step: "deleted file refused") }
    }

    static func main() async throws {
        guard CommandLine.arguments.count >= 2,
              let url = URL(string: CommandLine.arguments[1]), ["127.0.0.1", "localhost"].contains(url.host)
        else { throw Failure(step: "Pass the URL of a disposable loopback fixture") }
        guard (try? CommunityTransport.origin(url.absoluteString, debugLoopback: false)) == nil,
              (try? CommunityTransport.origin("https://user:pw@example.org", debugLoopback: false)) == nil,
              try CommunityTransport.origin(" Example.org:443/ ", debugLoopback: false) == "https://example.org",
              validChatMessage(String(repeating: "🙂", count: 2000)), !validChatMessage(String(repeating: "🙂", count: 2001)),
              !validChatMessage("a\u{1}b") else { throw Failure(step: "Origin and Unicode contract") }
        let microphone = MicrophoneIntent()
        microphone.update(enabled: true)
        microphone.interrupt(now: 0, live: true)
        microphone.interrupt(now: 5_000, live: false)
        guard !microphone.enabled, microphone.resume(now: 10_000), !microphone.resume(now: 10_000) else { throw Failure(step: "Microphone returns once after a short gap") }
        microphone.update(enabled: true)
        microphone.interrupt(now: 0, live: true)
        guard !microphone.resume(now: 10_001) else { throw Failure(step: "Microphone stays muted after a long gap") }
        microphone.update(enabled: true)
        microphone.interrupt(now: 0, live: true)
        microphone.update(enabled: false)
        guard !microphone.resume(now: 1) else { throw Failure(step: "A mute during the gap stays") }

        guard fileSize(1023, "en") == "1023 B", fileSize(1536, "pl") == "1,5 KB", fileSize(maxFileBytes, "en") == "100 MB",
              storageLimit("0,5") == 1 << 29, storageLimit("0") == 0, storageLimit("-1") == nil, storageLimit("five") == nil,
              !canSend(" ", []) else { throw Failure(step: "File sizes and limits") }

        let folder = URL.temporaryDirectory.appending(path: "yapper-smoke-" + UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        // Each client empties its cache directory when it starts.
        func client(_ store: SmokeStore, _ cache: String) -> CommunityClient {
            CommunityClient(store: store, debugLoopback: true, cacheDirectory: folder.appending(path: cache).path(percentEncoded: false))
        }
        let store = SmokeStore()
        let author = client(store, "author")
        let reader = client(SmokeStore(), "reader")
        let suffix = String(UUID().uuidString.prefix(8))
        for (index, client) in [author, reader].enumerated() {
            client.connect(address: url.absoluteString)
            try await wait("server selection") { client.state.installation != nil && !client.state.busy }
            client.join(nickname: "Mac-\(index)-\(suffix)", invitation: "")
            try await wait("guest history and event connection") { client.state.connected && client.state.messages != nil && !client.state.busy }
        }
        let text = "macOS smoke \(suffix)"
        guard let channel = author.state.channel else { throw Failure(step: "default channel") }
        author.saveDraft(channelId: channel.id, body: text)
        var shownAtOnce = false
        author.send(body: text) { _ in shownAtOnce = author.state.messages?.contains { $0.body == text } == true }
        try await wait("peer received message") { reader.state.messages?.contains { $0.body == text } == true && !author.state.sending }
        guard shownAtOnce, author.draft(channelId: channel.id).isEmpty else { throw Failure(step: "sent message shown and draft cleared") }
        if let other = author.state.membership?.channels.first(where: { $0.kind == "text" && $0.id != channel.id }) {
            author.saveDraft(channelId: channel.id, body: "kept")
            author.select(channel: other)
            guard author.draft(channelId: other.id).isEmpty else { throw Failure(step: "separate drafts") }
            try await wait("other channel history") { author.state.messages != nil }
            author.select(channel: channel)
            guard author.state.messages?.contains(where: { $0.body == text }) == true, author.draft(channelId: channel.id) == "kept"
            else { throw Failure(step: "visited channel shown from memory") }
        }
        guard let original = author.state.messages?.first(where: { $0.body == text }) else { throw Failure(step: "author timeline") }
        author.edit(message: original, body: text + " edited") { _ in }
        try await wait("peer received edit") { reader.state.messages?.contains { $0.id == original.id && $0.body == text + " edited" } == true && !author.state.busy }
        author.delete(message: original)
        try await wait("peer received deletion") { reader.state.messages?.contains { $0.id == original.id } == false && !author.state.busy }
        try await files(author, reader)
        let identity = author.state.membership?.participant.id
        author.networkAvailable()
        guard !author.state.connected else { throw Failure(step: "new network replaces the connection") }
        try await wait("events after a network change") { author.state.connected }
        let restarted = client(store, "restarted")
        restarted.resume()
        try await wait("last server opened with the same identity") { restarted.state.membership?.participant.id == identity && restarted.state.connected && !restarted.state.busy }
        restarted.switchServer()
        restarted.resume()
        guard !restarted.state.busy else { throw Failure(step: "a left server is not opened again") }
        author.switchServer()
        author.connect(address: url.absoluteString)
        try await wait("same identity restored") { author.state.membership?.participant.id == identity && author.state.connected && !author.state.busy }
        if CommandLine.arguments.contains("--watch") {
            var seen = ""
            for tick in 0..<Int.max {
                let line = "connected=\(author.state.connected) problem=\(author.state.connectionProblem ?? "-") error=\(author.state.error ?? "-") messages=\(author.state.messages?.count ?? -1)"
                if line != seen { print(tick, line); fflush(stdout); seen = line }
                try await Task.sleep(for: .seconds(1))
            }
        }
        author.switchServer()
        reader.switchServer()
        print("Passed origin, message validation, two guest admissions, live create/edit/delete, files and images, drafts, channel memory, reconnection, and session restoration.")
    }
}
