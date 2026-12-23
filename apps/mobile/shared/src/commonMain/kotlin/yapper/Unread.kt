package yapper

/** Channels with messages from other people that this participant has not read on any device. */
internal class Unread {
    /** The newest announced sequence of each marked channel, or 0 when only the server knows it. */
    private val marks = mutableMapOf<String, Long>()
    private val reported = mutableMapOf<String, Long>()
    private val pending = mutableMapOf<String, Long>()
    /** Channels that changed after the last membership read started. Its answer may be older. */
    private val changed = mutableSetOf<String>()
    /** The last membership read has not been applied. Its answer may still mark a channel. */
    private var reading = false
    private var open: String? = null

    val channels: Set<String> get() = marks.keys.toSet()
    val hasReports: Boolean get() = pending.isNotEmpty()

    /** Someone else wrote a message. */
    fun announce(channelId: String, sequence: Long) {
        if (channelId == open) return
        changed += channelId
        marks[channelId] = maxOf(marks[channelId] ?: 0, sequence)
    }

    fun show(channelId: String?) {
        open = channelId
        if (channelId != null) clear(channelId)
    }

    /** Takes the newest message of another author on screen. */
    fun seen(channelId: String, sequence: Long) {
        if (sequence > maxOf(reported[channelId] ?: 0, pending[channelId] ?: 0)) pending[channelId] = sequence
    }

    /** Hands over what the server should learn now. */
    fun takeReports(): Map<String, Long> = pending.toMap().also {
        reported += it
        pending.clear()
    }

    /** The next message, reconnection or return to the app reports it again. */
    fun failed(channelId: String, sequence: Long) {
        if (reported[channelId] != sequence) return
        reported.remove(channelId)
        if (channelId !in pending) pending[channelId] = sequence
    }

    /** Another device read the channel. False when only a new membership read can confirm it. */
    fun readElsewhere(channelId: String, sequence: Long): Boolean {
        val known = marks[channelId]
        if (known == 0L || known == null && reading && channelId != open) return false
        if (known == null || known <= sequence) clear(channelId)
        return true
    }

    fun refreshing() {
        reading = true
        changed.clear()
    }

    fun refreshed(channelIds: List<String>) {
        reading = false
        marks.keys.retainAll { it in channelIds || it in changed }
        for (channelId in channelIds) {
            if (channelId != open && channelId !in changed) marks[channelId] = 0
        }
    }

    private fun clear(channelId: String) {
        changed += channelId
        marks.remove(channelId)
    }
}
