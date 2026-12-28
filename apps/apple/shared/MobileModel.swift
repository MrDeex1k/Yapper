#if os(macOS)
import AVFoundation
#else
import AVFAudio
#endif
import Foundation
import LiveKit
import Network
import Security
import SwiftUI
#if os(iOS)
import YapperShared
#endif

private final class SessionStore: NSObject, CredentialStore {
    private let preferences = UserDefaults.standard

    private func query(_ key: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "\(Bundle.main.bundleIdentifier!).session.v1",
            kSecAttrAccount as String: key,
        ]
    }

    func readSecret(key: String) -> String? {
        var options = query(key)
        options[kSecReturnData as String] = true
        options[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(options as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    func saveSecret(key: String, value: String) -> Bool {
        let match = query(key)
        let data = Data(value.utf8)
        var attributes = match
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(attributes as CFDictionary, nil)
        if status == errSecDuplicateItem {
            return SecItemUpdate(
                match as CFDictionary, [kSecValueData as String: data] as CFDictionary
            ) == errSecSuccess
        }
        return status == errSecSuccess
    }

    func removeSecret(key: String) { SecItemDelete(query(key) as CFDictionary) }
    func readSetting(key: String) -> String? { preferences.string(forKey: key) }
    func saveSetting(key: String, value: String) { preferences.set(value, forKey: key) }
}

@MainActor
final class CommunityModel: NSObject, ObservableObject, RoomDelegate {
    @Published private(set) var state: CommunityState
    @Published private(set) var language: String
    @Published var localError: String?
    /// Temporary files that still need a place chosen by the person.
    @Published var downloaded: [URL] = []
    @Published var microphoneOnJoin = UserDefaults.standard.bool(forKey: "microphoneOnJoin") {
        didSet { UserDefaults.standard.set(microphoneOnJoin, forKey: "microphoneOnJoin") }
    }

    @Published var searchOpen = false
    #if os(iOS)
    @Published var messageOverlayOpen = false
    #endif

    let client: CommunityClient
    #if os(macOS)
    private let attention = Attention()
    /// Set by the window, because only a view can open one.
    var showWindow: (() -> Void)?
    var windowOpen = false { didSet { lookedAt() } }
    #endif
    private let store: SessionStore
    private var room: Room?
    private var grant: VoiceGrant?
    private var connection: Task<Void, Never>?
    private var deafened = false
    private var established = false
    private var stable = false
    private var connectedAt: ContinuousClock.Instant?
    private let stableCall = Duration.seconds(10)
    private var recovering = false
    /// The newest change is last. Only people who are not at full volume are listed.
    @Published private var volumes: [PersonVolume] = []
    private let mic = MicrophoneIntent()
    private var micCommand: Task<Void, Never>?
    /// Reasons why others cannot hear this microphone now.
    private enum Gap { case connection, background, audioInterruption }
    private var gaps: Set<Gap> = []
    private let network = NWPathMonitor()
    private var route: (online: Bool, interface: String?)?

    override init() {
        let settings = SessionStore()
        store = settings
        #if DEBUG
        let debugLoopback = true
        #else
        let debugLoopback = false
        #endif
        let client = CommunityClient(store: settings, debugLoopback: debugLoopback,
                                     cacheDirectory: URL.cachesDirectory.appending(path: "Yapper").path(percentEncoded: false))
        self.client = client
        state = client.state
        volumes = settings.readSetting(key: Self.volumesKey)
            .flatMap { try? JSONDecoder().decode([PersonVolume].self, from: Data($0.utf8)) } ?? []
        language = settings.readSetting(key: "locale")
            ?? (Locale.current.language.languageCode?.identifier == "pl" ? "pl" : "en")
        super.init()
        client.observe { [weak self] state in
            guard let self else { return }
            #if os(iOS)
            if (self.state.voice != nil) != (state.voice != nil) {
                UIApplication.shared.isIdleTimerDisabled = state.voice != nil
            }
            #endif
            if self.state.channel?.id != state.channel?.id || self.state.origin != state.origin || state.membership == nil {
                searchOpen = false
            }
            self.state = state
            if state.membership == nil && !downloaded.isEmpty { downloaded = [] }
            #if os(macOS)
            attention.update(state.missed ? state.unread.union([state.channel?.id].compactMap { $0 }) : state.unread)
            #endif
            if state.connectionProblem != nil && room != nil { closeVoice(failed: false) }
        }
        client.resume()
        watchConnectivity()
    }

    private func watchConnectivity() {
        network.pathUpdateHandler = { [weak self] path in
            let next = (online: path.status == .satisfied, interface: path.availableInterfaces.first?.name)
            Task { @MainActor in self?.routeChanged(to: next) }
        }
        network.start(queue: .main)
        #if os(iOS)
        observe(UIApplication.didEnterBackgroundNotification) { model, _ in
            model.client.backgrounded()
            model.beginGap(.background)
        }
        observe(UIApplication.didBecomeActiveNotification) { model, _ in
            model.client.foregrounded()
            // The system does not always announce the end of an interruption.
            model.endGaps([.background, .audioInterruption])
        }
        observe(AVAudioSession.interruptionNotification) { model, type in
            if type == AVAudioSession.InterruptionType.began.rawValue { model.beginGap(.audioInterruption) }
            else { model.endGaps([.audioInterruption]) }
        }
        #else
        observe(NSApplication.didBecomeActiveNotification) { model, _ in model.lookedAt() }
        observe(NSApplication.didResignActiveNotification) { model, _ in model.client.backgrounded() }
        observe(NSWorkspace.didWakeNotification, in: NSWorkspace.shared.notificationCenter) { model, _ in model.lookedAt() }
        client.onUnseenMessage = { [weak self] channel in
            guard let self else { return }
            attention.notify(channel: channel, text: text("newMessage"))
        }
        attention.open = { [weak self] id in
            guard let self else { return }
            showApp()
            if let channel = state.membership?.channels.first(where: { $0.id == id }) { client.select(channel: channel) }
        }
        #endif
    }

    #if os(macOS)
    private func lookedAt() { client.foregrounded(visible: windowOpen && NSApp.isActive) }

    func showApp() {
        showWindow?()
        // NSApp.activate() is only a request, and macOS can leave the window behind the app in use.
        NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: NSWorkspace.OpenConfiguration())
    }

    /// Another dialog keeps its place, so the search opens only over a free window.
    func openSearch() {
        guard state.membership != nil else { return }
        if !windowOpen || !NSApp.isActive || NSApp.keyWindow?.canBecomeMain != true { showApp() }
        guard !NSApp.windows.contains(where: { $0.attachedSheet != nil }) else { return }
        searchOpen = true
    }

    /// Text channels in the order of the sidebar.
    private var textChannels: [Channel] {
        guard let member = state.membership else { return [] }
        return ([""] + member.categories.map(\.id)).flatMap { category in
            member.channels.filter { $0.kind == "text" && $0.categoryId == category }
        }
    }

    func selectChannel(offset: Int) {
        let channels = textChannels
        guard !channels.isEmpty else { return }
        let current = channels.firstIndex { $0.id == state.channel?.id }
        let next = current.map { ($0 + offset + channels.count) % channels.count } ?? 0
        client.select(channel: channels[next])
    }
    #endif

    private func observe(_ name: Notification.Name, in center: NotificationCenter = .default,
                         _ handle: @escaping @MainActor (CommunityModel, UInt?) -> Void) {
        center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
            #if os(iOS)
            let interruption = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            #else
            let interruption: UInt? = nil
            #endif
            MainActor.assumeIsolated { if let self { handle(self, interruption) } }
        }
    }

    private func routeChanged(to next: (online: Bool, interface: String?)) {
        defer { route = next }
        // The first report only describes the network that the app started with.
        guard let route, next.online, !route.online || route.interface != next.interface else { return }
        client.networkAvailable()
    }

    /// Whether the person is one of those who chose the emoji.
    func reacted(_ reaction: Reaction) -> Bool {
        state.membership.map { reaction.includes(participantId: $0.participant.id) } ?? false
    }
    func text(_ key: String) -> String { appleText(language, key) }

    func changeLanguage() {
        language = language == "pl" ? "en" : "pl"
        store.saveSetting(key: "locale", value: language)
    }

    func joinVoice(_ channel: Channel) {
        guard state.voice?.channel.id != channel.id, !state.joiningVoice else { return }
        leaveVoice()
        client.requestVoice(channel: channel) { [weak self] in self?.startVoice($0, recovery: false) }
    }

    private func startVoice(_ grant: VoiceGrant, recovery: Bool) {
        let session = Room(delegate: self)
        room = session
        self.grant = grant
        established = false
        stable = false
        connectedAt = nil
        recovering = recovery
        if !recovery { deafened = false }
        connection = Task { [weak self] in
            do {
                try await session.connect(url: grant.url, token: grant.token)
                guard let self, self.room === session else { return }
                self.established = true
                self.connectedAt = .now
                self.refreshVoice(session)
                if !recovery && self.microphoneOnJoin && self.canUseMicrophone {
                    #if os(macOS)
                    if !UserDefaults.standard.bool(forKey: "foregroundPushToTalk") { self.setMicrophone(true) }
                    #else
                    self.setMicrophone(true)
                    #endif
                }
            } catch {
                if self?.room === session { self?.closeVoice(failed: true) }
            }
        }
    }

    private var canUseMicrophone: Bool {
        state.voice?.connected == true && grant?.canPublish == true && !deafened
    }

    func toggleMic() {
        if canUseMicrophone { setMicrophone(!mic.enabled) }
    }

    #if os(macOS)
    func setPushToTalkHeld(_ held: Bool) {
        if !held || canUseMicrophone { setMicrophone(held) }
    }
    #endif

    private func setMicrophone(_ enabled: Bool) {
        guard room != nil else { return }
        mic.update(enabled: enabled)
        applyMicrophone()
    }

    /// Mutes while others cannot hear this microphone. It returns by itself only after a short gap.
    private func beginGap(_ gap: Gap) {
        guard let room else { return }
        gaps.insert(gap)
        #if os(macOS)
        let held = UserDefaults.standard.bool(forKey: "foregroundPushToTalk")
        #else
        let held = false
        #endif
        mic.interrupt(now: Self.now, live: !held && room.localParticipant.isMicrophoneEnabled())
        applyMicrophone()
    }

    private func endGaps(_ ended: Set<Gap>) {
        guard let room, !gaps.isDisjoint(with: ended) else { return }
        gaps.subtract(ended)
        // A moderator can mute the participant during the gap.
        if gaps.isEmpty && mic.resume(now: Self.now) && canUseMicrophone && room.localParticipant.permissions.canPublish {
            setMicrophone(true)
        }
    }

    /// Milliseconds on a clock that also runs while the device sleeps.
    private static var now: Int64 { Int64(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1_000_000) }

    private func applyMicrophone() {
        guard let session = room, micCommand == nil else { return }
        micCommand = Task {
            defer { if room === session { micCommand = nil } }
            while room === session && !Task.isCancelled {
                let revision = mic.revision
                let target = mic.enabled && canUseMicrophone
                if target {
                    #if os(macOS)
                    let allowed = await AVCaptureDevice.requestAccess(for: .audio)
                    #else
                    let allowed = await AVAudioApplication.requestRecordPermission()
                    #endif
                    guard room === session, !Task.isCancelled else { return }
                    guard revision == mic.revision && canUseMicrophone else { continue }
                    if !allowed {
                        mic.update(enabled: false)
                        localError = "microphone_denied"
                        return
                    }
                }
                do {
                    try await session.localParticipant.setMicrophone(enabled: target)
                } catch {
                    guard room === session, !Task.isCancelled else { return }
                    if !target && session.localParticipant.isMicrophoneEnabled() {
                        closeVoice(failed: true)
                        return
                    }
                    if revision == mic.revision {
                        mic.update(enabled: false)
                        localError = "voice_error"
                        refreshVoice(session)
                        return
                    }
                }
                refreshVoice(session)
                if revision == mic.revision { return }
            }
        }
    }

    func toggleDeafen() {
        guard let room else { return }
        deafened.toggle()
        if deafened { setMicrophone(false) }
        applyParticipantVolume(room, target: nil)
        refreshVoice(room)
    }

    private struct PersonVolume: Codable {
        let id: String
        let level: Double
    }

    private static let volumesKey = "voiceVolumes"
    private static let keptVolumes = 200

    func volume(_ id: String) -> Double { volumes.first { $0.id == id }?.level ?? 1 }

    func changeVolume(_ id: String, _ level: Double) {
        let others = volumes.filter { $0.id != id }
        volumes = level == 1 ? others : (others + [PersonVolume(id: id, level: level)]).suffix(Self.keptVolumes)
        if let data = try? JSONEncoder().encode(volumes) {
            store.saveSetting(key: Self.volumesKey, value: String(decoding: data, as: UTF8.self))
        }
        if let room { applyParticipantVolume(room, target: id) }
    }

    private func applyParticipantVolume(_ session: Room, target: String?) {
        for participant in session.remoteParticipants.values {
            guard let identity = participant.identity?.stringValue else { continue }
            let id = identity.components(separatedBy: ":").first ?? identity
            if let target, target != id { continue }
            let level = deafened ? 0 : volume(id)
            for track in participant.audioTracks.compactMap({ $0.track as? RemoteAudioTrack }) {
                track.volume = level
            }
        }
    }

    private func refreshVoice(_ session: Room) {
        guard room === session, let grant else { return }
        let speaking = Set(session.activeSpeakers.compactMap { $0.identity?.stringValue })
        let remote = session.remoteParticipants.values.compactMap { participant -> VoicePeer? in
            guard let identity = participant.identity?.stringValue else { return nil }
            let id = identity.components(separatedBy: ":").first ?? identity
            return VoicePeer(id: id, name: participant.name ?? id, speaking: speaking.contains(identity), local: false, microphoneMuted: !participant.isMicrophoneEnabled(), mediaIdentity: identity)
        }.sorted { $0.name < $1.name }
        let peers: [VoicePeer]
        if let me = state.membership?.participant, session.connectionState == .connected {
            peers = [VoicePeer(id: me.id, name: me.nickname, speaking: speaking.contains(grant.identity), local: true, microphoneMuted: !session.localParticipant.isMicrophoneEnabled(), mediaIdentity: grant.identity)] + remote
        } else {
            peers = remote
        }
        client.voiceUpdate(identity: grant.identity, connected: session.connectionState == .connected,
                           microphone: session.localParticipant.isMicrophoneEnabled(), deafened: deafened, peers: peers)
    }

    func leaveVoice() {
        closeVoice(failed: false)
        client.cancelVoice()
    }

    private func closeVoice(failed: Bool, willRecover: Bool = false) {
        guard let session = room else { return }
        let current = grant
        room = nil
        grant = nil
        connection?.cancel()
        connection = nil
        gaps = []
        mic.update(enabled: false)
        micCommand?.cancel()
        micCommand = nil
        if !willRecover { deafened = false }
        Task { await session.disconnect() }
        if let current, !willRecover { client.voiceEnded(identity: current.identity, failed: failed) }
    }

    nonisolated func room(_ room: Room, didUpdateConnectionState state: ConnectionState, from _: ConnectionState) {
        Task { @MainActor in
            guard self.room === room else { return }
            if state == .reconnecting {
                self.endConnectedPeriod()
                self.beginGap(.connection)
            } else if state == .connected && self.established {
                self.connectedAt = self.connectedAt ?? .now
            }
            self.refreshVoice(room)
            if state == .connected { self.endGaps([.connection]) }
        }
    }

    nonisolated func room(_ room: Room, didDisconnectWithError error: LiveKitError?) {
        Task { @MainActor [weak self] in self?.handleUnexpectedDisconnect(room, error: error) }
    }

    /// Time spent reconnecting does not count towards a stable call.
    private func endConnectedPeriod() {
        if let connectedAt, .now - connectedAt >= stableCall { stable = true }
        connectedAt = nil
    }

    private func handleUnexpectedDisconnect(_ session: Room, error: LiveKitError?) {
        guard room === session, let grant else { return }
        let transient = error.map { [.network, .timedOut, .serverShutdown, .stateMismatch].contains($0.type) } ?? false
        // A room that drops again right after its recovery is not worth another attempt.
        endConnectedPeriod()
        let resume = established && (!recovering || stable) && transient
        closeVoice(failed: true, willRecover: resume)
        if resume {
            client.recoverVoice(identity: grant.identity) { [weak self] in self?.startVoice($0, recovery: true) }
        }
    }

    nonisolated func room(_ room: Room, participantDidConnect participant: RemoteParticipant) {
        Task { @MainActor in self.refreshVoice(room) }
    }

    nonisolated func room(_ room: Room, participantDidDisconnect participant: RemoteParticipant) {
        Task { @MainActor in self.refreshVoice(room) }
    }

    nonisolated func room(_ room: Room, participant _: LiveKit.Participant, trackPublication _: TrackPublication, didUpdateIsMuted _: Bool) {
        Task { @MainActor in self.refreshVoice(room) }
    }

    nonisolated func room(_ room: Room, didUpdateSpeakingParticipants participants: [LiveKit.Participant]) {
        Task { @MainActor in self.refreshVoice(room) }
    }

    nonisolated func room(_ room: Room, participant: RemoteParticipant, didSubscribeTrack publication: RemoteTrackPublication) {
        let id = participant.identity?.stringValue.components(separatedBy: ":").first
        Task { @MainActor in
            guard self.room === room else { return }
            self.applyParticipantVolume(room, target: id)
            self.refreshVoice(room)
        }
    }
}
