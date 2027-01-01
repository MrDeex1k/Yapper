package yapper

import kotlin.uuid.Uuid
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Transient

@Serializable
data class Voter(val id: String, val nickname: String)

/** One answer of a poll, with everyone who chose it, in the order of their choice. */
@Serializable
data class PollOption(val text: String, val voters: List<Voter>) {
    fun includes(participantId: String): Boolean = voters.any { it.id == participantId }

    fun who(limit: Int = Int.MAX_VALUE): String {
        val rest = voters.size - limit
        return voters.take(limit).joinToString { it.nickname } + if (rest > 0) ", +$rest" else ""
    }
}

@Serializable
internal data class VoteSaved(val revision: Long)

@Serializable
internal data class PollAnswer(val text: String, val voters: List<Int>)

/** Resolve the indices once and share each voter across their answers. */
@Serializable
@ConsistentCopyVisibility
data class Poll internal constructor(
    val closedAt: String? = null,
    private val voters: List<Voter>,
    @SerialName("options") private val answers: List<PollAnswer>,
) {
    @Transient
    val options = answers.map { answer -> PollOption(answer.text, answer.voters.map { voters[it] }) }
    val votes: Int get() = options.sumOf { it.voters.size }
    val people: Int get() = voters.size
}

internal expect fun pollNfc(text: String): String

const val MIN_POLL_OPTIONS = 2
const val MAX_POLL_OPTIONS = 10
const val MAX_POLL_QUESTION = 200
const val MAX_POLL_OPTION = 80

/** An option stays short; the list of votes names everyone. */
const val SHOWN_VOTERS = 3

/** The second tap of a pair is not a change of mind, even if the first vote is already saved. */
internal const val DOUBLE_TAP_TIME = 500L

internal fun listNames(names: List<String>, limit: Int): String {
    val rest = names.size - limit
    return names.take(limit).joinToString() + if (rest > 0) ", +$rest" else ""
}

/** A poll on its way to the server. An equal one repeats its request, so the server stores the poll once. */
internal data class PollRequest(val form: String, val channelId: String, val question: String, val options: List<String>) {
    val id = Uuid.random().toString()
}

/** Pasted tabs and line breaks become spaces, because the server accepts only plain lines. */
internal fun plainLine(text: String): String = buildString(text.length) {
    for (c in text.replace("\r\n", " ")) append(if (c.isISOControl() || c == '\u2028' || c == '\u2029') ' ' else c)
}.trim()

/** The options as they are sent. Fields left empty do not count. */
internal fun filledOptions(options: List<String>): List<String> = options.map(::plainLine).filter { it.isNotEmpty() }

/** Returns the key of the text that says why the poll cannot be sent, or null when it can. */
fun pollProblem(question: String, options: List<String>): String? {
    val filled = filledOptions(options)
    if (filled.distinctBy { pollNfc(it).replace('İ', 'i').lowercase().replace('ς', 'σ') }.size < filled.size) return "pollDuplicate"
    val valid = fits(plainLine(question), MAX_POLL_QUESTION) && filled.size in MIN_POLL_OPTIONS..MAX_POLL_OPTIONS &&
        filled.all { fits(it, MAX_POLL_OPTION) }
    return if (valid) null else "invalid_message"
}

/** Returns the normalized length that the server checks for a poll question or option. */
fun pollLineLength(text: String): Int = messageLength(plainLine(text))

private fun fits(text: String, limit: Int): Boolean = messageLength(text) in 1..limit
