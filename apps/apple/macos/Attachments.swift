import Foundation

let maxFiles = 4
let maxFileBytes: Int64 = 100 * 1024 * 1024

struct AttachmentImage: Decodable {
    let type: String
    let width, height: Int
}

/// A file in a message. Only images that every client can show have an `image`.
struct Attachment: Decodable, Identifiable {
    let id, name: String
    let size: Int64
    let image: AttachmentImage?
}

/// A file that the person chose, before its content is read. The size is 0 if the system does not know it.
struct PickedFile { let name: String; let size: Int64 }

/// A file being added to a message. Only a ready one has an `id` that a message can carry.
struct DraftFile {
    let key, name: String
    var size: Int64
    var id: String?
    var sentBytes: Int64 = 0
    var error: String?
    /// The app's own copy of the content, which it keeps until the upload succeeds.
    var path: String?

    /// A retry cannot help a file that the server refuses for what it is, or one that could not be read.
    var canRetry: Bool {
        guard path != nil, let error else { return false }
        return !["attachment_too_large", "invalid_image"].contains(error)
    }
    var progress: Float { size > 0 ? min(1, max(0, Float(sentBytes) / Float(size))) : 0 }
}

private func isBlank(_ body: String) -> Bool { body.allSatisfy(\.isWhitespace) }

func canSend(_ body: String, _ files: [DraftFile]) -> Bool {
    (validChatMessage(body) || !files.isEmpty && isBlank(body)) && files.allSatisfy { $0.id != nil }
}

/// A message with files can lose its text, but another message cannot.
func canSaveEdit(_ message: Message, _ body: String) -> Bool {
    validChatMessage(body) || !message.attachments.isEmpty && isBlank(body)
}

func fileSize(_ bytes: Int64, _ language: String) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"]
    var unit = 0
    while unit < units.count - 1 && bytes >> (10 * (unit + 1)) > 0 { unit += 1 }
    let tenths = Int64((Double(bytes) / Double(Int64(1) << (10 * unit)) * 10 + 0.5).rounded(.down))
    let fraction = tenths % 10 == 0 ? "" : (language == "pl" ? "," : ".") + String(tenths % 10)
    return "\(tenths / 10)\(fraction) \(units[unit])"
}

extension CommunityState {
    /// The bytes that a running download has received.
    func received(_ id: String) -> Int64? { downloads[id] }
}
