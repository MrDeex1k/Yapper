import Foundation

struct Installation: Decodable {
    let name: String
    let configured: Bool
    var openAdmission: Bool
}

struct Member: Decodable { let id, nickname, role: String }
struct Category: Decodable, Equatable { let id, name: String }
struct Channel: Decodable, Equatable {
    let id, name, kind, categoryId: String
    let archived: Bool
}
struct Membership: Decodable {
    let participant: Member
    let channels: [Channel]
    let categories: [Category]
    let account: Bool
    /// Channels with unread messages, as the server knew them during this read. Older servers omit it.
    let unread: [String]?
}
struct Message: Decodable {
    let id, authorId, nickname, body, createdAt: String
    /// The revision changes with everything that others see, and the body revision only with the text.
    let sequence, revision, bodyRevision: Int64
    let editedAt: String?
    let attachments: [Attachment]
    let reactions: [Reaction]
    let poll: Poll?
}
/// A part of a found text. Matching parts are marked in the results.
struct Segment: Decodable {
    let text: String
    let match: Bool
}
struct SearchResult: Decodable {
    let messageId, channelId, nickname, createdAt: String
    let sequence: Int64
    let excerpt: [Segment]
    let fileName: [Segment]?
}
/// The query and its results stay in memory only.
struct MessageSearchState {
    var query = ""
    /// The channel to search, or nil for all channels.
    var channelId: String?
    var results: [SearchResult] = []
    /// Where the next page starts, or 0 after the last one.
    var before: Int64 = 0
    var submitted = false
    var loading = false
    var loadingMore = false
    var error: String?
}
struct SavedServer: Codable { let name, origin: String }
struct VoiceGrant: Decodable {
    let url, token, identity, channelId: String
    let canPublish: Bool
}
struct VoicePeer { let id, name: String; let speaking, local, microphoneMuted: Bool; let mediaIdentity: String }
struct VoiceState {
    let channel: Channel
    let canPublish: Bool
    var connected = false
    var microphone = false
    var deafened = false
    var peers: [VoicePeer] = []
}
struct CommunityState {
    var origin = ""
    var installation: Installation?
    var membership: Membership?
    var channel: Channel?
    var messages: [Message]?
    var hasOlder = false
    var hasNewer = false
    /// The shown messages are a part of the history that a search result opened.
    var openedWindow = false
    /// The opened window has not read all changes since its messages were loaded.
    var catchingUp = false
    /// The message that the person chose in the search.
    var targetSequence: Int64?
    /// Changes with every jump to a chosen message or back to the newest one.
    var navigation: Int64 = 0
    /// Someone else wrote while an older part of the history is open.
    var newerArrived = false
    var search = MessageSearchState()
    /// Channels with messages that the person has not read on any device.
    var unread: Set<String> = []
    /// The open channel got messages while the person looked at something else.
    var missed = false
    var savedServers: [SavedServer] = []
    var voice: VoiceState?
    var connected = false
    var connectionProblem: String?
    var busy = false
    var sending = false
    var loadingOlder = false
    var loadingNewer = false
    var joiningVoice = false
    /// Files of the message being written in the open channel.
    var files: [DraftFile] = []
    /// Received bytes of the running downloads by file.
    var downloads: [String: Int64] = [:]
    var error: String?
}

protocol CredentialStore {
    func readSecret(key: String) -> String?
    func saveSecret(key: String, value: String) -> Bool
    func removeSecret(key: String)
    func readSetting(key: String) -> String?
    func saveSetting(key: String, value: String)
}

/// Whether the user wants the microphone on, including its return after a short interruption.
final class MicrophoneIntent {
    private static let longestGap: Int64 = 10_000
    private(set) var enabled = false
    private(set) var revision = 0
    private var returnBy: Int64?

    /// Records a decision. It also cancels a pending return, so a mute during a gap stays.
    func update(enabled: Bool) {
        self.enabled = enabled
        revision += 1
        returnBy = nil
    }

    /// Mutes for a gap. `live` tells whether others could hear this microphone until now.
    func interrupt(now: Int64, live: Bool) {
        let deadline = enabled && live ? now + Self.longestGap : returnBy
        update(enabled: false)
        returnBy = deadline
    }

    /// Ends the gap and tells whether the microphone should return.
    func resume(now: Int64) -> Bool {
        defer { returnBy = nil }
        return returnBy.map { now <= $0 } ?? false
    }
}

func appleText(_ language: String, _ key: String) -> String {
    let resource = Bundle.main.url(forResource: language, withExtension: "lproj").flatMap(Bundle.init(url:))
    let bundle = resource ?? .main
    let fallback = bundle.localizedString(forKey: "service_unavailable", value: nil, table: "Desktop")
    return bundle.localizedString(forKey: key, value: fallback, table: "Desktop")
}

func chatMessageLength(_ body: String) -> Int { body.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.count }
func validChatMessage(_ body: String) -> Bool {
    let trimmed = body.trimmingCharacters(in: .whitespacesAndNewlines)
    return (1...2000).contains(trimmed.unicodeScalars.count) && !trimmed.unicodeScalars.contains {
        ($0.value < 32 || (127...159).contains($0.value)) && $0 != "\n" && $0 != "\t"
    }
}
func appleBool(_ value: Bool) -> Bool { value }
