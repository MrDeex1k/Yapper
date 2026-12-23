/// Channels with messages from other people that this participant has not read on any device.
struct Unread {
    /// The newest announced sequence of each marked channel, or 0 when only the server knows it.
    private var marks: [String: Int64] = [:]
    private var reported: [String: Int64] = [:]
    private var pending: [String: Int64] = [:]
    /// Channels that changed after the last membership read started. Its answer may be older.
    private var changed: Set<String> = []
    /// The last membership read has not been applied. Its answer may still mark a channel.
    private var reading = false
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

    /// Another device read the channel. False when only a new membership read can confirm it.
    mutating func readElsewhere(_ channelId: String, sequence: Int64) -> Bool {
        let known = marks[channelId]
        if known == 0 || (known == nil && reading && channelId != open) { return false }
        if (known ?? 0) <= sequence { clear(channelId) }
        return true
    }

    mutating func refreshing() {
        reading = true
        changed = []
    }

    mutating func refreshed(_ channelIds: [String]) {
        reading = false
        marks = marks.filter { channelIds.contains($0.key) || changed.contains($0.key) }
        for channelId in channelIds where channelId != open && !changed.contains(channelId) {
            marks[channelId] = 0
        }
    }

    private mutating func clear(_ channelId: String) {
        changed.insert(channelId)
        marks[channelId] = nil
    }
}
