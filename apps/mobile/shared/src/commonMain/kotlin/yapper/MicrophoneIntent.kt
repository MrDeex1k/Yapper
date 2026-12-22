package yapper

/** The microphone returns by itself only after an interruption this short. */
private const val MICROPHONE_GAP_MS = 10_000L

class MicrophoneIntent {
    var enabled = false
        private set
    var revision = 0L
        private set
    private var returnBy: Long? = null

    /** Records a decision. It also cancels a pending return, so a mute during a gap stays. */
    fun update(enabled: Boolean) {
        this.enabled = enabled
        revision++
        returnBy = null
    }

    /** Mutes for a connection gap. [live] tells whether others could hear this microphone until now. */
    fun interrupt(now: Long, live: Boolean) {
        val deadline = if (enabled && live) now + MICROPHONE_GAP_MS else returnBy
        update(false)
        returnBy = deadline
    }

    /** Ends the gap and tells whether the microphone should return. */
    fun resume(now: Long): Boolean {
        val deadline = returnBy ?: return false
        returnBy = null
        return now <= deadline
    }
}
