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

    /// Asks a question, votes as another person and closes the poll.
    static func polls(_ author: CommunityClient, _ reader: CommunityClient, suffix: String) async throws {
        guard plainLine("a\u{2028}b\u{2029}c") == "a b c", plainLine("a\r\nb") == "a b",
              pollProblem(" ", ["a", "b"]) == "invalid_message", pollProblem("a?", ["Bar", " ", " bar "]) == "pollDuplicate",
              pollProblem("a?", ["a", ""]) == "invalid_message", pollProblem("a?", ["a\tb", "a b"]) == "pollDuplicate",
              pollProblem("a?", (0...maxPollOptions).map(String.init)) == "invalid_message",
              pollProblem(String(repeating: "🙂", count: maxPollQuestion), ["a", String(repeating: "ż", count: maxPollOption)]) == nil,
              pollProblem("a?", ["a", String(repeating: "ż", count: maxPollOption + 1)]) == "invalid_message"
        else { throw Failure(step: "poll limits") }
        func request(_ form: String, _ option: String) -> PollRequest {
            PollRequest(form: form, channelId: "general", question: "a?", options: ["a", option])
        }
        guard request("form", "b").repeats(request("form", "b")), !request("form", "b").repeats(request("form", "c")),
              !request("another form", "b").repeats(request("form", "b")) else { throw Failure(step: "poll request of a discarded form") }

        var refused: Bool?
        author.sendPoll(form: "form", question: "a?", options: ["a", "A"]) { refused = !$0 }
        try await wait("refused poll") { refused != nil && !author.state.sending }
        guard refused == true, author.state.error == "pollDuplicate" else { throw Failure(step: "refused poll") }

        guard let channel = author.state.channel, let member = reader.state.membership?.participant else { throw Failure(step: "poll channel") }
        let draft = author.draft(channelId: channel.id)
        let question = "Pizza \(suffix)?"
        var shownAtOnce = false
        author.sendPoll(form: "form", question: " \(question) ", options: ["Da\tGrasso", "", " Bar ", "Dom"]) { _ in
            shownAtOnce = author.state.messages?.last?.body == question
        }
        func shown(_ client: CommunityClient) -> Message? { client.state.messages?.last { $0.body == question } }
        func answers(_ client: CommunityClient) -> [String] { shown(client)?.poll?.options.map { $0.who(limit: .max) } ?? [] }
        try await wait("peer received poll") { shown(reader) != nil && !author.state.sending }
        guard shownAtOnce, author.draft(channelId: channel.id) == draft, let message = shown(reader),
              message.poll?.options.map(\.text) == ["Da Grasso", "Bar", "Dom"], message.poll?.votes == 0 else { throw Failure(step: "poll details") }

        // The second click of a double click is not a change of mind.
        reader.toggleVote(message: message, option: 0)
        try await wait("first vote") { answers(author) == [member.nickname, "", ""] && answers(reader) == answers(author) }
        reader.toggleVote(message: message, option: 0)
        reader.toggleVote(message: message, option: 2)
        try await wait("second vote") { answers(author) == [member.nickname, "", member.nickname] && answers(reader) == answers(author) }
        guard shown(author)?.poll?.votes == 2, shown(author)?.poll?.people == 1 else { throw Failure(step: "votes and people") }
        try await Task.sleep(for: .milliseconds(600))
        reader.toggleVote(message: message, option: 0)
        try await wait("withdrawn vote") { answers(author) == ["", "", member.nickname] }

        author.closePoll(message: message)
        try await wait("closed poll") { shown(reader)?.poll?.closedAt != nil && !author.state.busy }
        do {
            try await reader.request("/api/v1/channels/\(channel.id)/messages/\(message.id)/votes", body: ["option": 1, "active": true])
            throw Failure(step: "vote after closing")
        } catch let error as ServiceError where error.code == "poll_closed" {}
        guard answers(reader) == ["", "", member.nickname] else { throw Failure(step: "votes stay after closing") }
    }

    /// Sends one message and repeats it while the server limits the rate.
    static func write(_ body: String, to channel: Channel, as author: CommunityClient) async throws {
        while true {
            do {
                try await author.request("/api/v1/channels/\(channel.id)/messages",
                                         body: ["body": body, "requestId": UUID().uuidString.lowercased(), "attachments": [String]()])
                return
            } catch let error as ServiceError where error.status == 429 { try await Task.sleep(for: .seconds(1)) }
        }
    }

    /// Whether the server still counts the channel as unread for this person.
    static func unread(_ channel: Channel, for reader: CommunityClient) async throws -> Bool {
        try await JSONDecoder().decode(Membership.self, from: reader.request("/api/v1/me")).unread?.contains(channel.id) == true
    }

    /// Finds an old message in another channel, reads from it to the newest one and returns to the live history.
    static func search(_ author: CommunityClient, _ reader: CommunityClient, home: Channel, archive: Channel, suffix: String) async throws {
        let needle = "Zażółć \(suffix)"
        try await write(needle, to: archive, as: author)
        for index in 1...130 { try await write("row \(index) \(suffix)", to: archive, as: author) }
        try await wait("unread mark of the other channel") { reader.state.unread.contains(archive.id) }

        reader.search(query: " a ", channelId: nil)
        guard reader.state.search.error == "searchHint", !reader.state.search.loading else { throw Failure(step: "short query") }
        reader.search(query: "+++", channelId: nil)
        try await wait("query without words") { !reader.state.search.loading }
        guard reader.state.search.error == "searchHint" else { throw Failure(step: "query without words") }
        reader.search(query: "row 1 \(suffix)", channelId: home.id)
        reader.search(query: "zazolc \(suffix)", channelId: nil)
        try await wait("search results") { !reader.state.search.loading }
        guard reader.state.search.results.count == 1, let found = reader.state.search.results.first, found.channelId == archive.id,
              found.excerpt.contains(where: { $0.match && $0.text == "Zażółć" }) else { throw Failure(step: "last search wins and marks the match") }
        reader.search(query: "row \(suffix)", channelId: archive.id)
        try await wait("first page of results") { !reader.state.search.loading }
        let firstPage = reader.state.search.results.count
        guard firstPage > 0, reader.state.search.before != 0 else { throw Failure(step: "more results exist") }
        reader.searchMore()
        try await wait("next page of results") { !reader.state.search.loadingMore }
        let rows = reader.state.search.results
        guard rows.count > firstPage, Set(rows.map(\.messageId)).count == rows.count else { throw Failure(step: "next page of results") }

        // The second chosen result wins, although the first one was asked for earlier.
        reader.openMessage(channelId: archive.id, sequence: found.sequence + 70)
        reader.openMessage(channelId: archive.id, sequence: found.sequence)
        try await wait("window around the message") { reader.state.messages?.contains { $0.body == needle } == true && !reader.state.catchingUp }
        guard reader.state.channel?.id == archive.id, reader.state.openedWindow, reader.state.hasNewer, reader.state.targetSequence == found.sequence,
              reader.state.messages?.contains(where: { $0.body == "row 70 \(suffix)" }) == false else { throw Failure(step: "second result wins") }
        let window = reader.state.messages?.count
        reader.openMessage(channelId: archive.id, sequence: found.sequence + 1)
        guard reader.state.messages?.count == window, reader.state.targetSequence == found.sequence + 1 else { throw Failure(step: "loaded message needs no request") }

        // An old window reports nothing as read, and new messages do not enter it.
        try await write("live \(suffix)", to: archive, as: author)
        try await wait("mark for a newer message") { reader.state.newerArrived }
        try await Task.sleep(for: .seconds(1.5))
        guard reader.state.messages?.contains(where: { $0.body == "live \(suffix)" }) == false, reader.state.unread.contains(archive.id),
              try await unread(archive, for: reader) else { throw Failure(step: "old window keeps the channel unread") }

        // Messages sent while the last pages load must not get lost.
        let writing = Task { for index in 1...20 { try await write("late \(index) \(suffix)", to: archive, as: author) } }
        while reader.state.hasNewer {
            reader.loadNewer()
            try await wait("newer page") { !reader.state.loadingNewer }
            guard reader.state.error == nil else { throw Failure(step: "newer page") }
        }
        try await writing.value
        let expected = [needle] + (1...130).map { "row \($0) \(suffix)" } + ["live \(suffix)"] + (1...20).map { "late \($0) \(suffix)" }
        try await wait("complete history up to the newest message") {
            reader.state.messages?.map(\.body).filter { $0.hasSuffix(suffix) } == expected && !reader.state.catchingUp
        }
        guard !reader.state.newerArrived, !reader.state.unread.contains(archive.id) else { throw Failure(step: "read to the end") }
        try await Task.sleep(for: .seconds(2))
        guard try await !unread(archive, for: reader) else { throw Failure(step: "reached end is reported as read") }

        // The window that reached the end is now the channel's history, so an old message is there at once.
        reader.select(channel: home)
        guard !reader.state.openedWindow, reader.state.targetSequence == nil else { throw Failure(step: "leaving ends the search position") }
        reader.openMessage(channelId: archive.id, sequence: found.sequence)
        guard reader.state.messages?.contains(where: { $0.body == needle }) == true, !reader.state.openedWindow else { throw Failure(step: "history kept") }
        let navigation = reader.state.navigation
        reader.backToNewest()
        guard reader.state.targetSequence == nil, reader.state.navigation > navigation, reader.state.messages?.last?.body == expected.last
        else { throw Failure(step: "back to the newest message") }

        // The author has only the newest page, so sending and choosing the open channel return from a window.
        author.openMessage(channelId: archive.id, sequence: found.sequence)
        try await wait("author's window") { author.state.messages?.contains { $0.body == needle } == true && !author.state.catchingUp }
        guard author.state.openedWindow else { throw Failure(step: "author's window") }
        author.select(channel: archive)
        guard !author.state.openedWindow, author.state.targetSequence == nil else { throw Failure(step: "choosing the open channel") }
        try await wait("author's newest page") { author.state.messages?.last?.body == expected.last }
        author.openMessage(channelId: archive.id, sequence: found.sequence)
        try await wait("author's second window") { author.state.messages?.contains { $0.body == needle } == true }
        author.send(body: "reply \(suffix)") { _ in }
        guard !author.state.openedWindow else { throw Failure(step: "sending returns to the newest message") }
        try await wait("reply in the live history") { author.state.messages?.last?.body == "reply \(suffix)" && !author.state.sending }

        // A deleted target shows its neighbours.
        let fresh = found.sequence
        author.openMessage(channelId: archive.id, sequence: fresh)
        try await wait("message to delete") { author.state.messages?.contains { $0.sequence == fresh } == true }
        guard let old = author.state.messages?.first(where: { $0.sequence == fresh }) else { throw Failure(step: "message to delete") }
        author.delete(message: old)
        try await wait("deleted in the window") { author.state.messages?.contains { $0.sequence == fresh } == false && !author.state.busy }
        author.backToNewest()
        author.openMessage(channelId: archive.id, sequence: fresh)
        try await wait("neighbours of a deleted message") { author.state.messages?.contains { $0.body == "row 1 \(suffix)" } == true }
        guard author.state.targetSequence == fresh, author.state.messages?.contains(where: { $0.sequence == fresh }) == false
        else { throw Failure(step: "neighbours of a deleted message") }
        author.select(channel: home)
        reader.select(channel: home)
        guard reader.state.search.channelId == home.id, reader.state.search.results.isEmpty else { throw Failure(step: "this channel means the open one") }
        reader.search(query: "live \(suffix)", channelId: nil)
        try await wait("results in all channels") { !reader.state.search.loading }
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
        try await polls(author, reader, suffix: suffix)
        guard let archive = author.state.membership?.channels.first(where: { $0.kind == "text" && !$0.archived && $0.id != channel.id })
        else { throw Failure(step: "a second text channel") }
        try await search(author, reader, home: channel, archive: archive, suffix: suffix)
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
        guard !reader.state.search.results.isEmpty else { throw Failure(step: "results stay until the server changes") }
        reader.switchServer()
        guard reader.state.search.query.isEmpty, reader.state.search.results.isEmpty else { throw Failure(step: "a left server forgets the search") }
        print("Passed origin, message validation, two guest admissions, live create/edit/delete, files and images, polls, drafts, channel memory, message search, reconnection, and session restoration.")
    }
}
