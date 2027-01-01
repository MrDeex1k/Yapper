import Foundation

#if os(iOS)
import YapperShared

typealias CommunityClient = MobileClient
typealias CommunityState = MobileState
typealias CredentialStore = DeviceStore

let maxFileBytes = AttachmentsKt.MAX_FILE_BYTES
let reactionChoices = ReactionsKt.reactionChoices
let quickReactions = Int(ReactionsKt.QUICK_REACTIONS)
let minPollOptions = Int(PollsKt.MIN_POLL_OPTIONS)
let maxPollOptions = Int(PollsKt.MAX_POLL_OPTIONS)
let maxPollQuestion = Int(PollsKt.MAX_POLL_QUESTION)
let maxPollOption = Int(PollsKt.MAX_POLL_OPTION)
let shownVoters = PollsKt.SHOWN_VOTERS

func appleText(_ language: String, _ key: String) -> String { CopyKt.mobileText(locale: language, key: key) }
func validChatMessage(_ body: String) -> Bool { PendingSendsKt.validMessage(body: body) }
func chatMessageLength(_ body: String) -> Int32 { PendingSendsKt.messageLength(body: body) }
func canSend(_ body: String, _ files: [DraftFile]) -> Bool { AttachmentsKt.canSend(body: body, files: files) }
func canSaveEdit(_ message: Message, _ body: String) -> Bool { AttachmentsKt.canSaveEdit(message: message, body: body) }
func fileSize(_ bytes: Int64, _ language: String) -> String { AttachmentsKt.fileSize(bytes: bytes, locale: language) }
func reactionName(_ emoji: String, _ language: String) -> String { ReactionsKt.reactionName(emoji: emoji, locale: language) }
func pollProblem(_ question: String, _ options: [String]) -> String? { PollsKt.pollProblem(question: question, options: options) }
func pollLineLength(_ text: String) -> Int32 { PollsKt.pollLineLength(text: text) }
func staffSectionsForRole(_ role: String) -> [String] { StaffKt.staffSections(role: role) }
func appleBool(_ value: KotlinBoolean) -> Bool { value.boolValue }

extension MobileClient {
    // Objective-C reserves names that start with "new", so Kotlin exports this one with a prefix.
    func newLocalFile() -> String { doNewLocalFile() }
}

extension Attachment: @retroactive Identifiable {}

extension MobileState {
    /// The bytes that a running download has received.
    func received(_ id: String) -> Int64? { downloads[id]?.int64Value }
}
#endif
