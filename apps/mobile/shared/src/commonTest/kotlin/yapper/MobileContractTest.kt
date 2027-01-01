package yapper

import kotlin.test.Test
import kotlin.test.assertTrue
import kotlin.test.assertFalse
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals

class MobileContractTest {
    @Test
    fun windowChangesStayBetweenItsCursors() {
        fun message(sequence: Long) = Message("$sequence", "friend", "Friend", "text", sequence, 100 + sequence, 0)
        val changes = listOf(4L, 5L, 7L, 8L).map { Change("$it", 100 + it, message(it)) }
        assertEquals(listOf(5L, 7L), reconcileMessages(emptyList(), changes, 5, 7).map { it.sequence })
        assertEquals(listOf(5L, 7L, 8L), reconcileMessages(emptyList(), changes, 5, 0).map { it.sequence })
    }

    @Test
    fun addressesAreScopedToCanonicalOrigins() {
        assertEquals("https://voice.example", serverOrigin("VOICE.example:443/", false))
        assertEquals("https://voice.example:8443", serverOrigin("https://voice.example:8443", false))
        assertEquals("http://127.0.0.1:8090", serverOrigin("http://127.0.0.1:8090", true))
        for (address in listOf(
            "http://127.0.0.1:8090", "http://voice.example", "https://user@voice.example",
            "https://voice.example/channel", "https://voice.example?x=1", "https://voice.example#fallback",
        )) {
            assertFailsWith<ServerError> { serverOrigin(address, false) }
        }
    }

    @Test
    fun timelinePreservesOrderingEditsAndTombstones() {
        fun message(id: String, sequence: Long, revision: Long) =
            Message(id, "author", "Friend", "revision $revision", sequence, revision, bodyRevision = 0)
        val original = listOf(message("first", 5, 5), message("second", 7, 7))
        val updates = listOf(
            Change("first", 3, message("first", 5, 3)),
            Change("second", 8, message("second", 7, 8)),
            Change("first", 9, null),
            Change("unloaded", 10, message("unloaded", 2, 10)),
            Change("new", 11, message("new", 11, 11)),
        )
        assertEquals(listOf("second", "new"), reconcileMessages(original, updates, 5).map { it.id })
        assertEquals("revision 8", reconcileMessages(original, updates, 5).first().body)
    }

    @Test
    fun reactionsHaveNamesInBothLanguages() {
        assertEquals(40, reactionChoices.distinctBy { it.emoji }.size)
        assertEquals("Heart", reactionName("❤️", "en"))
        assertEquals("Serce", reactionName("❤️", "pl"))
        assertEquals("?", reactionName("?", "pl"))
        val reaction = Reaction("👍", listOf("Ala", "Olek", "Iga").map { Reactor(it, it) })
        assertTrue(reaction.includes("Olek"))
        assertEquals("Ala, Olek, Iga", reaction.who())
        assertEquals("Ala, Olek, +1", reaction.who(2))
    }

    @Test
    fun aPollCountsVotesAndPeople() {
        val text = """{"id":"m","authorId":"a","nickname":"Ala","body":"Where?","sequence":1,"revision":2,"bodyRevision":0"""
        assertEquals(null, wire.decodeFromString<Message>("$text}").poll)
        val voters = listOf("Ala", "Olek", "Iga", "Jan").joinToString { """{"id":"$it","nickname":"$it"}""" }
        val poll = wire.decodeFromString<Message>("""$text,"poll":{"voters":[$voters],"options":[{"text":"Here","voters":[0,1,2,3]},""" +
            """{"text":"There","voters":[0]}]}}""").poll!!
        assertEquals(null, poll.closedAt)
        assertEquals(5, poll.votes)
        assertEquals(4, poll.people)
        assertTrue(poll.options[1].includes("Ala"))
        assertFalse(poll.options[1].includes("Olek"))
        assertEquals("Ala, Olek, Iga, +1", poll.options[0].who(3))
        assertEquals("Ala, Olek, Iga, Jan", poll.options[0].who())
    }

    @Test
    fun onlyACompletePollCanBeSent() {
        fun options(count: Int) = List(count) { "$it" }
        assertEquals("invalid_message", pollProblem("Where?", options(1)))
        assertEquals(null, pollProblem("Where?", options(2)))
        assertEquals(null, pollProblem("Where?", options(10)))
        assertEquals("invalid_message", pollProblem("Where?", options(11)))
        assertEquals(null, pollProblem("Where?", options(2) + "  "), "an empty option is skipped")
        assertEquals("invalid_message", pollProblem(" ", options(2)))
        assertEquals(null, pollProblem("😀".repeat(200), options(2)))
        assertEquals("invalid_message", pollProblem("😀".repeat(201), options(2)))
        assertEquals(null, pollProblem("Where?", listOf("😀".repeat(80), "b")))
        assertEquals("invalid_message", pollProblem("Where?", listOf("😀".repeat(81), "b")))
        assertEquals("a b c", plainLine("a\u2028b\u2029c"))
        assertEquals("a b", plainLine("\u00A0a\r\nb\u00A0"))
        assertEquals(null, pollProblem("Two\nlines", listOf("a\tb", "c")))
        assertEquals(listOf("a b", "c"), filledOptions(listOf("\ta\tb", "\t", "c")))
        assertEquals("pollDuplicate", pollProblem("Where?", listOf("a\tb", "a b")))
        for (pair in listOf(listOf("İ", "i"), listOf("ΟΣ", "οσ"), listOf("ς", "σ"), listOf("Cafe\u0301", "CAFÉ"))) {
            assertEquals("pollDuplicate", pollProblem("?", pair))
        }
        assertEquals("pollDuplicate", pollProblem("", listOf("Łódź", " łódŹ ")))
    }

    @Test
    fun messageLimitCountsUnicodeCodePoints() {
        assertTrue(validMessage("😀".repeat(2000)))
        assertFalse(validMessage("😀".repeat(2001)))
        assertEquals(2000, messageLength("e\u0301".repeat(1000)))
        assertFalse(validMessage("e\u0301".repeat(1001)))
        assertFalse(validMessage("embedded\u0000control"))
    }

    @Test
    fun everyServerErrorHasItsOwnText() {
        // The codes of packages/api/openapi.json, except the generic one.
        val codes = listOf("access_denied", "channel_archived", "conflict", "invalid_invitation", "invalid_message",
            "invalid_nickname", "invalid_request", "attachment_too_large", "attachment_unavailable",
            "invalid_image", "storage_full", "storage_unavailable", "ip_blocked", "ip_unavailable", "media_unavailable", "message_gone", "poll_closed",
            "not_configured", "origin_denied", "participant_banned", "request_too_large", "setup_denied", "try_later",
            "unauthorized", "unsupported_media")
        for (locale in listOf("en", "pl")) for (code in codes)
            assertNotEquals(mobileText(locale, "service_unavailable"), mobileText(locale, code), "$locale $code")
    }

    @Test
    fun microphoneDisableInvalidatesPendingEnable() {
        val intent = MicrophoneIntent()
        intent.update(true)
        val pending = intent.revision
        intent.update(false)
        assertFalse(intent.enabled)
        assertTrue(intent.revision > pending)
    }

    @Test
    fun microphoneReturnsOnlyAfterAShortGap() {
        val intent = MicrophoneIntent()
        intent.update(true)
        intent.interrupt(now = 0, live = true)
        assertFalse(intent.enabled)
        // A repeated interruption belongs to the same gap.
        intent.interrupt(now = 5_000, live = false)
        assertTrue(intent.resume(10_000))
        assertFalse(intent.resume(10_000))

        intent.update(true)
        intent.interrupt(now = 0, live = true)
        assertFalse(intent.resume(10_001))

        intent.update(true)
        intent.interrupt(now = 0, live = true)
        intent.update(false)
        assertFalse(intent.resume(1), "deafened during the gap")

        intent.update(true)
        intent.interrupt(now = 0, live = false)
        assertFalse(intent.resume(1), "muted by a moderator before the gap")
    }

    @Test
    fun channelGroupsPreserveCatalogOrderAndHideArchivedVoiceChannels() {
        val conversations = Group("conversations", "Conversations")
        val empty = Group("empty", "Empty")
        val channels = listOf(
            Channel("text-2", "Second", "text", conversations.id, archived = true),
            Channel("lounge", "Lounge", "voice"),
            Channel("hidden", "Hidden", "voice", empty.id, archived = true),
            Channel("general", "General", "text"),
            Channel("text-1", "First", "text", conversations.id),
            Channel("group-voice", "Voice", "voice", conversations.id),
        )
        val membership = Membership(Participant("guest", "Guest", "participant"), channels, listOf(empty, conversations))

        assertEquals(listOf("", conversations.id), membership.channelGroups.map { it.category.id })
        assertEquals(listOf("general"), membership.channelGroups.first().text.map(Channel::id))
        assertEquals(listOf("lounge"), membership.channelGroups.first().voice.map(Channel::id))
        assertEquals(listOf("text-2", "text-1"), membership.channelGroups.last().text.map(Channel::id))
        assertEquals(listOf("group-voice"), membership.channelGroups.last().voice.map(Channel::id))
    }
}
