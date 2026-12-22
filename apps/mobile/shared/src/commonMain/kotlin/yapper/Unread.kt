package yapper

/** Channels with messages from other people that this participant has not read on any device. */
internal class Unread {
    /** The newest announced sequence of each marked channel, or 0 when only the server knows it. */
    private val marks = mutableMapOf<String, Long>()
    private val reported = mutableMapOf<String, Long>()
    private val pending = mutableMapOf<String, Long>()
    /** Channels that changed after the last membership read started. Its answer may be older. */
    private val changed = mutableSetOf<String>()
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

    /** Another device of this participant read the channel. */
    fun readElsewhere(channelId: String, sequence: Long) {
        if ((marks[channelId] ?: 0) <= sequence) clear(channelId)
    }

    fun refreshing() = changed.clear()

    fun refreshed(channelIds: List<String>) {
        marks.keys.retainAll { it in channelIds || it in changed }
        for (channelId in channelIds) {
            if (channelId != open && channelId !in changed && channelId !in marks) marks[channelId] = 0
        }
    }

    private fun clear(channelId: String) {
        changed += channelId
        marks.remove(channelId)
    }
}
