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

        let store = SmokeStore()
        let author = CommunityClient(store: store, debugLoopback: true)
        let reader = CommunityClient(store: SmokeStore(), debugLoopback: true)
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
        let identity = author.state.membership?.participant.id
        author.networkAvailable()
        guard !author.state.connected else { throw Failure(step: "new network replaces the connection") }
        try await wait("events after a network change") { author.state.connected }
        let restarted = CommunityClient(store: store, debugLoopback: true)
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
        print("Passed origin, message validation, two guest admissions, live create/edit/delete, drafts, channel memory, reconnection, and session restoration.")
    }
}
