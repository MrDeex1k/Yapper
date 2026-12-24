package yapper

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

@Serializable
data class Reactor(val id: String, val nickname: String)

/** One emoji under a message, with everyone who chose it. */
@Serializable
data class Reaction(val emoji: String, val participants: List<Reactor>) {
    fun includes(participantId: String): Boolean = participants.any { it.id == participantId }

    fun who(limit: Int = Int.MAX_VALUE): String {
        val rest = participants.size - limit
        return participants.take(limit).joinToString { it.nickname } + if (rest > 0) ", +$rest" else ""
    }
}

@Serializable
data class ReactionChoice(val emoji: String, val en: String, val pl: String)

/** The only emoji that the server accepts, in the order in which they are offered. */
val reactionChoices: List<ReactionChoice> by lazy { Json.decodeFromString(REACTION_CHOICES) }

/** The first choices are offered without opening the rest. */
const val QUICK_REACTIONS = 6

/** What a screen reader says for the emoji. */
fun reactionName(emoji: String, locale: String): String {
    val choice = reactionChoices.find { it.emoji == emoji } ?: return emoji
    return if (locale == "pl") choice.pl else choice.en
}
