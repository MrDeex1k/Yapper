/// Channels with messages from other people that this participant has not read on any device.
struct Unread {
    /// The newest announced sequence of each marked channel, or 0 when only the server knows it.
    private var marks: [String: Int64] = [:]
    private var reported: [String: Int64] = [:]
    private var pending: [String: Int64] = [:]
    /// Channels that changed after the last membership read started. Its answer may be older.
    private var changed: Set<String> = []
    private var open: String?

    var channels: Set<String> { Set(marks.keys) }
    var hasReports: Bool { !pending.isEmpty }

    /// Someone else wrote a message.
    mutating func announce(_ channelId: String, sequence: Int64) {
        guard channelId != open else { return }
        changed.insert(channelId)
        marks[channelId] = max(marks[channelId] ?? 0, sequence)
    }

    mutating func show(_ channelId: String?) {
        open = channelId
        if let channelId { clear(channelId) }
    }

    /// Takes the newest message of another author on screen.
    mutating func seen(_ channelId: String, sequence: Int64) {
        if sequence > max(reported[channelId] ?? 0, pending[channelId] ?? 0) { pending[channelId] = sequence }
    }

    /// Hands over what the server should learn now.
    mutating func takeReports() -> [String: Int64] {
        defer { pending = [:] }
        reported.merge(pending) { $1 }
        return pending
    }

    /// The next message, reconnection or return to the app reports it again.
    mutating func failed(_ channelId: String, sequence: Int64) {
        guard reported[channelId] == sequence else { return }
        reported[channelId] = nil
        if pending[channelId] == nil { pending[channelId] = sequence }
    }

    /// Another device of this participant read the channel.
    mutating func readElsewhere(_ channelId: String, sequence: Int64) {
        if marks[channelId] ?? 0 <= sequence { clear(channelId) }
    }

    mutating func refreshing() { changed = [] }

    mutating func refreshed(_ channelIds: [String]) {
        marks = marks.filter { channelIds.contains($0.key) || changed.contains($0.key) }
        for channelId in channelIds where channelId != open && !changed.contains(channelId) && marks[channelId] == nil {
            marks[channelId] = 0
        }
    }

    private mutating func clear(_ channelId: String) {
        changed.insert(channelId)
        marks[channelId] = nil
    }
}
