package yapper

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

@Serializable
data class Installation(val name: String, val configured: Boolean, val openAdmission: Boolean)

@Serializable
data class Participant(val id: String, val nickname: String, val role: String, val micMuted: Boolean = false)

@Serializable
data class Group(val id: String, val name: String)

@Serializable
data class Channel(
    val id: String,
    val name: String,
    val kind: String,
    val categoryId: String = "",
    val archived: Boolean = false,
)

@Serializable
data class Membership(
    val participant: Participant,
    val channels: List<Channel>,
    val categories: List<Group> = emptyList(),
    val account: Boolean = false,
    /** Channels with unread messages, as the server knew them during this read. Older servers omit it. */
    val unread: List<String>? = null,
) {
    val channelGroups: List<ChannelGroup> by lazy {
        val byCategory = channels.groupBy(Channel::categoryId)
        (listOf(Group("", "")) + categories).mapNotNull { category ->
            val members = byCategory[category.id] ?: return@mapNotNull null
            val text = members.filter { it.kind == "text" }
            val voice = members.filter { it.kind == "voice" && !it.archived }
            if (text.isEmpty() && voice.isEmpty()) null else ChannelGroup(category, text, voice)
        }
    }
}

data class ChannelGroup(val category: Group, val text: List<Channel>, val voice: List<Channel>)

@Serializable
data class Message(
    val id: String,
    val authorId: String,
    val nickname: String,
    val body: String,
    val sequence: Long,
    val revision: Long,
    /** Changes only when the text does, so a reaction does not reject an edit. */
    val bodyRevision: Long,
    val createdAt: String = "",
    val editedAt: String? = null,
    val attachments: List<Attachment> = emptyList(),
    val reactions: List<Reaction> = emptyList(),
    /** Present when the text is the question of a poll. */
    val poll: Poll? = null,
)

@Serializable
internal data class Timeline(val messages: List<Message>, val before: Long, val revision: Long, val after: Long = 0)

@Serializable
data class Segment(val text: String, val match: Boolean)

@Serializable
data class SearchResult(
    val messageId: String, val sequence: Long, val channelId: String, val authorId: String,
    val nickname: String, val createdAt: String, val excerpt: List<Segment>, val fileName: List<Segment>? = null,
)

@Serializable
internal data class SearchPage(val results: List<SearchResult>, val before: Long)

/** Private text and results are deliberately absent from DeviceStore and saved instance state. */
data class MessageSearchState(
    val query: String = "", val channelId: String? = null, val results: List<SearchResult> = emptyList(),
    val before: Long = 0, val submitted: Boolean = false, val loading: Boolean = false,
    val loadingMore: Boolean = false, val error: String? = null,
)

@Serializable
internal data class Change(val id: String, val revision: Long, val message: Message?)

@Serializable
internal data class Changes(val changes: List<Change> = emptyList())

@Serializable
internal data class Event(val version: Int, val type: String, val payload: JsonObject? = null)

@Serializable
internal data class Ticket(val ticket: String)

@Serializable
internal data class AccountToken(val token: String)

@Serializable
internal data class AdmissionSetting(val openAdmission: Boolean)

@Serializable
data class VoiceGrant(
    val url: String,
    val token: String,
    val identity: String,
    val channelId: String,
    val canPublish: Boolean,
) {
    override fun toString() = "VoiceGrant(channelId=$channelId, canPublish=$canPublish)"
}

data class SavedServer(val origin: String, val name: String)
data class VoicePeer(val id: String, val name: String, val speaking: Boolean, val local: Boolean = false, val microphoneMuted: Boolean = false, val mediaIdentity: String = "")

data class VoiceState(
    val channel: Channel,
    val connected: Boolean = false,
    val microphone: Boolean = false,
    val deafened: Boolean = false,
    val canPublish: Boolean = false,
    val peers: List<VoicePeer> = emptyList(),
)

data class MobileState(
    val origin: String = "",
    val installation: Installation? = null,
    val membership: Membership? = null,
    val channel: Channel? = null,
    val messages: List<Message>? = null,
    val hasOlder: Boolean = false,
    val hasNewer: Boolean = false,
    val loadingNewer: Boolean = false,
    val catchingUp: Boolean = false,
    val openedWindow: Boolean = false,
    val targetSequence: Long? = null,
    /** Changes only for explicit navigation, including returning to uncached newest history. */
    val navigation: Long = 0,
    val newerArrived: Boolean = false,
    val search: MessageSearchState = MessageSearchState(),
    /** Channels with messages that the person has not read on any device. */
    val unread: Set<String> = emptySet(),
    val savedServers: List<SavedServer> = emptyList(),
    val voice: VoiceState? = null,
    val connected: Boolean = false,
    val connectionProblem: String? = null,
    val busy: Boolean = false,
    val sending: Boolean = false,
    /** Files being added to the message in the open channel. */
    val files: List<DraftFile> = emptyList(),
    /** Received bytes by the file that the person is saving. */
    val downloads: Map<String, Long> = emptyMap(),
    val loadingOlder: Boolean = false,
    val joiningVoice: Boolean = false,
    val error: String? = null,
) {
    val screen: String
        get() = when {
            membership != null -> "chat"
            installation != null -> "join"
            else -> "server"
        }
}

interface DeviceStore {
    fun readSecret(key: String): String?
    fun saveSecret(key: String, value: String): Boolean
    fun removeSecret(key: String)
    fun readSetting(key: String): String?
    fun saveSetting(key: String, value: String)
}

internal fun reconcileMessages(
    messages: List<Message>,
    changes: List<Change>,
    oldest: Long,
    after: Long = 0,
): List<Message> {
    val timeline = messages.associateBy { it.id }.toMutableMap()
    for (change in changes) {
        val current = timeline[change.id]
        if (current != null && current.revision >= change.revision) continue
        val incoming = change.message
        if (incoming == null) timeline.remove(change.id)
        else if (incoming.sequence >= oldest && (after == 0L || incoming.sequence <= after)) timeline[incoming.id] = incoming
    }
    return timeline.values.sortedBy { it.sequence }
}
