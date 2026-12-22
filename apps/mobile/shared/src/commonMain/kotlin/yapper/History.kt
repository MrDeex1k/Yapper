package yapper

import kotlinx.coroutines.Job
import kotlinx.coroutines.sync.Mutex
import kotlin.random.Random

/** One text channel's loaded messages. They outlive the visit, so returning shows them at once. */
internal class History(val channelId: String) {
    /** Page reads and change reads take turns, so a late page cannot restore a deleted message. */
    val lock = Mutex()
    var messages: List<Message>? = null
    var revision: Long? = null
    var before = 0L
    var sync: Job? = null
    var older: Job? = null
    var stale = false
    var waiting = false
    var failures = 0
    var reported: String? = null

    /** Shows a sent message before the event that announces it. */
    fun add(message: Message) {
        // Changes up to the known revision are applied already, possibly with its deletion.
        val known = revision ?: return
        if (message.revision <= known) return
        messages = (messages.orEmpty().filter { it.id != message.id } + message).sortedBy { it.sequence }
    }

    /** Adds an announced message. Returns false if an earlier change is missing, so a read is needed. */
    fun receive(message: Message, previousRevision: Long): Boolean {
        if (sync?.isActive == true || revision != previousRevision) return false
        add(message)
        revision = message.revision
        return true
    }

    fun cancel() {
        sync?.cancel()
        older?.cancel()
        waiting = false
    }
}

/** Waits between half and all of a delay that doubles with every attempt. */
internal fun retryDelay(attempt: Int, base: Long = 1_000): Long {
    val ceiling = minOf(30_000L, base shl attempt.coerceIn(0, 10))
    return ceiling / 2 + Random.nextLong(ceiling / 2 + 1)
}
