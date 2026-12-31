import CryptoKit
import Foundation

@MainActor
final class CommunityClient {
    /// A connection has this long to deliver its first event.
    private static let openingLimit = Duration.seconds(15)
    /// Connections that end sooner keep the growing delay, so a flapping server is not hammered.
    private static let stablePeriod = Duration.seconds(10)
    /// Reading several new messages in a row sends one report.
    private static let reportDelay = Duration.seconds(1)
    private static let verifyDelay = Duration.milliseconds(250)
    private static let keptHistories = 20
    private static let serverRestart = "server_restart"
    private static let lastServer = "lastServer"

    struct Session {
        let id = UUID()
        let origin, cookie: String
        let staff: Bool
    }

    let store: CredentialStore
    let transport = CommunityTransport()
    let debugLoopback: Bool
    private var session: Session?
    private var token: (sessionID: UUID, value: String, expires: ContinuousClock.Instant)?
    private var eventLoop: Task<Void, Never>?
    private var socket: URLSessionWebSocketTask?
    private var attempt = 0
    private var waiting = false
    // The continuous clock also counts the time while the Mac sleeps.
    private var readyAt: ContinuousClock.Instant?
    private var lastDataAt = ContinuousClock.now
    private var silence: Duration?
    private var memberSync: Task<Void, Never>?
    private var memberSyncID: UUID?
    private var memberStale = false
    private var memberWaiting = false
    private var memberFailures = 0
    private var latestMembershipRead = UUID()
    /// Ordered from the least to the most recently opened channel.
    private var histories: [History] = []
    private var history: History?
    private var pendingPoll: PollRequest?
    /// The history opened by a search result. It joins `histories` when it reaches the newest message.
    private var opened: History?
    private var searching: Task<Void, Never>?
    private var searchID = UUID()
    private var drafts: [String: String] = [:]
    private let local: LocalFiles
    private let fileDrafts: FileDrafts
    private var downloads: [String: Task<Void, Never>] = [:]
    private var images: [String: Task<String?, Never>] = [:]
    /// The message and the emoji of each reaction that is on its way.
    private var changingReactions: Set<[String]> = []
    private struct Vote: Hashable { let messageID: String, option: Int32 }
    /// Votes that are on their way.
    private var changingVotes: Set<Vote> = []
    private var lastVote: (vote: Vote, at: ContinuousClock.Instant)?
    /// Votes accepted by the server whose message revision has not been refreshed yet.
    private var syncedVotes: [Vote: (active: Bool, revision: Int64)] = [:]
    private let imageLimit = TurnLimit(4)
    private var unread = Unread() { didSet { if state.unread != unread.channels { state.unread = unread.channels } } }
    private var report: Task<Void, Never>?
    private var verification: Task<Void, Never>?
    private var visible = true
    /// Called for a message of another person that is not on screen.
    var onUnseenMessage: ((Channel) -> Void)?
    private var unreachableServer: String?
    private var grant: VoiceGrant?
    private var voiceID = UUID()
    private var observer: ((CommunityState) -> Void)?
    private(set) var state = CommunityState() { didSet { observer?(state) } }

    init(store: CredentialStore, debugLoopback: Bool, cacheDirectory: String) {
        self.store = store
        self.debugLoopback = debugLoopback
        local = LocalFiles(cache: cacheDirectory)
        fileDrafts = FileDrafts(local: local)
        fileDrafts.changed = { [weak self] in self?.showFiles() }
        if let value = store.readSetting(key: "servers"),
           let saved = try? JSONDecoder().decode([SavedServer].self, from: Data(value.utf8)) { state.savedServers = saved }
    }

    func observe(_ update: @escaping (CommunityState) -> Void) { observer = update; update(state) }

    func action(_ work: @escaping () async throws -> Void) {
        if !state.busy { perform(\.busy, work) }
    }

    /// Marks only its own kind of work, so sending or loading does not block the other actions.
    @discardableResult
    private func perform(_ mark: WritableKeyPath<CommunityState, Bool>, while current: @escaping () -> Bool = { true },
                         _ work: @escaping () async throws -> Void) -> Task<Void, Never> {
        state[keyPath: mark] = true
        state.error = nil
        return Task {
            defer { if current() { state[keyPath: mark] = false } }
            do { try await work() }
            catch where Self.isCancellation(error) { }
            catch { if current() { state.error = Self.code(error) } }
        }
    }

    static func isCancellation(_ error: Error) -> Bool {
        error is CancellationError || (error as? URLError)?.code == .cancelled
    }

    private static func isDenied(_ error: Error) -> Bool {
        (error as? ServiceError).map { [401, 403].contains($0.status) } ?? false
    }

    static func code(_ error: Error) -> String { (error as? ServiceError)?.code ?? "network_error" }

    private func cookieName(_ origin: String, staff: Bool) -> String {
        if staff { return (origin.hasPrefix("https:") ? "__Secure-" : "") + "better-auth.session_token" }
        return (origin.hasPrefix("https:") ? "__Host-" : "") + "yapper_guest"
    }

    private func validSecret(_ secret: String) -> Bool {
        !secret.isEmpty && secret.utf8.count <= 4096 && secret.utf8.allSatisfy { (33...126).contains($0) && ![34,44,59,92].contains($0) }
    }

    /// Returns to the last used server when the app starts.
    func resume() {
        guard state.origin.isEmpty,
              let origin = store.readSetting(key: Self.lastServer) ?? state.savedServers.first?.origin, !origin.isEmpty else { return }
        action { [self] in
            do { try await open(origin) }
            catch {
                if !(error is ServiceError) && !Self.isCancellation(error) { unreachableServer = origin }
                throw error
            }
        }
    }

    func connect(address: String) { action { try await self.open(address) } }

    private func open(_ address: String) async throws {
        unreachableServer = nil
        let origin = try CommunityTransport.origin(address, debugLoopback: debugLoopback)
        let saved = savedSessions(origin)
        // A returning person waits for one round trip instead of two.
        async let early = attemptMembership(saved.first)
        let data = try await transport.exchange(origin, "/api/v1/state").0
        let installation = try JSONDecoder().decode(Installation.self, from: data)
        guard installation.configured else { throw ServiceError("setup_required") }
        let issued = token
        reset()
        token = issued
        state.origin = origin
        state.installation = installation
        state.savedServers = Array(([SavedServer(name: installation.name, origin: origin)] + state.savedServers.filter { $0.origin != origin }).prefix(20))
        store.saveSetting(key: "servers", value: String(decoding: try JSONEncoder().encode(state.savedServers), as: UTF8.self))
        store.saveSetting(key: Self.lastServer, value: origin)
        for (index, candidate) in saved.enumerated() {
            do {
                if index == 0, let first = await early { activate(candidate, member: try first.get()) }
                else { activate(candidate, member: try await readMembership(candidate)) }
                return
            } catch let error as ServiceError where [401,403].contains(error.status) && !["participant_banned","ip_blocked"].contains(error.code) {
                if candidate.staff && error.status == 401 { store.removeSecret(key: "staff:" + origin) }
            } catch {
                if ((error as? ServiceError)?.status ?? 500) >= 500 {
                    // The saved identity still works later, so do not ask for a new one.
                    state.origin = ""
                    state.installation = nil
                }
                throw error
            }
        }
    }

    private func savedSessions(_ origin: String) -> [Session] {
        [true, false].compactMap { staff in
            guard let secret = store.readSecret(key: (staff ? "staff:" : "guest:") + origin), validSecret(secret) else { return nil }
            return Session(origin: origin, cookie: cookieName(origin, staff: staff) + "=" + secret, staff: staff)
        }
    }

    /// Keeps the failure as a value, because the server's description decides first.
    private func attemptMembership(_ owner: Session?) async -> Result<Membership, Error>? {
        guard let owner else { return nil }
        do { return .success(try await readMembership(owner)) }
        catch { return .failure(error) }
    }

    func join(nickname: String, invitation: String) {
        admit(staff: false, path: "/api/v1/guests", body: ["nickname": nickname.trimmingCharacters(in: .whitespacesAndNewlines),
                                                            "invitation": invitation.trimmingCharacters(in: .whitespacesAndNewlines)])
    }

    func signIn(username: String, password: String) {
        admit(staff: true, path: "/api/auth/sign-in/username", body: ["username": username.trimmingCharacters(in: .whitespacesAndNewlines), "password": password])
    }

    private func admit(staff: Bool, path: String, body: [String: Any]) {
        action { [self] in
            let origin = state.origin
            let key = (staff ? "staff:" : "guest:") + origin
            let name = cookieName(origin, staff: staff)
            let saved = staff ? nil : store.readSecret(key: key).flatMap { validSecret($0) ? $0 : nil }
            let response: HTTPURLResponse
            do { (_, response) = try await transport.exchange(origin, path, body: body, cookie: saved.map { name + "=" + $0 }) }
            catch let error as ServiceError where staff { throw error.forPassword }
            guard let url = response.url else { throw ServiceError("network_error") }
            let cookies = HTTPCookie.cookies(withResponseHeaderFields: ["Set-Cookie": response.value(forHTTPHeaderField: "Set-Cookie") ?? ""], for: url)
            guard let secret = cookies.first(where: { $0.name == name })?.value ?? saved, validSecret(secret) else { throw ServiceError("access_denied") }
            let persisted = store.saveSecret(key: key, value: secret)
            let owner = Session(origin: origin, cookie: name + "=" + secret, staff: staff)
            activate(owner, member: try await readMembership(owner))
            if !persisted { state.error = "session_not_saved" }
        }
    }

    @discardableResult
    func request(_ path: String, body: [String: Any]? = nil, method: String? = nil, using explicit: Session? = nil) async throws -> Data {
        guard let owner = explicit ?? session else { throw ServiceError("access_denied", status: 401) }
        return try await authorized(path, using: owner) { [self] bearer in
            try await transport.exchange(owner.origin, path, body: body, method: method, cookie: owner.cookie, bearer: bearer).0
        }
    }

    private func authorized<Value>(_ path: String, using owner: Session, _ send: (String?) async throws -> Value) async throws -> Value {
        guard owner.staff && path.hasPrefix("/api/v1/") else { return try await send(nil) }
        if let cached = cachedToken(owner) {
            do { return try await send(cached) }
            catch let error as ServiceError where error.mayRejectToken {
                // The server denies before it changes anything, so one retry with a new token is safe.
                // Another request may have replaced the rejected token already.
                if token?.sessionID == owner.id && token?.value == cached { token = nil }
            }
        }
        if let replaced = cachedToken(owner) { return try await send(replaced) }
        return try await send(issueToken(owner))
    }

    private func cachedToken(_ owner: Session) -> String? {
        guard let token, token.sessionID == owner.id, token.expires > .now else { return nil }
        return token.value
    }

    private func issueToken(_ owner: Session) async throws -> String {
        struct Token: Decodable { let token: String }
        let data = try await transport.exchange(owner.origin, "/api/auth/token", cookie: owner.cookie).0
        let value = try JSONDecoder().decode(Token.self, from: data).token
        token = (owner.id, value, .now.advanced(by: .seconds(240)))
        return value
    }

    private func readMembership(_ owner: Session) async throws -> Membership {
        try await JSONDecoder().decode(Membership.self, from: request("/api/v1/me", using: owner))
    }

    private func activate(_ owner: Session, member: Membership) {
        session = owner
        apply(member)
        attempt = 0
        startEvents(owner)
    }

    private func apply(_ member: Membership) {
        state.membership = member
        if let channels = member.unread { unread.refreshed(channels) }
        if !state.search.results.isEmpty { state.search.results = listed(state.search.results) }
        let channel = member.channels.first { $0.id == state.channel?.id }
            ?? member.channels.first { $0.kind == "text" && !$0.archived }
            ?? member.channels.first { $0.kind == "text" }
        if channel?.id != state.channel?.id { show(channel) } else { state.channel = channel }
    }

    func refreshMembership() async throws {
        guard let owner = session else { return }
        let readID = UUID()
        latestMembershipRead = readID
        unread.refreshing()
        let member = try await readMembership(owner)
        if session?.id == owner.id && readID == latestMembershipRead { apply(member) }
    }

    private func startEvents(_ owner: Session) {
        eventLoop?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        waiting = false
        eventLoop = Task {
            while !Task.isCancelled && session?.id == owner.id {
                readyAt = nil
                do { try await listen(owner) }
                catch {
                    guard !Task.isCancelled, session?.id == owner.id else { return }
                    if Self.isDenied(error) { pause(owner, problem: Self.code(error)); return }
                    // Everyone loses the connection at once during a restart, so spread the returns.
                    if Self.code(error) == Self.serverRestart { attempt = max(attempt, 1) }
                }
                guard !Task.isCancelled, session?.id == owner.id else { return }
                state.connected = false
                if let readyAt, .now - readyAt >= Self.stablePeriod { attempt = 0 }
                // Also reconcile while the event transport is unavailable.
                refreshMember()
                syncChat()
                let delay = retryDelay(attempt)
                attempt += 1
                waiting = true
                try? await Task.sleep(for: delay)
                if !Task.isCancelled { waiting = false }
            }
        }
    }

    private func listen(_ owner: Session) async throws {
        struct Ticket: Decodable { let ticket: String }
        struct Event: Decodable {
            struct Payload: Decodable { let channelId, authorId: String?; let sequence: Int64?; let heartbeat: Int? }
            let version: Int
            let type: String
            let payload: Payload?
        }
        struct Announcement: Decodable {
            struct Payload: Decodable { let previousRevision: Int64 }
            let payload: Payload
        }
        struct Announced: Decodable { let payload: Message }
        let ticket = try await JSONDecoder().decode(Ticket.self, from: request("/api/v1/events/ticket", body: [:], using: owner))
        try Task.checkCancellation()
        let stream = try transport.events(origin: owner.origin, ticket: ticket.ticket)
        var watchdog: Task<Void, Never>?
        func expectData(within limit: Duration?) {
            watchdog?.cancel()
            watchdog = limit.map { limit in
                Task {
                    try? await Task.sleep(for: limit)
                    if !Task.isCancelled { stream.cancel() }
                }
            }
        }
        silence = nil
        socket = stream
        stream.resume()
        expectData(within: Self.openingLimit)
        defer {
            watchdog?.cancel()
            stream.cancel(with: .goingAway, reason: nil)
        }
        while session?.id == owner.id {
            let frame: URLSessionWebSocketTask.Message
            do { frame = try await stream.receive() }
            catch {
                switch stream.closeCode.rawValue {
                case 4001: throw ServiceError("kicked", status: 403)
                case 1012: throw ServiceError(Self.serverRestart)
                default: throw error
                }
            }
            try Task.checkCancellation()
            let data: Data
            switch frame {
            case .string(let text): data = Data(text.utf8)
            case .data(let bytes): data = bytes
            @unknown default: continue
            }
            guard let event = try? JSONDecoder().decode(Event.self, from: data), event.version == 1 else { continue }
            lastDataAt = .now
            if event.type == "ready" {
                // Older servers do not announce heartbeats, so their silence proves nothing.
                silence = event.payload?.heartbeat.flatMap { $0 > 0 ? .milliseconds($0 * 2_500) : nil }
                readyAt = .now
                state.connectionProblem = nil
                state.connected = true
            }
            expectData(within: silence)
            switch event.type {
            case "ready":
                refreshMember()
                syncChat()
                reportRead()
            case "catalog.changed", "members.changed": refreshMember()
            case "message.created", "messages.changed":
                let fromOther = event.type == "message.created" && event.payload?.authorId != state.membership?.participant.id
                if fromOther, let channelId = event.payload?.channelId, !visible || channelId != state.channel?.id,
                   let channel = state.membership?.channels.first(where: { $0.id == channelId }) {
                    if channelId == state.channel?.id { state.missed = true }
                    onUnseenMessage?(channel)
                }
                if fromOther, let opened, opened.suspendsRead, opened.channelId == event.payload?.channelId {
                    opened.newerArrived = true
                    if opened.messages != nil { state.newerArrived = true }
                    unread.announce(opened.channelId, sequence: event.payload?.sequence ?? 0)
                }
                guard let channelId = event.payload?.channelId, channelId != state.channel?.id else {
                    if event.type == "message.created", opened?.suspendsRead != true, let history, history.channelId == event.payload?.channelId,
                       let previous = try? JSONDecoder().decode(Announcement.self, from: data).payload.previousRevision,
                       let message = try? JSONDecoder().decode(Announced.self, from: data).payload,
                       history.receive(message, after: previous) {
                        publish(history)
                    } else { syncChat() }
                    break
                }
                if fromOther {
                    unread.announce(channelId, sequence: event.payload?.sequence ?? 0)
                } else if event.type == "messages.changed", state.unread.contains(channelId) {
                    verifyUnread()
                }
            case "channel.read":
                if let channelId = event.payload?.channelId, let sequence = event.payload?.sequence {
                    if channelId == state.channel?.id { state.missed = false }
                    if !unread.readElsewhere(channelId, sequence: sequence) { verifyUnread() }
                }
            default: break
            }
        }
    }

    /// Stops all work until the user reconnects: the server ended this identity's access.
    private func pause(_ owner: Session, problem: String) {
        guard session?.id == owner.id else { return }
        state.connected = false
        state.connectionProblem = problem
        cancelVoice()
        stopMemberSync()
        stopVerification()
        stopSearch()
        if state.search.loading || state.search.loadingMore {
            // An interrupted search can be tried again after the person reconnects.
            var search = state.search
            search.loading = false
            search.loadingMore = false
            search.error = problem
            state.search = search
        }
        history?.cancel()
        state.loadingOlder = false
        state.loadingNewer = false
        eventLoop?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
    }

    func reconnect() {
        guard let owner = session, state.connectionProblem != nil, !state.busy else { return }
        state.connectionProblem = nil
        attempt = 0
        startEvents(owner)
    }

    /// The Mac gained or changed its network. A connection from before cannot be trusted.
    func networkAvailable() {
        guard !retryUnreachable(), let owner = session, state.connectionProblem == nil else { return }
        state.connected = false
        startEvents(owner)
    }

    /// The app became active or the Mac woke up, so check the connection now.
    func foregrounded(visible: Bool) {
        self.visible = visible
        if visible {
            state.missed = false
            reportRead()
        }
        guard !retryUnreachable(), let owner = session, state.connectionProblem == nil else { return }
        if state.connected {
            guard let silence, .now - lastDataAt > silence / 2 else { return }
            state.connected = false
        } else if !waiting { return }
        startEvents(owner)
    }

    /// The person looks at another app or closed the window, so new messages in the open channel are not read yet.
    func backgrounded() { visible = false }

    private func retryUnreachable() -> Bool {
        guard unreachableServer != nil, !state.busy else { return false }
        resume()
        return true
    }

    /// Reads the membership in the background. A failure is retried and keeps the live connection.
    private func refreshMember() {
        guard let owner = session else { return }
        memberStale = true
        if memberSync != nil && !memberWaiting { return }
        stopMemberSync()
        let id = UUID()
        memberSyncID = id
        memberSync = Task {
            defer { if memberSyncID == id { stopMemberSync() } }
            while memberStale && session?.id == owner.id && state.connectionProblem == nil {
                memberStale = false
                do {
                    try await refreshMembership()
                    memberFailures = 0
                } catch {
                    guard memberSyncID == id, !Task.isCancelled else { return }
                    if Self.isDenied(error) { pause(owner, problem: Self.code(error)); return }
                    memberStale = true
                    memberWaiting = true
                    memberFailures += 1
                    try? await Task.sleep(for: retryDelay(memberFailures - 1, base: .seconds(2)))
                    guard memberSyncID == id else { return }
                    memberWaiting = false
                }
            }
        }
    }

    private func stopVerification() {
        verification?.cancel()
        verification = nil
    }

    /// Asks the server soon whether channels are still unread, once for all changes until then.
    private func verifyUnread() {
        guard verification == nil else { return }
        verification = Task {
            try? await Task.sleep(for: Self.verifyDelay)
            guard !Task.isCancelled else { return }
            verification = nil
            refreshMember()
        }
    }

    private func stopMemberSync() {
        memberSync?.cancel()
        memberSync = nil
        memberSyncID = nil
        memberWaiting = false
    }

    func select(channel: Channel) {
        guard state.connectionProblem == nil, channel.kind == "text" else { return }
        if channel.id == state.channel?.id { backToNewest() } else { show(channel) }
    }

    /// Opens a channel from memory at once and reads only what changed since the last visit.
    private func show(_ channel: Channel?) {
        leaveHistory()
        opened = nil
        unread.show(channel?.id)
        history = channel.map { channel in histories.first { $0.channelId == channel.id } ?? History(channelId: channel.id) }
        if let history { keep(history) }
        if channel?.id != state.channel?.id && state.search.channelId != nil {
            updateSearch(query: state.search.query, channelId: channel?.id)
        }
        display(channel, target: nil)
    }

    /// Makes a history the live one of its channel and the most recently opened.
    private func keep(_ history: History) {
        histories.removeAll { $0.channelId == history.channelId }
        histories.append(history)
        if histories.count > Self.keptHistories { histories.removeFirst() }
    }

    private func leaveHistory() {
        history?.cancel()
        // An opened window that did not reach the newest message is discarded anyway.
        if let history, histories.contains(where: { $0 === history }) { history.trimCache() }
    }

    private func display(_ channel: Channel?, target: Int64?) {
        var next = state
        next.channel = channel
        next.missed = false
        next.messages = history?.messages
        pruneVotes(next.messages)
        next.hasOlder = (history?.before ?? 0) != 0
        next.hasNewer = (history?.after ?? 0) != 0
        next.catchingUp = history?.catchingUp ?? false
        next.loadingOlder = false
        next.loadingNewer = false
        next.openedWindow = opened != nil
        next.targetSequence = target
        next.newerArrived = history?.newerArrived ?? false
        next.files = files(of: channel)
        state = next
        syncChat()
    }

    /// Opens a channel at one message. Only a message that is not loaded yet needs a request.
    func openMessage(channelId: String, sequence: Int64) {
        guard state.connectionProblem == nil, sequence > 0,
              let channel = state.membership?.channels.first(where: { $0.id == channelId && $0.kind == "text" }) else { return }
        // An older part of the history suspends the reports, so send what the person has seen until now.
        reportRead()
        let live = histories.first { $0.channelId == channelId }
        let window = opened.flatMap { $0.channelId == channelId ? $0 : nil }
        let target = [live, window].compactMap(\.self).first { $0.messages?.contains { $0.sequence == sequence } == true }
            ?? History(channelId: channelId, around: sequence)
        if history === target {
            state.targetSequence = sequence
            state.navigation += 1
            return
        }
        leaveHistory()
        history = target
        opened = target === live ? nil : target
        if target === live { keep(target) }
        unread.show(target.suspendsRead ? nil : channelId)
        state.navigation += 1
        display(channel, target: sequence)
    }

    /// Leaves the opened message or window for the live end of the same channel.
    func backToNewest() {
        guard let channel = state.channel, opened != nil || state.targetSequence != nil else { return }
        show(channel)
        state.navigation += 1
    }

    private func pruneVotes(_ messages: [Message]?) {
        guard !syncedVotes.isEmpty else { return }
        syncedVotes = syncedVotes.filter { vote, saved in
            guard let shown = messages?.first(where: { $0.id == vote.messageID }),
                  let poll = shown.poll, poll.closedAt == nil else { return false }
            return shown.revision < saved.revision
        }
    }

    private func publish(_ source: History) {
        guard source === history else { return }
        if source === opened && !source.suspendsRead { keep(source) }
        var next = state
        next.messages = source.messages
        pruneVotes(next.messages)
        next.hasOlder = source.before != 0
        next.hasNewer = source.after != 0
        next.catchingUp = source.catchingUp
        if !source.suspendsRead { source.newerArrived = false }
        next.newerArrived = source.newerArrived
        state = next
        // The newest messages are not on screen, so nothing counts as read.
        if source.suspendsRead { return }
        if source === opened { unread.show(source.channelId) }
        let own = state.membership?.participant.id
        guard let newest = source.messages?.last(where: { $0.authorId != own }) else { return }
        unread.seen(source.channelId, sequence: newest.sequence)
        guard unread.hasReports, report == nil else { return }
        report = Task {
            try? await Task.sleep(for: Self.reportDelay)
            guard !Task.isCancelled else { return }
            report = nil
            reportRead()
        }
    }

    /// Tells the server how far the person read, so their other devices drop the marks.
    private func reportRead() {
        guard visible, opened?.suspendsRead != true, let owner = session, state.connectionProblem == nil else { return }
        for (channelId, sequence) in unread.takeReports() {
            Task {
                do { try await request("/api/v1/channels/\(channelId)/read", body: ["sequence": sequence], using: owner) }
                catch { if session?.id == owner.id { unread.failed(channelId, sequence: sequence) } }
            }
        }
    }

    private func syncChat() {
        guard let target = history, let owner = session, state.connectionProblem == nil else { return }
        target.stale = true
        if target.sync != nil && !target.waiting { return }
        target.stopSync()
        let id = UUID()
        target.syncID = id
        target.sync = Task {
            defer { if target.syncID == id { target.stopSync() } }
            while target.stale {
                target.stale = false
                do {
                    try await target.exclusively { try await self.readLatest(target, owner: owner) }
                    target.failures = 0
                    if target.reported != nil && state.error == target.reported { state.error = nil }
                    target.reported = nil
                } catch {
                    guard target.syncID == id, !Task.isCancelled else { return }
                    let denied = Self.isDenied(error)
                    // A background refresh retries quietly, but an empty channel needs an explanation.
                    if denied || target.messages == nil && target.reported == nil {
                        target.reported = Self.code(error)
                        state.error = target.reported
                    }
                    if denied { return }
                    target.stale = true
                    target.waiting = true
                    target.failures += 1
                    try? await Task.sleep(for: retryDelay(target.failures - 1, base: .seconds(2)))
                    guard target.syncID == id else { return }
                    target.waiting = false
                }
            }
        }
    }

    private func readPage(_ target: History, owner: Session, before: Int64) async throws {
        let around = before == 0 ? target.around : nil
        let page = try await page(target, owner: owner, cursor: around.map { "around=\($0)" } ?? "before=\(before)")
        target.before = page.before
        if before == 0 {
            target.revision = page.revision
            // The first page without a target always holds the newest messages.
            target.after = around == nil ? 0 : page.after ?? 0
        }
        target.merge(page.messages)
        publish(target)
    }

    private func page(_ target: History, owner: Session, cursor: String) async throws -> Page {
        let path = "/api/v1/channels/\(pathSegment(target.channelId))/timeline?\(cursor)"
        let page = try await JSONDecoder().decode(Page.self, from: request(path, using: owner))
        try Task.checkCancellation()
        return page
    }

    private func readLatest(_ target: History, owner: Session) async throws {
        struct Change: Decodable { let id: String; let revision: Int64; let message: Message? }
        struct Changes: Decodable { let changes: [Change] }
        if target.revision == nil { try await readPage(target, owner: owner, before: 0) }
        while let cursor = target.revision {
            let path = "/api/v1/channels/\(pathSegment(target.channelId))/messages/changes?after=\(cursor)"
            let changes = try await JSONDecoder().decode(Changes.self, from: request(path, using: owner)).changes
            try Task.checkCancellation()
            guard let latest = changes.map(\.revision).max(), latest > cursor else { break }
            var items = Dictionary(uniqueKeysWithValues: (target.messages ?? []).map { ($0.id, $0) })
            for change in changes where change.revision > (items[change.id]?.revision ?? -1) {
                if let message = change.message {
                    if message.sequence >= target.before && (target.after == 0 || message.sequence <= target.after) { items[change.id] = message }
                } else { items.removeValue(forKey: change.id) }
            }
            target.revision = max(latest, target.revision ?? 0)
            target.messages = items.values.sorted { $0.sequence < $1.sequence }
            if changes.count < 100 { break }
            publish(target)
        }
        target.catchingUp = false
        publish(target)
    }

    func loadOlder() {
        guard let target = history, let owner = session, !state.loadingOlder, state.connectionProblem == nil, target.before != 0 else { return }
        target.older = perform(\.loadingOlder, while: { target === self.history }) {
            try await target.exclusively {
                if target.before != 0 { try await self.readPage(target, owner: owner, before: target.before) }
            }
        }
    }

    func loadNewer() {
        guard let target = opened, let owner = session, !state.loadingNewer, state.connectionProblem == nil, target.after != 0 else { return }
        target.newer = perform(\.loadingNewer, while: { target === self.history }) {
            var needsSync = false
            try await target.exclusively {
                guard target.after != 0 else { return }
                let page = try await self.page(target, owner: owner, cursor: "after=\(target.after)")
                target.merge(page.messages)
                target.after = page.after ?? 0
                let staleRevision = target.revision.map { page.revision < $0 } ?? false
                if target.after == 0 || staleRevision {
                    // Messages created between the two reads are in the changes since the older one.
                    target.revision = min(target.revision ?? page.revision, page.revision)
                    if target.after == 0 { target.catchingUp = true }
                    needsSync = true
                }
                self.publish(target)
            }
            if needsSync && target === self.history { self.syncChat() }
        }
    }

    /// Keeps the text and the scope while the person writes. Only `search` asks the server.
    func updateSearch(query: String, channelId: String?) {
        guard state.search.query != query || state.search.channelId != channelId else { return }
        stopSearch()
        state.search = MessageSearchState(query: query, channelId: channelId)
    }

    func search(query: String, channelId: String?) {
        guard state.connectionProblem == nil else { return }
        stopSearch()
        state.search = MessageSearchState(query: query, channelId: channelId, submitted: true)
        if chatMessageLength(query) < 3 { state.search.error = "searchHint" } else { readSearch(before: 0) }
    }

    func searchMore() {
        guard state.connectionProblem == nil, state.search.before != 0, !state.search.loading, !state.search.loadingMore else { return }
        readSearch(before: state.search.before)
    }

    private func stopSearch() {
        searching?.cancel()
        searching = nil
        searchID = UUID()
    }

    /// Results from the channels that the person can still see.
    private func listed(_ results: [SearchResult]) -> [SearchResult] {
        let channels = Set(state.membership?.channels.map(\.id) ?? [])
        return results.filter { channels.contains($0.channelId) }
    }

    private func readSearch(before: Int64) {
        guard let owner = session else { return }
        struct Found: Decodable { let results: [SearchResult]; let before: Int64 }
        let id = UUID()
        searchID = id
        let more = before != 0
        var started = state.search
        started.loading = !more
        started.loadingMore = more
        started.error = nil
        state.search = started
        var body: [String: Any] = ["query": state.search.query.trimmingCharacters(in: .whitespacesAndNewlines)]
        body["channelId"] = state.search.channelId
        if more { body["before"] = before }
        searching = Task {
            let answer: Result<Found, Error>
            do { answer = .success(try await JSONDecoder().decode(Found.self, from: request("/api/v1/messages/search", body: body, using: owner))) }
            catch { answer = .failure(error) }
            // A newer search or another server has replaced this one.
            guard id == searchID else { return }
            var next = state.search
            next.loading = false
            next.loadingMore = false
            switch answer {
            case .success(let found):
                let known = Set(next.results.map(\.messageId))
                next.results += listed(found.results).filter { !known.contains($0.messageId) }
                next.before = found.before
            case .failure(let error):
                next.error = (error as? ServiceError)?.status == 400 ? "searchHint" : Self.code(error)
            }
            state.search = next
        }
    }

    private func draftKey(_ channelId: String) -> String { "\(state.origin):\(state.membership?.participant.id ?? ""):\(channelId)" }

    /// Unsent text of one channel. It stays in memory only.
    func draft(channelId: String) -> String { drafts[draftKey(channelId)] ?? "" }

    private func pendingKey(_ channelId: String) -> String { "pending:\(state.origin):\(state.membership?.participant.id ?? ""):\(channelId)" }

    /// Clearing the text gives up a failed message, so the same text written again is a new one.
    func saveDraft(channelId: String, body: String) {
        func blank(_ text: String) -> Bool { text.allSatisfy(\.isWhitespace) }
        let key = draftKey(channelId)
        // With files left, the rest of the message still waits.
        if blank(body), !blank(drafts[key] ?? ""), fileDrafts.files(key).isEmpty {
            store.saveSetting(key: pendingKey(channelId), value: "")
        }
        drafts[key] = body.isEmpty ? nil : body
    }

    private func files(of channel: Channel?) -> [DraftFile] { channel.map { fileDrafts.files(draftKey($0.id)) } ?? [] }

    private func showFiles() { state.files = files(of: state.channel) }

    private func contentPath(_ id: String) -> String { "/api/v1/attachments/\(pathSegment(id))/content" }

    private func uploads(_ owner: Session) -> Uploads {
        Uploads(reserve: { [self] name, size in
            struct Reserved: Decodable { let id: String }
            return try await JSONDecoder().decode(Reserved.self, from: request("/api/v1/attachments", body: ["name": name, "size": size], using: owner)).id
        }, send: { [self] id, path, size, progress in
            let target = contentPath(id)
            try await authorized(target, using: owner) { [self] bearer in
                try await self.transport.upload(owner.origin, target, file: path, size: size, cookie: owner.cookie, bearer: bearer, progress: progress)
            }
        }, discard: { [self] id in
            Task { try? await request("/api/v1/attachments/\(pathSegment(id))/delete", body: [:], using: owner) }
        })
    }

    /// Adds the files that fit to the open channel's message and returns their keys in the same order.
    /// The app then copies each one to a `newLocalFile` and calls `provideFile` or `failFile`.
    func addFiles(chosen: [PickedFile]) -> [String] {
        guard let channel = state.channel, !channel.archived, state.connectionProblem == nil else { return [] }
        let added = fileDrafts.add(draftKey(channel.id), chosen)
        if added.count < chosen.count { state.error = "tooManyFiles" }
        return added.map(\.key)
    }

    func newLocalFile() -> String { local.create() }

    func provideFile(key: String, path: String) {
        guard let owner = session else { local.remove(path); return }
        fileDrafts.provide(key, path, uploads(owner))
    }

    func failFile(key: String) { fileDrafts.fail(key) }
    func retryFile(key: String) { if let owner = session { fileDrafts.retry(key, uploads(owner)) } }
    func removeFile(key: String) { if let owner = session { fileDrafts.remove(key, uploads(owner)) } }

    private func fetch(_ attachment: Attachment, to path: String, using owner: Session,
                       progress: @escaping @MainActor (Int64) -> Void) async throws {
        let source = contentPath(attachment.id)
        try await authorized(source, using: owner) { [self] bearer in
            try await transport.download(owner.origin, source, to: path, size: attachment.size, cookie: owner.cookie, bearer: bearer, progress: progress)
        }
        guard local.size(path) == attachment.size else { throw ServiceError("network_error") }
    }

    /// Saves the file under its own name in a temporary place and returns its path, or nil after a failure.
    /// The app moves it to where the person wants it and then calls `removeDownload`.
    func download(attachment: Attachment, completion: @escaping (String?) -> Void) {
        guard let owner = session else { completion(nil); return }
        let id = attachment.id
        guard downloads[id] == nil else { return }
        state.downloads[id] = 0
        state.error = nil
        downloads[id] = Task {
            let path = local.createNamed(attachment.name)
            do {
                try await fetch(attachment, to: path, using: owner) { received in
                    guard let shown = self.state.downloads[id], received > shown else { return }
                    self.state.downloads[id] = received
                }
                try Task.checkCancellation()
                downloads[id] = nil
                state.downloads[id] = nil
                completion(path)
            } catch {
                local.removeNamed(path)
                // After a reset, the same file can already be on its way for a new session.
                if session?.id == owner.id {
                    downloads[id] = nil
                    state.downloads[id] = nil
                    if !Task.isCancelled { state.error = Self.code(error) }
                }
                completion(nil)
            }
        }
    }

    func cancelDownload(id: String) { downloads[id]?.cancel() }
    func removeDownload(path: String) { local.removeNamed(path) }
    func reportError(key: String) { state.error = key }

    /// The local copy of an image, or nil if it cannot be loaded now.
    func image(attachment: Attachment) async throws -> String? {
        let id = attachment.id
        if let path = local.image(id) { return path }
        if let running = images[id] { return await running.value }
        guard let owner = session else { return nil }
        let load = Task { [self] () -> String? in
            let path = local.create()
            defer { local.remove(path) }
            let kept = try? await imageLimit.run {
                try await fetch(attachment, to: path, using: owner) { _ in }
                try Task.checkCancellation()
                return try local.keepImage(id, path)
            }
            if session?.id == owner.id { images[id] = nil }
            return kept
        }
        images[id] = load
        return await load.value
    }

    /// Clears the channel's draft on success, unless it changed while the message was on its way.
    func send(body: String, completion: @escaping (Bool) -> Void) {
        guard !state.sending, let owner = session, let channel = state.channel, !channel.archived, canSend(body, state.files), state.connectionProblem == nil else { return }
        backToNewest()
        guard let shown = history, shown.channelId == channel.id else { return }
        let draft = draftKey(channel.id)
        let files = state.files.compactMap(\.id)
        let key = pendingKey(channel.id)
        perform(\.sending, while: { [self] in session?.id == owner.id }) { [self] in
            let text = body.trimmingCharacters(in: .whitespacesAndNewlines)
            let id = requestID(key, for: [text] + files)
            let reply = try await request("/api/v1/channels/\(pathSegment(channel.id))/messages",
                                          body: ["body": text, "requestId": id, "attachments": files], using: owner)
            // The draft and its request ID stay, so sending it again later repeats this request.
            guard session?.id == owner.id else { return }
            store.saveSetting(key: key, value: "")
            if drafts[draft]?.trimmingCharacters(in: .whitespacesAndNewlines) == text { drafts[draft] = nil }
            fileDrafts.sent(draft, files)
            showSent(reply, in: shown)
            completion(true)
        }
    }

    /// The same content repeats its request after a failure, so the server stores it once.
    private func requestID(_ key: String, for content: [String]) -> String {
        let digest = Data(SHA256.hash(data: Data(content.joined(separator: "\0").utf8))).base64EncodedString()
        let pending = store.readSetting(key: key)?.components(separatedBy: "|") ?? []
        let id = pending.count == 2 && pending[0] == digest ? pending[1].lowercased() : UUID().uuidString.lowercased()
        store.saveSetting(key: key, value: digest + "|" + id)
        return id
    }

    /// Shows the message that the server has just stored, among the newest ones.
    private func showSent(_ reply: Data, in shown: History) {
        let sent = try? JSONDecoder().decode(Message.self, from: reply)
        // The person may have opened a search result while the message was on its way.
        if state.channel?.id == shown.channelId { backToNewest() }
        let target = histories.first { $0.channelId == shown.channelId } ?? shown
        if let sent {
            target.add(sent)
            publish(target)
        }
        // The event connection announces the message too and reads the changes before it.
        if target === history && (sent == nil || !state.connected) { syncChat() }
    }

    /// Leaves the channel's draft unchanged. After a failure, the same poll from the same form repeats its request.
    func sendPoll(form: String, question: String, options: [String], completion: @escaping (Bool) -> Void) {
        guard !state.sending, let owner = session, let channel = state.channel, state.connectionProblem == nil,
              let shown = history, shown.channelId == channel.id else { return }
        let poll = PollRequest(form: form, channelId: channel.id, question: plainLine(question), options: filledOptions(options))
        perform(\.sending, while: { [self] in session?.id == owner.id }) { [self] in
            do {
                // The channel may have been archived while the form was open.
                guard !channel.archived else { throw ServiceError("channel_archived") }
                if let problem = pollProblem(poll.question, poll.options) { throw ServiceError(problem) }
                let sent = pendingPoll.flatMap { $0.repeats(poll) ? $0 : nil } ?? poll
                pendingPoll = sent
                let reply = try await request("/api/v1/channels/\(pathSegment(channel.id))/polls",
                                              body: ["requestId": sent.id, "question": sent.question, "options": sent.options],
                                              using: owner)
                guard session?.id == owner.id else { return }
                pendingPoll = nil
                showSent(reply, in: shown)
            } catch {
                if !Self.isCancellation(error), session?.id == owner.id { completion(false) }
                throw error
            }
            completion(true)
        }
    }

    func edit(message: Message, body: String, completion: @escaping (Bool) -> Void) {
        guard let channel = state.channel, !channel.archived, canSaveEdit(message, body), state.connectionProblem == nil else { return }
        action { [self] in
            try await request("/api/v1/channels/\(pathSegment(channel.id))/messages/\(pathSegment(message.id))/edit",
                              body: ["body": body.trimmingCharacters(in: .whitespacesAndNewlines), "bodyRevision": message.bodyRevision])
            completion(true)
            syncChat()
        }
    }

    func delete(message: Message) {
        guard let channel = state.channel, state.connectionProblem == nil else { return }
        action { [self] in
            try await request("/api/v1/channels/\(pathSegment(channel.id))/messages/\(pathSegment(message.id))/delete", body: [:])
            syncChat()
        }
    }

    /// Adds or withdraws the person's reaction. A repeated click waits for the first one.
    func toggleReaction(message: Message, emoji: String) {
        guard let owner = session, let channel = state.channel, !channel.archived, let member = state.membership?.participant,
              state.connectionProblem == nil, changingReactions.insert([message.id, emoji]).inserted else { return }
        let current = state.messages?.first { $0.id == message.id } ?? message
        let active = !current.reactions.contains { $0.emoji == emoji && $0.includes(participantId: member.id) }
        state.error = nil
        Task {
            do {
                try await request("/api/v1/channels/\(pathSegment(channel.id))/messages/\(pathSegment(message.id))/reactions",
                                  body: ["emoji": emoji, "active": active], using: owner)
            } catch where Self.isCancellation(error) {
            } catch { if session?.id == owner.id { state.error = Self.code(error) } }
            guard session?.id == owner.id else { return }
            changingReactions.remove([message.id, emoji])
            // A failure can mean that the shown message is out of date.
            syncChat()
        }
    }

    /// Votes for the option or takes the vote back. A repeated click waits for the first one.
    func toggleVote(message: Message, option: Int32) {
        guard let owner = session, let channel = state.channel, !channel.archived, let member = state.membership?.participant,
              state.connectionProblem == nil else { return }
        let current = state.messages?.first { $0.id == message.id } ?? message
        guard let poll = current.poll, poll.closedAt == nil, poll.options.indices.contains(Int(option)) else { return }
        let vote = Vote(messageID: message.id, option: option)
        let synced = syncedVotes[vote].flatMap { $0.revision > current.revision ? $0.active : nil }
        let active = !(synced ?? poll.options[Int(option)].includes(participantId: member.id))
        // The answer of a fast server arrives between the two clicks of a double click.
        if let lastVote, lastVote.vote == vote, lastVote.at.duration(to: .now) < .milliseconds(500) { return }
        guard changingVotes.insert(vote).inserted else { return }
        lastVote = (vote, .now)
        state.error = nil
        Task {
            do {
                let reply = try await request("/api/v1/channels/\(pathSegment(channel.id))/messages/\(pathSegment(message.id))/votes",
                                  body: ["option": option, "active": active], using: owner)
                if session?.id == owner.id {
                    syncedVotes[vote] = (active, try JSONDecoder().decode(VoteSaved.self, from: reply).revision)
                    pruneVotes(state.messages)
                }
            } catch where Self.isCancellation(error) {
            } catch {
                if session?.id == owner.id {
                    if lastVote?.vote == vote { lastVote = nil }
                    state.error = Self.code(error)
                }
            }
            guard session?.id == owner.id else { return }
            changingVotes.remove(vote)
            // A failure can mean that the shown poll is out of date.
            syncChat()
        }
    }

    func closePoll(message: Message) {
        guard !state.busy, let owner = session, let channel = state.channel, state.connectionProblem == nil else { return }
        perform(\.busy, while: { [self] in session?.id == owner.id }) { [self] in
            try await request("/api/v1/channels/\(pathSegment(channel.id))/messages/\(pathSegment(message.id))/close",
                              body: [:], using: owner)
            guard session?.id == owner.id else { return }
            syncChat()
        }
    }

    func requestVoice(channel: Channel, start: @escaping (VoiceGrant) -> Void) {
        guard channel.kind == "voice", !channel.archived else { return }
        openVoice(channel, resume: nil, start: start)
    }

    func recoverVoice(identity: String, start: @escaping (VoiceGrant) -> Void) {
        Task {
            while state.joiningVoice && grant?.identity == identity { try? await Task.sleep(for: .milliseconds(30)) }
            if grant?.identity == identity, let channel = state.voice?.channel { openVoice(channel, resume: identity, start: start) }
        }
    }

    private func openVoice(_ channel: Channel, resume: String?, start: @escaping (VoiceGrant) -> Void) {
        guard state.connectionProblem == nil, !state.joiningVoice, let owner = session else { return }
        let generation = UUID()
        voiceID = generation
        perform(\.joiningVoice) { [self] in
            var payload = ["channelId": channel.id]
            payload["resumeIdentity"] = resume
            do {
                let incoming = try await JSONDecoder().decode(VoiceGrant.self, from: request("/api/v1/voice/grant", body: payload, using: owner))
                guard generation == voiceID, incoming.channelId == channel.id, incoming.url == "ws" + owner.origin.dropFirst(4) + "/livekit" else {
                    _ = try? await request("/api/v1/voice/leave", body: ["identity": incoming.identity], using: owner)
                    if generation == voiceID { throw ServiceError("voice_error") }
                    return
                }
                grant = incoming
                let deafened = resume != nil && state.voice?.deafened == true
                state.voice = VoiceState(channel: channel, canPublish: incoming.canPublish, deafened: deafened)
                start(incoming)
            } catch {
                if generation == voiceID { cancelVoice(); throw error }
            }
        }
    }

    func voiceUpdate(identity: String, connected: Bool, microphone: Bool, deafened: Bool, peers: [VoicePeer]) {
        guard grant?.identity == identity, var voice = state.voice else { return }
        voice.connected = connected
        voice.microphone = microphone
        voice.deafened = deafened
        voice.peers = peers
        state.voice = voice
    }

    func voiceEnded(identity: String, failed: Bool) {
        guard identity == grant?.identity else { return }
        cancelVoice()
        if failed { state.error = "voice_error" }
    }

    func cancelVoice() {
        voiceID = UUID()
        let prior = grant
        grant = nil
        if state.voice != nil { state.voice = nil }
        if let prior, let owner = session {
            Task { try? await request("/api/v1/voice/leave", body: ["identity": prior.identity], using: owner) }
        }
    }

    func setAdmission(_ open: Bool) { state.installation?.openAdmission = open }
    func dismissError() { state.error = nil }

    func signOut() {
        action { [self] in
            guard let owner = session else { return }
            store.removeSecret(key: (owner.staff ? "staff:" : "guest:") + owner.origin)
            let installation = state.installation
            reset()
            state.origin = owner.origin
            state.installation = installation
            if owner.staff {
                do { try await request("/api/auth/sign-out", body: [:], using: owner) }
                catch { state.error = "remote_sign_out_unconfirmed" }
            }
        }
    }

    /// Reports the outcome to the form, which stays open after an error.
    func changePassword(current: String, replacement: String, repeated: String, completion: @escaping (String?) -> Void) {
        guard replacement == repeated else { completion("passwordMismatch"); return }
        guard (12...128).contains(replacement.unicodeScalars.count) else { completion("invalid_password"); return }
        action { [self] in
            do {
                try await request("/api/auth/account/password", body: ["currentPassword": current, "newPassword": replacement])
                completion(nil)
            } catch { completion(Self.code((error as? ServiceError)?.forPassword ?? error)) }
        }
    }

    /// Keeps this session when the server cannot end the others, so the person can try again.
    func signOutEverywhere() {
        action { [self] in
            guard let owner = session else { return }
            do { try await request("/api/auth/revoke-sessions", body: [:], using: owner) }
            catch let error as ServiceError where error.status == 401 { }
            store.removeSecret(key: "staff:" + owner.origin)
            let installation = state.installation
            reset()
            state.origin = owner.origin
            state.installation = installation
        }
    }

    func switchServer() {
        guard !state.busy else { return }
        store.saveSetting(key: Self.lastServer, value: "")
        unreachableServer = nil
        reset()
    }

    private func reset() {
        eventLoop?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        cancelVoice()
        session = nil
        token = nil
        stopMemberSync()
        memberFailures = 0
        history?.cancel()
        history = nil
        opened = nil
        histories = []
        pendingPoll = nil
        changingReactions = []
        changingVotes = []
        lastVote = nil
        syncedVotes = [:]
        stopSearch()
        report?.cancel()
        report = nil
        stopVerification()
        unread = Unread()
        fileDrafts.clear()
        downloads.values.forEach { $0.cancel() }
        downloads = [:]
        images.values.forEach { $0.cancel() }
        images = [:]
        local.clear()
        state = CommunityState(savedServers: state.savedServers, busy: state.busy)
    }
}

/// `after` is missing on older servers, where the first page always holds the newest messages.
private struct Page: Decodable {
    let messages: [Message]
    let before, revision: Int64
    let after: Int64?
}

/// One text channel's loaded messages. They outlive the visit, so returning shows them at once.
@MainActor
private final class History {
    let channelId: String
    /// The chosen message of an opened window. Nil for the live history.
    let around: Int64?
    var messages: [Message]?
    var revision: Int64?
    var before: Int64 = 0
    /// The newest loaded message while newer ones exist, otherwise 0.
    var after: Int64 = 0
    /// Set until all changes since the loaded pages are read.
    var catchingUp: Bool
    var newer: Task<Void, Never>?
    var sync: Task<Void, Never>?
    var syncID: UUID?
    var older: Task<Void, Never>?
    var stale = false
    var waiting = false
    var failures = 0
    var reported: String?
    private var turn: Task<Void, Error>?

    init(channelId: String, around: Int64? = nil) {
        self.channelId = channelId
        self.around = around
        catchingUp = around != nil
    }

    /// Whether newer messages may exist that are not on screen.
    var newerArrived = false
    var suspendsRead: Bool { messages == nil && around != nil || after != 0 || catchingUp }

    /// Adds a page. Messages that are already here can be newer than the page.
    func merge(_ page: [Message]) {
        var items = Dictionary(uniqueKeysWithValues: page.map { ($0.id, $0) })
        for message in messages ?? [] { items[message.id] = message }
        messages = items.values.sorted { $0.sequence < $1.sequence }
    }

    /// Page reads and change reads take turns, so a late page cannot restore a deleted message.
    func exclusively(_ work: @escaping () async throws -> Void) async throws {
        let previous = turn
        let next = Task {
            _ = await previous?.result
            try Task.checkCancellation()
            try await work()
        }
        turn = next
        try await withTaskCancellationHandler { try await next.value } onCancel: { next.cancel() }
    }

    /// Shows a sent message before the event that announces it.
    func add(_ message: Message) {
        // Changes up to the known revision are applied already, possibly with its deletion.
        guard let revision, message.revision > revision else { return }
        if (messages?.last?.sequence ?? 0) < message.sequence {
            if messages == nil { messages = [] }
            messages?.append(message)
            return
        }
        var items = messages ?? []
        let index = items.firstIndex { $0.sequence >= message.sequence } ?? items.endIndex
        if index < items.endIndex && items[index].id == message.id {
            if items[index].revision >= message.revision { return }
            items[index] = message
        } else {
            items.insert(message, at: index)
        }
        messages = items
    }

    func trimCache() {
        guard let messages, messages.count > 500 else { return }
        let recent = messages.suffix(500)
        before = recent[recent.startIndex].sequence
        self.messages = Array(recent)
    }

    /// Adds an announced message if it directly follows the known revision. Otherwise the changes must be read.
    func receive(_ message: Message, after previous: Int64) -> Bool {
        guard revision == previous else { return false }
        add(message)
        revision = message.revision
        return true
    }

    func stopSync() {
        sync?.cancel()
        sync = nil
        syncID = nil
        waiting = false
    }

    func cancel() {
        stopSync()
        older?.cancel()
        older = nil
        newer?.cancel()
        newer = nil
    }
}

/// Waits between half and all of a delay that doubles with every attempt.
private func retryDelay(_ attempt: Int, base: Duration = .seconds(1)) -> Duration {
    let ceiling = min(.seconds(30), base * (1 << min(attempt, 10)))
    return ceiling * Double.random(in: 0.5...1)
}
