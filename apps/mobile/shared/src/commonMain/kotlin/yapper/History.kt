package yapper

import kotlinx.coroutines.Job
import kotlinx.coroutines.sync.Mutex
import kotlin.random.Random

/** One text channel's loaded messages. They outlive the visit, so returning shows them at once. */
internal class History(val channelId: String, val around: Long? = null) {
    /** Page reads and change reads take turns, so a late page cannot restore a deleted message. */
    val lock = Mutex()
    var messages: List<Message>? = null
    var revision: Long? = null
    var before = 0L
    var after = 0L
    var catchingUp = around != null
    val suspendsRead get() = messages == null || after != 0L || catchingUp
    var newerArrived = false
    var newer: Job? = null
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
        val current = messages.orEmpty()
        if (message.sequence > (current.lastOrNull()?.sequence ?: 0L)) {
            messages = current + message
            return
        }
        val index = current.binarySearchBy(message.sequence) { it.sequence }
        if (index >= 0 && current[index].revision >= message.revision) return
        messages = current.toMutableList().apply {
            if (index >= 0) this[index] = message else add(-index - 1, message)
        }
    }

    /** Adds an announced message. Returns false if an earlier change is missing, so a read is needed. */
    fun receive(message: Message, previousRevision: Long): Boolean {
        if (sync?.isActive == true || revision != previousRevision) return false
        add(message)
        revision = message.revision
        return true
    }

    fun trimCache() {
        val current = messages ?: return
        if (current.size <= 500) return
        val recent = current.takeLast(500)
        before = recent.first().sequence
        messages = recent
    }

    fun cancel() {
        sync?.cancel()
        older?.cancel()
        newer?.cancel()
        waiting = false
    }
}

/** Waits between half and all of a delay that doubles with every attempt. */
internal fun retryDelay(attempt: Int, base: Long = 1_000): Long {
    val ceiling = minOf(30_000L, base shl attempt.coerceIn(0, 10))
    return ceiling / 2 + Random.nextLong(ceiling / 2 + 1)
}
