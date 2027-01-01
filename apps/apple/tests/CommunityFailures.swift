import Foundation
import Network

/// Answers HTTP requests on loopback, so a test can refuse one or hold its answer back.
@MainActor
final class StubServer {
    struct Request { let path: String, body: [String: Any] }
    typealias Answer = (status: Int, json: String)

    private let listener: NWListener
    var answer: (Request) async -> Answer = { _ in (404, "{}") }
    var origin: String { "http://127.0.0.1:\(listener.port?.rawValue ?? 0)" }
    var ready: Bool { (listener.port?.rawValue ?? 0) != 0 }

    init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { connection in
            MainActor.assumeIsolated {
                connection.start(queue: .main)
                self.read(connection, Data())
            }
        }
        listener.start(queue: .main)
    }

    private func read(_ connection: NWConnection, _ received: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, ended, error in
            MainActor.assumeIsolated {
                let received = received + (data ?? Data())
                if let request = Self.parse(received) {
                    Task {
                        let answer = await self.answer(request)
                        let head = "HTTP/1.1 \(answer.status) Stub\r\nContent-Type: application/json\r\n"
                            + "Content-Length: \(answer.json.utf8.count)\r\nConnection: close\r\n\r\n"
                        connection.send(content: Data((head + answer.json).utf8), contentContext: .finalMessage, isComplete: true,
                                        completion: .contentProcessed { _ in })
                    }
                } else if ended || error != nil { connection.cancel() } else { self.read(connection, received) }
            }
        }
    }

    /// Returns nil until the whole body has arrived.
    private static func parse(_ data: Data) -> Request? {
        guard let end = data.range(of: Data("\r\n\r\n".utf8)) else { return nil }
        let lines = String(decoding: data[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
        let length = lines.first { $0.lowercased().hasPrefix("content-length:") }
            .flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) } ?? 0
        let body = data[end.upperBound...]
        guard body.count >= length, let path = lines[0].split(separator: " ").dropFirst().first else { return nil }
        return Request(path: String(path), body: (try? JSONSerialization.jsonObject(with: body) as? [String: Any]) ?? [:])
    }
}

/// Holds answers back until the test releases them.
@MainActor
final class Gate {
    private var waiting: [CheckedContinuation<Void, Never>] = []
    var count: Int { waiting.count }
    func pass() async { await withCheckedContinuation { waiting.append($0) } }
    func open() {
        let released = waiting
        waiting = []
        released.forEach { $0.resume() }
    }
}

final class MemoryStore: CredentialStore {
    private var secrets: [String: String] = [:]
    private var settings: [String: String] = [:]
    func readSecret(key: String) -> String? { secrets[key] }
    func saveSecret(key: String, value: String) -> Bool { secrets[key] = value; return true }
    func removeSecret(key: String) { secrets.removeValue(forKey: key) }
    func readSetting(key: String) -> String? { settings[key] }
    func saveSetting(key: String, value: String) { settings[key] = value }
}

/// Checks what the client does after refused, lost, and late answers. Needs no Yapper server.
@main @MainActor
enum CommunityFailures {
    struct Failure: Error { let step: String }

    static let refused: StubServer.Answer = (409, #"{"code":"poll_closed"}"#)

    static func expect(_ condition: Bool, _ step: String) throws {
        if !condition { throw Failure(step: step) }
    }

    static func wait(_ step: String, until ready: () -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(10))
        while !ready() {
            try expect(ContinuousClock.now < deadline, step)
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    static func message(_ id: String, _ body: String, poll: String = "") -> String {
        #"{"id":"\#(id)","authorId":"user-1","nickname":"Friend","body":"\#(body)","createdAt":"2026-01-01T00:00:00Z","#
            + #""sequence":1,"revision":1,"bodyRevision":0,"attachments":[],"reactions":[]\#(poll)}"#
    }

    /// Answers the reads that opening a server needs. The event connection stays unavailable.
    static func read(_ path: String) -> StubServer.Answer? {
        switch path {
        case "/api/v1/state": return (200, #"{"name":"Stub","configured":true,"openAdmission":true}"#)
        case "/api/v1/me":
            return (200, #"{"participant":{"id":"user-1","nickname":"Friend","role":"member"},"categories":[],"account":false,"#
                + #""channels":[{"id":"general","name":"general","kind":"text","categoryId":"","archived":false}]}"#)
        case "/api/v1/events/ticket": return (503, "{}")
        case let path where path.contains("/timeline?"):
            let poll = #","poll":{"voters":[],"options":[{"text":"Here","voters":[]},{"text":"There","voters":[]}]}"#
            return (200, #"{"messages":[\#(message("m1", "Where?", poll: poll))],"before":0,"revision":1}"#)
        case let path where path.contains("/messages/changes?"): return (200, #"{"changes":[]}"#)
        default: return nil
        }
    }

    static func open(_ client: CommunityClient, _ server: StubServer) async throws {
        client.connect(address: server.origin)
        try await wait("open server") { client.state.messages != nil && !client.state.busy }
    }

    static func failedVote(_ client: CommunityClient, _ server: StubServer) async throws {
        var votes = 0
        server.answer = { request in
            if let answer = read(request.path) { return answer }
            votes += 1
            return votes == 1 ? refused : (200, #"{"saved":true,"revision":3}"#)
        }
        try await open(client, server)
        guard let poll = client.state.messages?.first else { throw Failure(step: "poll") }
        client.toggleVote(message: poll, option: 0)
        try await wait("refused vote") { client.state.error == "poll_closed" }
        client.toggleVote(message: poll, option: 0)
        try expect(client.state.error == nil, "a failed vote can be repeated at once")
        try await wait("repeated vote") { votes == 2 }
        client.toggleVote(message: poll, option: 0)
        try await Task.sleep(for: .milliseconds(100))
        try expect(votes == 2, "a double click casts one vote")
        client.switchServer()
    }

    static func intermediateVote(_ client: CommunityClient, _ server: StubServer) async throws {
        for pair in [["İ", "i"], ["ΟΣ", "οσ"], ["ς", "σ"], ["Cafe\u{301}", "CAFÉ"]] {
            try expect(pollProblem("?", pair) == "pollDuplicate", "duplicate answers")
        }
        var votes: [Bool] = []
        server.answer = { request in
            if request.path.hasSuffix("/votes"), let active = request.body["active"] as? Bool {
                votes.append(active)
                return (200, #"{"saved":true,"revision":3}"#)
            }
            if !votes.isEmpty && request.path.hasSuffix("/changes?after=1") {
                let poll = #","poll":{"voters":[{"id":"other","nickname":"Other"}],"options":[{"text":"Here","voters":[]},{"text":"There","voters":[0]}]}"#
                let row = message("m1", "Where?", poll: poll).replacing(#""revision":1"#, with: #""revision":2"#)
                return (200, #"{"changes":[{"id":"m1","revision":2,"message":\#(row)}]}"#)
            }
            return read(request.path) ?? (404, "{}")
        }
        try await open(client, server)
        guard let poll = client.state.messages?.first else { throw Failure(step: "poll") }
        client.toggleVote(message: poll, option: 0)
        try await wait("intermediate revision") { client.state.messages?.first?.revision == 2 }
        // A different choice breaks the double-click sequence.
        client.toggleVote(message: poll, option: 1)
        try await wait("second option") { votes.count == 2 }
        client.toggleVote(message: poll, option: 0)
        try await wait("withdrawal") { votes.count == 3 }
        try expect(votes == [true, true, false], "a peer's vote cannot erase an accepted choice")
        client.switchServer()
    }

    static func previousSession(_ client: CommunityClient, _ server: StubServer) async throws {
        let old = Gate(), new = Gate()
        var gate = old
        server.answer = { request in
            if let answer = read(request.path) { return answer }
            await gate.pass()
            return refused
        }
        for step in ["message", "poll"] {
            gate = old
            try await open(client, server)
            guard let shown = client.state.messages?.first else { throw Failure(step: "poll") }
            var results: [String] = []
            func send(_ name: String) {
                if step == "poll" { client.sendPoll(form: name, question: "a?", options: ["a", "b"]) { results.append("\(name) \($0)") } }
                else { client.send(body: "Hello") { results.append("\(name) \($0)") } }
            }
            client.toggleVote(message: shown, option: 0)
            client.toggleReaction(message: shown, emoji: "👍")
            send("old")
            try await wait("old requests") { old.count == 3 }
            client.switchServer()
            try await open(client, server)
            gate = new
            client.toggleReaction(message: shown, emoji: "👍")
            send("new")
            try await wait("new requests") { new.count == 2 }
            old.open()
            // The answers travel through the system, so give them time to arrive.
            try await Task.sleep(for: .milliseconds(300))
            try expect(client.state.error == nil, "an old answer shows no error (\(step))")
            try expect(client.state.sending, "the new \(step) is still on its way")
            try expect(results.isEmpty, "an old answer does not reach the form (\(step))")
            client.toggleReaction(message: shown, emoji: "👍")
            try await Task.sleep(for: .milliseconds(100))
            try expect(new.count == 2, "the new reaction is still on its way (\(step))")
            new.open()
            try await wait("new answers") { !client.state.sending && client.state.error == "poll_closed" }
            client.switchServer()
        }
    }

    static func clearedMessage(_ client: CommunityClient, _ server: StubServer) async throws {
        var requests: [String] = []
        server.answer = { request in
            if let answer = read(request.path) { return answer }
            requests.append(request.body["requestId"] as? String ?? "")
            return requests.count < 3 ? (503, "{}") : (200, message("m\(requests.count)", "ok"))
        }
        try await open(client, server)
        func send() async throws {
            let count = requests.count
            client.saveDraft(channelId: "general", body: "ok")
            client.send(body: "ok") { _ in }
            try await wait("sent message") { requests.count == count + 1 && !client.state.sending }
        }
        try await send()
        try await send()
        try expect(requests[0] == requests[1], "the same draft repeats its request")
        client.saveDraft(channelId: "general", body: "")
        try await send()
        try expect(requests[1] != requests[2], "the same text written again is a new message")
        client.switchServer()
    }

    static func main() async throws {
        let folder = URL.temporaryDirectory.appending(path: "yapper-failures-" + UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let server = try StubServer()
        try await wait("stub server") { server.ready }
        var failed = false
        for (name, check) in [("failed vote", failedVote), ("intermediate vote", intermediateVote), ("previous session", previousSession), ("cleared message", clearedMessage)] {
            let store = MemoryStore()
            _ = store.saveSecret(key: "guest:" + server.origin, value: "guest-session")
            let client = CommunityClient(store: store, debugLoopback: true, cacheDirectory: folder.path(percentEncoded: false))
            do {
                try await check(client, server)
                print("Passed: \(name)")
            } catch {
                failed = true
                print("Failed: \(name): \(error)")
            }
        }
        if failed { exit(1) }
    }
}
