package yapper

import io.ktor.http.HttpMethod
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Runnable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.channels.Channel as EventQueue
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlin.coroutines.CoroutineContext
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val ORIGIN = "https://voice.example"
private const val MEMBERSHIP = """{"participant":{"id":"user-1","nickname":"Friend","role":"owner"},"channels":[{"id":"general","name":"general","kind":"text"}]}"""

internal class MemoryStore : DeviceStore {
    private val secrets = mutableMapOf<String, String>()
    private val settings = mutableMapOf<String, String>()
    override fun readSecret(key: String) = secrets[key]
    override fun saveSecret(key: String, value: String): Boolean {
        secrets[key] = value
        return true
    }
    override fun removeSecret(key: String) { secrets.remove(key) }
    override fun readSetting(key: String) = settings[key]
    override fun saveSetting(key: String, value: String) { settings[key] = value }
}

/** Knows whether the code that runs now was dispatched by it. */
private class MarkedDispatcher(private val target: CoroutineDispatcher) : CoroutineDispatcher() {
    var running = false
        private set

    override fun dispatch(context: CoroutineContext, block: Runnable) = target.dispatch(context, Runnable {
        running = true
        try { block.run() } finally { running = false }
    })
}

@OptIn(ExperimentalCoroutinesApi::class)
class MobileClientTest {
    @Test
    fun searchIsMemoryOnlyAndClearsOnSignOut() = runTest {
        val backend = Fixture()
        var searches = 0
        backend.intercept = { path ->
            if (path == "/api/v1/messages/search") {
                searches++
                Reply("""{"results":[],"before":0}""")
            } else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals(0, searches)
            client.search("conversation", null)
            runCurrent()
            assertEquals(1, searches)
            assertEquals("conversation", client.state.search.query)
            client.signOut()
            runCurrent()
            assertEquals("", client.state.search.query)
            assertNull(client.state.targetSequence)
        } finally { client.dispose() }
    }

    @Test
    fun windowFlushesSeenLiveMessagesThenSuspendsThroughRetriedFinalCatchUp() = runTest {
        val backend = Fixture()
        val paths = mutableListOf<String>()
        val catchUp = CompletableDeferred<Unit>()
        var final = false
        var failed = false
        backend.intercept = { path ->
            paths += path
            when {
                "timeline?before=0" in path -> page(listOf(100), 0, 0, 100)
                "timeline?around=" in path -> page(listOf(20, 21), 19, 21, 200)
                "timeline?after=" in path -> { final = true; page(listOf(22, 23), 0, 0, 150) }
                "/read" in path -> Reply("{}")
                "changes?after=150" in path && final -> {
                    if (!failed) { failed = true; throw ServerError("network_error") }
                    catchUp.await()
                    Reply("""{"changes":[{"id":"24","revision":201,"message":${searchMessage(24, 201)}}]}""")
                }
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.saveDraft("general", "Unsent")
            client.openMessage("general", 20); runCurrent()
            assertTrue(paths.any { it.endsWith("/read") }, "flush already-seen live messages")
            val reports = paths.count { it.endsWith("/read") }
            assertEquals(listOf(20L, 21L), client.state.messages!!.map { it.sequence })
            assertTrue(client.state.hasNewer)
            client.foregrounded(); advanceTimeBy(1100); runCurrent()
            assertEquals(reports, paths.count { it.endsWith("/read") })
            client.loadNewer(); runCurrent()
            assertTrue(client.state.catchingUp)
            client.foregrounded(); advanceTimeBy(2100); runCurrent()
            assertTrue(paths.count { "changes?after=150" in it } >= 2, "failed lower-revision read retries")
            assertEquals(reports, paths.count { it.endsWith("/read") })
            catchUp.complete(Unit); runCurrent()
            assertFalse(client.state.catchingUp)
            assertFalse(client.state.hasNewer)
            assertEquals(24, client.state.messages!!.last().sequence)
            client.backToNewest(); runCurrent()
            assertEquals(listOf(20L, 21L, 22L, 23L, 24L), client.state.messages!!.map { it.sequence })
            assertEquals("Unsent", client.draft("general"))
            assertNull(client.state.targetSequence)
        } finally { catchUp.complete(Unit); client.dispose() }
    }

    @Test
    fun finalPageUsesTheLowerWindowRevisionAndKeepsCreationDuringTheRead() = runTest {
        val backend = Fixture()
        val finalPage = CompletableDeferred<Unit>()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        backend.onEvents = { notify -> notify(Event(1, "ready")); for (event in events) notify(event) }
        backend.intercept = { path -> when {
            "timeline?around=" in path -> page(listOf(20, 21), 0, 21, 50)
            "timeline?after=" in path -> { finalPage.await(); page(listOf(22), 0, 0, 100) }
            "changes?after=50" in path -> if (finalPage.isCompleted) Reply(
                """{"changes":[{"id":"23","revision":101,"message":${searchMessage(23, 101)}}]}""") else Reply("""{"changes":[]}""")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.openMessage("general", 20); runCurrent()
            client.loadNewer(); runCurrent()
            events.send(Event(1, "message.created", buildJsonObject { put("channelId", "general"); put("authorId", "other"); put("sequence", 23) }))
            runCurrent()
            assertTrue(client.state.newerArrived)
            assertEquals(setOf("general"), client.state.unread, "leaving the window must keep the mark")
            finalPage.complete(Unit); runCurrent()
            assertEquals(emptySet(), client.state.unread)
            assertEquals(listOf(20L, 21L, 22L, 23L), client.state.messages!!.map { it.sequence })
            assertFalse(client.state.newerArrived)
        } finally { finalPage.complete(Unit); client.dispose(); events.close() }
    }

    @Test
    fun secondTargetWinsEvenWhenCancelledTransportReturnsAndBackLoadsUncachedLive() = runTest {
        val backend = Fixture()
        val held = CompletableDeferred<Unit>()
        backend.intercept = { path -> when {
            "around=20" in path -> withContext(NonCancellable) { held.await(); page(listOf(20), 0, 20, 100) }
            "around=30" in path -> page(listOf(30, 31), 0, 31, 100)
            "before=0" in path -> page(listOf(100), 0, 0, 100)
            "/read" in path -> Reply("{}")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.openMessage("general", 20); runCurrent()
            client.openMessage("general", 30); runCurrent()
            held.complete(Unit); runCurrent()
            assertEquals(30, client.state.targetSequence)
            assertEquals(listOf(30L, 31L), client.state.messages!!.map { it.sequence })
            val navigation = client.state.navigation
            client.backToNewest(); runCurrent()
            assertEquals(listOf(100L), client.state.messages!!.map { it.sequence })
            assertTrue(client.state.navigation > navigation)
            client.select(client.state.channel!!)
            assertEquals(navigation + 1, client.state.navigation, "reselecting live leaves reading position alone")
        } finally { held.complete(Unit); client.dispose() }
    }

    @Test
    fun searchIgnoresLateQueriesKeepsResultsOnPageFailureAndShowsHintFor400() = runTest {
        val backend = Fixture()
        val held = CompletableDeferred<Unit>()
        var reads = 0
        backend.intercept = { path -> if (path == "/api/v1/messages/search") {
            reads++
            when (reads) {
                1 -> withContext(NonCancellable) { held.await(); searchPage(1, 0) }
                2 -> searchPage(2, 2)
                3 -> throw ServerError("try_later", 429)
                else -> throw ServerError("invalid_request", 400)
            }
        } else null }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.search("older", null); runCurrent()
            client.search("newer", "general"); runCurrent()
            held.complete(Unit); runCurrent()
            assertEquals("2", client.state.search.results.single().messageId)
            client.searchMore(); runCurrent()
            assertEquals("2", client.state.search.results.single().messageId)
            assertEquals("try_later", client.state.search.error)
            client.search("+++", null); runCurrent()
            assertEquals("searchHint", client.state.search.error)
            client.search("ab", null); runCurrent()
            assertEquals(4, reads, "short queries stay local")
        } finally { held.complete(Unit); client.dispose() }
    }

    @Test
    fun typingAndScopeChangesCancelOldPagesWithoutSubmittingAndRemovedChannelsDisappear() = runTest {
        val backend = Fixture()
        val held = CompletableDeferred<Unit>()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        var searches = 0
        var removed = false
        backend.onEvents = { notify -> notify(Event(1, "ready")); for (event in events) notify(event) }
        backend.intercept = { path -> when {
            path == "/api/v1/me" && removed -> Reply(MEMBERSHIP.replace("general", "replacement"))
            path == "/api/v1/messages/search" -> {
                searches++
                if (searches == 2) withContext(NonCancellable) { held.await(); searchPage(1, 0) }
                else searchPage(2, 2)
            }
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.updateSearch("history", null); runCurrent()
            assertEquals(0, searches)
            client.search("history", null); runCurrent()
            client.searchMore(); runCurrent()
            client.updateSearch("history", "general"); runCurrent()
            held.complete(Unit); runCurrent()
            assertEquals(2, searches)
            assertFalse(client.state.search.submitted)
            assertTrue(client.state.search.results.isEmpty())
            client.search("history", null); runCurrent()
            assertEquals(1, client.state.search.results.size)
            removed = true
            events.send(Event(1, "catalog.changed")); runCurrent()
            assertTrue(client.state.search.results.isEmpty())
            assertNull(client.state.targetSequence)
        } finally { held.complete(Unit); client.dispose(); events.close() }
    }

    @Test
    fun loadingWindowDefersDotUntilLoadedAndLeavingPreservesLiveCache() = runTest {
        val backend = Fixture()
        val held = CompletableDeferred<Unit>()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        backend.onEvents = { notify -> notify(Event(1, "ready")); for (event in events) notify(event) }
        backend.intercept = { path -> when {
            path == "/api/v1/me" -> Reply(MEMBERSHIP.replace("}]}", "},{\"id\":\"alternate\",\"name\":\"alternate\",\"kind\":\"text\"}]}"))
            "around=" in path -> { held.await(); page(listOf(20, 21), 19, 21, 100) }
            "before=0" in path -> page(listOf(100), 0, 0, 100)
            "/read" in path -> Reply("{}")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.saveDraft("general", "Draft with files")
            client.addFiles(listOf(PickedFile("notes.txt", 10)))
            val files = client.state.files
            client.openMessage("general", 20); runCurrent()
            events.send(Event(1, "message.created", buildJsonObject { put("channelId", "general"); put("authorId", "other"); put("sequence", 101) }))
            runCurrent()
            assertFalse(client.state.newerArrived)
            held.complete(Unit); runCurrent()
            assertTrue(client.state.newerArrived)
            assertEquals(files, client.state.files)
            client.select(client.state.membership!!.channels.last()); runCurrent()
            assertFalse(client.state.openedWindow)
            client.select(client.state.membership!!.channels.first()); runCurrent()
            assertEquals(listOf(100L), client.state.messages!!.map { it.sequence })
            assertEquals(files, client.state.files)
            assertEquals("Draft with files", client.draft("general"))
            val navigation = client.state.navigation
            client.select(client.state.channel!!)
            assertEquals(navigation, client.state.navigation)
            client.openMessage("general", 100); runCurrent()
            assertFalse(client.state.openedWindow, "loaded targets use the live list")
            assertEquals(100L, client.state.targetSequence)
        } finally { held.complete(Unit); client.dispose(); events.close() }
    }

    @Test
    fun returningToAnUncachedChannelAndSendingBothLeaveTheOpenedWindow() = runTest {
        val backend = Fixture()
        var newestReads = 0
        backend.intercept = { path -> when {
            path == "/api/v1/me" -> Reply(MEMBERSHIP.replace("}]}", "},{\"id\":\"alternate\",\"name\":\"alternate\",\"kind\":\"text\"}]}"))
            "around=" in path -> page(listOf(20, 21), 19, 21, 100)
            "before=0" in path -> { newestReads++; page(listOf(100), 0, 0, 100) }
            path.endsWith("/messages") -> Reply(searchMessage(101))
            "/read" in path -> Reply("{}")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.openMessage("alternate", 20); runCurrent()
            val reads = newestReads
            client.backToNewest(); runCurrent()
            assertEquals(reads + 1, newestReads)
            assertEquals(listOf(100L), client.state.messages!!.map { it.sequence })
            assertNull(client.state.targetSequence)
            client.openMessage("alternate", 20); runCurrent()
            client.send("Reply") {}; runCurrent()
            assertFalse(client.state.openedWindow)
            assertNull(client.state.targetSequence)
            assertEquals(101L, client.state.messages!!.last().sequence)
        } finally { client.dispose() }
    }

    @Test
    fun loadedTargetOutsideCacheLimitStaysInLiveHistory() = runTest {
        val backend = Fixture()
        var windows = 0
        backend.intercept = { path -> when {
            "around=" in path -> { windows++; page(listOf(1), 0, 1, 501) }
            "before=0" in path -> page((1..501).toList(), 0, 0, 501)
            "/read" in path -> Reply("{}")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.openMessage("general", 1); runCurrent()
            assertEquals(0, windows)
            assertFalse(client.state.openedWindow)
            assertEquals(501, client.state.messages!!.size)
            assertEquals(1L, client.state.targetSequence)
        } finally { client.dispose() }
    }

    @Test
    fun loadedTargetInTheOpenedWindowNeedsNoRequest() = runTest {
        val backend = Fixture()
        var windows = 0
        backend.intercept = { path -> when {
            "around=" in path -> { windows++; page(listOf(20, 21), 19, 21, 100) }
            "before=0" in path -> page(listOf(100), 0, 0, 100)
            "/read" in path -> Reply("{}")
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.openMessage("general", 20); runCurrent()
            val navigation = client.state.navigation
            client.openMessage("general", 21); runCurrent()
            assertEquals(1, windows)
            assertTrue(client.state.openedWindow)
            assertTrue(client.state.hasNewer)
            assertEquals(21L, client.state.targetSequence)
            assertEquals(navigation + 1, client.state.navigation)
        } finally { client.dispose() }
    }

    private fun searchMessage(sequence: Int, revision: Int = sequence) =
        """{"id":"$sequence","authorId":"other","nickname":"Friend","body":"Message $sequence","sequence":$sequence,"revision":$revision,"bodyRevision":0}"""

    private fun page(messages: List<Int>, before: Int, after: Int, revision: Int) = Reply(
        """{"messages":[${messages.joinToString(",") { searchMessage(it) }}],"before":$before,"after":$after,"revision":$revision}""")

    private fun searchPage(sequence: Int, before: Int) = Reply(
        """{"results":[{"messageId":"$sequence","sequence":$sequence,"channelId":"general","authorId":"other","nickname":"Friend","createdAt":"2026-01-01T00:00:00Z","excerpt":[{"text":"Message","match":true}]}],"before":$before}""")

    @Test
    fun aKickPausesEventsUntilExplicitReconnect() = runTest {
        val kick = CompletableDeferred<Unit>()
        val backend = Fixture()
        backend.onEvents = { notify ->
            notify(Event(1, "ready"))
            if (backend.tickets == 1) {
                kick.await()
                throw ServerError("kicked", 403)
            }
            awaitCancellation()
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertTrue(client.state.connected)
            kick.complete(Unit)
            runCurrent()
            advanceTimeBy(10_000)
            assertEquals(1, backend.tickets)
            assertEquals("kicked", client.state.connectionProblem)
            assertFalse(client.state.connected)
            client.send("Waiting for reconnect") { error("Unexpected send acknowledgement") }
            runCurrent()
            assertEquals(emptyList(), backend.sends)
            client.reconnect()
            runCurrent()
            assertEquals(2, backend.tickets)
            assertNull(client.state.connectionProblem)
            assertTrue(client.state.connected)
        } finally {
            client.dispose()
        }
    }

    /** Apple's user interface crashes when the state changes on another thread than its own. */
    @Test
    fun eventsChangeTheStateOnlyOnTheDispatcher() = runTest {
        val screen = MarkedDispatcher(StandardTestDispatcher(testScheduler))
        val socket = StandardTestDispatcher(testScheduler)
        val backend = Fixture()
        backend.onEvents = { notify ->
            withContext(socket) {
                notify(Event(1, "ready"))
                awaitCancellation()
            }
        }
        val client = MobileClient(guest(), false, backend, screen) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            client.observe { state -> if (state.connected) assertTrue(screen.running) }
            runCurrent()
            assertTrue(client.state.connected)
        } finally {
            client.dispose()
        }
    }

    @Test
    fun invalidatedSessionPausesInsteadOfPolling() = runTest {
        val backend = Fixture()
        backend.ticketError = ServerError("participant_banned", 403)
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            advanceTimeBy(10_000)
            assertEquals("participant_banned", client.state.connectionProblem)
            assertEquals(1, backend.tickets)
        } finally {
            client.dispose()
        }
    }

    @Test
    fun invitationCodeSurvivesFailedRefresh() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            backend.failRefresh = true
            val outcomes = mutableListOf<StaffResult>()
            client.applyStaff(StaffOption("Invite", "invite"), listOf("24", "1"), outcomes::add)
            runCurrent()
            assertEquals(listOf(StaffResult("one-time-code")), outcomes)
            assertEquals(1, backend.invitations)
            assertEquals("network_error", client.state.error)
        } finally {
            client.dispose()
        }
    }

    @Test
    fun unresolvedSendUsesSameIdAfterClientRecreation() = runTest {
        val store = guest()
        val backend = Fixture()
        val dispatcher = StandardTestDispatcher(testScheduler)
        val first = MobileClient(store, false, backend, dispatcher) { testScheduler.currentTime }
        try {
            first.connect(ORIGIN)
            runCurrent()
            first.send("Conversation") { error("The first response should be lost") }
            runCurrent()
            assertEquals(1, backend.sends.size)
        } finally {
            first.dispose()
        }
        val second = MobileClient(store, false, backend, dispatcher) { testScheduler.currentTime }
        try {
            second.connect(ORIGIN)
            runCurrent()
            var acknowledged = false
            second.send("Conversation") { acknowledged = it }
            runCurrent()
            assertTrue(acknowledged)
            assertEquals(2, backend.sends.size)
            assertEquals(backend.sends[0], backend.sends[1])
            second.send("Conversation") { }
            runCurrent()
            assertNotEquals(backend.sends[1], backend.sends[2])
        } finally {
            second.dispose()
        }
    }

    @Test
    fun messageNotificationsCoalesceDuringAnInflightDelta() = runTest {
        val backend = Fixture()
        val firstDelta = CompletableDeferred<Unit>()
        backend.blockFirstDelta = firstDelta
        backend.onEvents = { notify ->
            notify(Event(1, "ready"))
            backend.deltaStarted.await()
            repeat(100) { notify(Event(1, "message.created")) }
            firstDelta.complete(Unit)
            awaitCancellation()
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals(2, backend.deltas)
        } finally {
            client.dispose()
        }
    }

    @Test
    fun failedRemoteSignOutCannotRestoreStaffCredentials() = runTest {
        for (failure in listOf(ServerError("expired", 401), IllegalStateException("Timed out"))) {
            val store = MemoryStore().apply { saveSecret("staff:$ORIGIN", "staff-session") }
            val backend = Fixture()
            val release = CompletableDeferred<Unit>()
            var attempted = false
            backend.intercept = { path ->
                when (path) {
                    "/api/auth/token" -> Reply("""{"token":"account-token"}""")
                    "/api/auth/sign-out" -> {
                        attempted = true
                        release.await()
                        throw failure
                    }
                    else -> null
                }
            }
            val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
            try {
                client.connect(ORIGIN)
                runCurrent()
                assertEquals("chat", client.state.screen)
                client.signOut()
                runCurrent()
                assertTrue(attempted)
                assertNull(store.readSecret("staff:$ORIGIN"))
                assertEquals("join", client.state.screen)
                release.complete(Unit)
                runCurrent()
                assertEquals("remote_sign_out_unconfirmed", client.state.error)
                client.connect(ORIGIN)
                runCurrent()
                assertEquals("join", client.state.screen)
            } finally { client.dispose() }
        }
    }

    @Test
    fun passwordChangeKeepsTheSessionAndExplainsRefusals() = runTest {
        val store = MemoryStore().apply { saveSecret("staff:$ORIGIN", "staff-session") }
        val backend = Fixture()
        var answer: ServerError? = null
        var requests = 0
        backend.intercept = { path ->
            when (path) {
                "/api/auth/token" -> Reply("""{"token":"account-token"}""")
                "/api/auth/account/password" -> {
                    requests++
                    answer?.let { throw it }
                    Reply("""{"saved":true}""")
                }
                else -> null
            }
        }
        val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        val outcomes = mutableListOf<String?>()
        fun change(replacement: String, repeated: String = replacement) {
            client.changePassword("old password", replacement, repeated) { outcomes += it }
            runCurrent()
        }
        try {
            client.connect(ORIGIN)
            runCurrent()
            change("new password one", "new password two")
            change("short")
            assertEquals(0, requests)
            answer = ServerError("wrong_password", 400)
            change("new password one")
            answer = ServerError("try_later", 429)
            change("new password one")
            answer = null
            change("new password one")
            assertEquals(listOf("passwordMismatch", "invalid_password", "wrong_password", "sign_in_limited", null), outcomes)
            assertNull(client.state.error)
            assertEquals("staff-session", store.readSecret("staff:$ORIGIN"))
            assertEquals("chat", client.state.screen)
        } finally { client.dispose() }
    }

    @Test
    fun signOutEverywhereLeavesOnlyAfterTheServerConfirms() = runTest {
        val store = MemoryStore().apply { saveSecret("staff:$ORIGIN", "staff-session") }
        val backend = Fixture()
        var answer: ServerError? = ServerError("service_unavailable", 503)
        backend.intercept = { path ->
            when (path) {
                "/api/auth/token" -> Reply("""{"token":"account-token"}""")
                "/api/auth/revoke-sessions" -> answer?.let { throw it } ?: Reply("""{"status":true}""")
                else -> null
            }
        }
        val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.signOutEverywhere()
            runCurrent()
            assertEquals("service_unavailable", client.state.error)
            assertEquals("chat", client.state.screen)
            assertEquals("staff-session", store.readSecret("staff:$ORIGIN"))
            answer = null
            client.signOutEverywhere()
            runCurrent()
            assertNull(client.state.error)
            assertEquals("join", client.state.screen)
            assertNull(store.readSecret("staff:$ORIGIN"))
        } finally { client.dispose() }
    }

    @Test
    fun postArchiveRefreshFollowsInflightMembershipRead() = runTest {
        val backend = Fixture()
        val release = CompletableDeferred<Unit>()
        var reads = 0
        var archived = false
        backend.intercept = { path ->
            when (path) {
                "/api/v1/me" -> {
                    val channelState = MEMBERSHIP.replace("\"kind\":\"text\"", "\"kind\":\"text\",\"archived\":$archived")
                    if (++reads == 2) release.await()
                    Reply(channelState)
                }
                "/api/v1/channels/general/archive" -> { archived = true; Reply("{}") }
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.applyStaff(StaffOption("Archive", "archiveChannel", "general"), emptyList()) {}
            runCurrent()
            assertTrue(archived)
            assertEquals(2, reads)
            release.complete(Unit)
            runCurrent()
            assertEquals(3, reads)
            assertEquals(true, client.state.channel?.archived)
        } finally { client.dispose() }
    }

    @Test
    fun voiceRemovalReportsWhetherTheSelectedSessionWasRemoved() = runTest {
        val backend = Fixture()
        var removed = false
        backend.intercept = { path ->
            if (path == "/api/v1/participants/peer/remove-from-voice") Reply("""{"saved":true,"removed":$removed}""")
            else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            val action = StaffOption("Remove", "removeFromVoice", "peer",
                listOf(StaffField("", "voice", "hidden"), StaffField("", "peer:session", "hidden")))
            val outcomes = mutableListOf<StaffResult>()
            client.applyStaff(action, emptyList(), outcomes::add)
            runCurrent()
            removed = true
            client.applyStaff(action, emptyList(), outcomes::add)
            runCurrent()
            assertEquals(listOf(StaffResult(error = "voiceTargetGone"), StaffResult()), outcomes)
        } finally { client.dispose() }
    }

    @Test
    fun deletedChannelsResetHistoryAndSelectAnAvailableTextChannel() = runTest {
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        val backend = Fixture()
        val general = """{"id":"general","name":"general","kind":"text"}"""
        val alternate = """{"id":"alternate","name":"alternate","kind":"text"}"""
        val lobby = """{"id":"lobby","name":"lobby","kind":"voice"}"""
        var channels = "$general,$alternate,$lobby"
        val timelines = mutableListOf<String>()
        backend.onEvents = { notify ->
            notify(Event(1, "ready"))
            for (event in events) notify(event)
        }
        backend.intercept = { path ->
            when {
                path == "/api/v1/me" -> Reply(MEMBERSHIP.replace(general, channels))
                "/timeline?" in path -> {
                    timelines += path
                    val channel = path.substringBefore("/timeline").substringAfterLast('/')
                    val message = """{"id":"$channel-message","authorId":"user-1","nickname":"Friend","channelId":"$channel","requestId":"request","sequence":5,"body":"$channel history","createdAt":"2026-01-01T00:00:00Z","revision":5,"bodyRevision":0}"""
                    Reply("""{"messages":[$message],"before":${if (channel == "general") 5 else 0},"revision":5}""")
                }
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals("general history", client.state.messages?.single()?.body)
            assertTrue(client.state.hasOlder)

            channels = "$alternate,$lobby"
            events.send(Event(1, "catalog.changed"))
            runCurrent()
            assertEquals("alternate", client.state.channel?.id)
            assertEquals("alternate history", client.state.messages?.single()?.body)
            assertFalse(client.state.hasOlder)

            channels = lobby
            events.send(Event(1, "catalog.changed"))
            runCurrent()
            assertNull(client.state.channel)
            assertNull(client.state.messages)
            assertFalse(client.state.hasOlder)
            client.send("No channel") { error("Unexpected send acknowledgement") }
            runCurrent()
            assertTrue(backend.sends.isEmpty())
            assertEquals(listOf("/api/v1/channels/general/timeline?before=0", "/api/v1/channels/alternate/timeline?before=0"), timelines)
        } finally {
            events.close()
            client.dispose()
        }
    }

    @Test
    fun admissionPageReadsCurrentServerSetting() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            backend.intercept = { path -> when (path) {
                "/api/v1/state" -> Reply("""{"name":"Yapper","configured":true,"openAdmission":false}""")
                else -> null
            } }
            var page: StaffPage? = null
            client.staffPage("admissionSettings", "", "en") { page = it }
            runCurrent()
            assertEquals(false, client.state.installation?.openAdmission)
            assertEquals("open", page?.items?.first()?.actions?.first()?.key)
        } finally { client.dispose() }
    }

    @Test
    fun bannedGuestCanReceiveAnIpBlockOnce() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            for (blocked in listOf(false, true)) {
                backend.intercept = { path ->
                    if (path == "/api/v1/participants") Reply(
                        """{"members":[{"id":"other","role":"participant","banned":true,"canBlockIp":true,"ipBlocked":$blocked}]}"""
                    ) else null
                }
                var page: StaffPage? = null
                client.staffPage("participants", "", "en") { page = it }
                runCurrent()
                val keys = requireNotNull(page).items.single().actions.map { it.key }
                assertTrue("mod:unban" in keys)
                assertEquals(!blocked, "mod:banIp" in keys)
            }
        } finally { client.dispose() }
    }

    @Test
    fun rejectedTokenIsRefreshedOnceAndAnAuthOutageKeepsTheSession() = runTest {
        val store = MemoryStore().apply { saveSecret("staff:$ORIGIN", "staff-session") }
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        val backend = Fixture()
        var issued = 0
        var accepted = "token-1"
        var outage = false
        backend.onEvents = { notify ->
            notify(Event(1, "ready"))
            for (event in events) notify(event)
        }
        backend.intercept = { path ->
            when {
                path == "/api/auth/token" ->
                    if (outage) throw ServerError("service_unavailable", 503)
                    else Reply("""{"token":"token-${++issued}"}""")
                path.startsWith("/api/v1/") && path != "/api/v1/state" && backend.bearer != accepted ->
                    throw ServerError("access_denied", 403)
                else -> null
            }
        }
        val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertTrue(client.state.connected)
            assertEquals(1, issued)

            accepted = "token-2"
            events.send(Event(1, "members.changed"))
            runCurrent()
            assertTrue(client.state.connected)
            assertEquals(2, issued)

            accepted = "token-3"
            outage = true
            events.send(Event(1, "members.changed"))
            runCurrent()
            assertTrue(client.state.connected)
            assertEquals(1, backend.tickets)
            advanceTimeBy(10_000)
            assertNull(client.state.connectionProblem)
            outage = false
            advanceTimeBy(16_001)
            assertTrue(client.state.connected)
            assertEquals(3, issued)

            accepted = "none"
            events.send(Event(1, "members.changed"))
            runCurrent()
            assertEquals("access_denied", client.state.connectionProblem)
            assertEquals(4, issued)
        } finally {
            events.close()
            client.dispose()
        }
    }

    @Test
    fun recoveredVoiceKeepsDeafen() = runTest {
        val backend = Fixture()
        var grants = 0
        backend.intercept = { path ->
            if (path == "/api/v1/voice/grant") Reply(
                """{"url":"wss://voice.example/livekit","token":"t","identity":"user-1:${++grants}","channelId":"lobby","canPublish":true}"""
            ) else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.requestVoice(Channel(id = "lobby", name = "lobby", kind = "voice")) {}
            runCurrent()
            for (attempt in 1..2) {
                client.voiceUpdate("user-1:$attempt", connected = true, microphone = false, deafened = true, peers = emptyList())
                client.recoverVoice("user-1:$attempt") {}
                runCurrent()
                assertEquals(true, client.state.voice?.deafened)
            }
            assertEquals(3, grants)
        } finally { client.dispose() }
    }

    @Test
    fun reopenedChannelAppearsFromMemoryAndReadsOnlyChanges() = runTest {
        val backend = TwoChannels()
        val client = backend.client(testScheduler)
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals("general history", client.state.messages?.single()?.body)
            val (general, alternate) = requireNotNull(client.state.membership).channels
            // A slow channel does not block a return to one that is already loaded.
            val slow = CompletableDeferred<Unit>()
            backend.holdTimeline = slow
            client.select(alternate)
            runCurrent()
            assertEquals("alternate", client.state.channel?.id)
            assertNull(client.state.messages)
            client.select(general)
            assertEquals("general history", client.state.messages?.single()?.body)
            slow.complete(Unit)
            runCurrent()
            assertEquals("general", client.state.channel?.id)
            assertEquals(listOf("general", "alternate"), backend.timelines)
        } finally { client.dispose() }
    }

    @Test
    fun anAnnouncedMessageAppearsWithoutARequestUnlessAnEarlierChangeIsMissing() = runTest {
        val backend = Fixture()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        backend.onEvents = { notify ->
            notify(Event(1, "ready"))
            for (event in events) notify(event)
        }
        val example = wire.decodeFromString<List<Event>>(EVENT_EXAMPLES).first { it.type == "message.created" }
        fun announce(id: String, revision: Long, previous: Long) = events.trySend(
            example.copy(payload = JsonObject(example.payload.orEmpty() + buildJsonObject {
                put("id", id)
                put("channelId", "general")
                put("sequence", revision)
                put("revision", revision)
                put("previousRevision", previous)
            })),
        )
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            val reads = backend.deltas
            announce("first", 1, 0)
            announce("second", 2, 1)
            runCurrent()
            assertEquals(listOf("first", "second"), client.state.messages?.map { it.id })
            assertEquals("Zażółć", client.state.messages?.first()?.nickname)
            assertEquals("Zażółć", client.state.messages?.first()?.reactions?.single { it.emoji == "❤️" }?.who())
            assertEquals(reads, backend.deltas)
            announce("fourth", 4, 3)
            runCurrent()
            assertEquals(reads + 1, backend.deltas)
            assertEquals(listOf("first", "second"), client.state.messages?.map { it.id })
        } finally { client.dispose() }
    }

    @Test
    fun aTapChangesTheReactionOnceUntilTheServerAnswers() = runTest {
        val backend = Fixture()
        val answer = CompletableDeferred<Unit>()
        var changes = """{"changes":[]}"""
        fun message(revision: Int, reactions: String) = """{"id":"m1","authorId":"user-2","nickname":"Other","body":"Hello",""" +
            """"sequence":1,"revision":$revision,"bodyRevision":0,"reactions":[$reactions]}"""
        backend.intercept = { path ->
            if (path.endsWith("/reactions")) answer.await()
            when {
                "/timeline?" in path -> Reply("""{"messages":[${message(1, "")}],"before":0,"revision":1}""")
                "/messages/changes?after=1" in path -> Reply(changes)
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        fun sent(active: Boolean) = "/api/v1/channels/general/messages/m1/reactions {\"emoji\":\"👍\",\"active\":$active}"
        try {
            client.connect(ORIGIN)
            runCurrent()
            val shown = client.state.messages!!.single()
            client.toggleReaction(shown, "👍")
            client.toggleReaction(shown, "👍")
            runCurrent()
            assertFalse(client.state.busy, "a reaction does not block other actions")
            val own = message(2, """{"emoji":"👍","participants":[{"id":"user-1","nickname":"Friend"}]}""")
            changes = """{"changes":[{"id":"m1","revision":2,"message":$own}]}"""
            answer.complete(Unit)
            runCurrent()
            assertEquals(listOf(sent(true)), backend.reactions)
            assertEquals("Friend", client.state.messages?.single()?.reactions?.single()?.who())
            // The view can still hold the message from before the change.
            client.toggleReaction(shown, "👍")
            runCurrent()
            assertEquals(listOf(sent(true), sent(false)), backend.reactions)
        } finally { client.dispose() }
    }

    @Test
    fun aTapChangesTheVoteOnceUntilTheServerAnswers() = runTest {
        val backend = Fixture()
        val answer = CompletableDeferred<Unit>()
        var changes = """{"changes":[]}"""
        fun message(revision: Int, voters: String, closed: String = "") =
            """{"id":"m1","authorId":"user-1","nickname":"Friend","body":"Where?","sequence":1,"revision":$revision,"bodyRevision":0,""" +
                """"poll":{$closed"voters":[$voters],"options":[{"text":"Here","voters":[${if (voters.isEmpty()) "" else "0"}]},{"text":"There","voters":[]}]}}"""
        backend.intercept = { path ->
            if (path.endsWith("/votes")) answer.await()
            when {
                "/timeline?" in path -> Reply("""{"messages":[${message(1, "")}],"before":0,"revision":1}""")
                "/messages/changes?after=" in path -> Reply(changes)
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        fun sent(option: Int, active: Boolean) = "/api/v1/channels/general/messages/m1/votes {\"option\":$option,\"active\":$active}"
        try {
            client.connect(ORIGIN)
            runCurrent()
            val shown = client.state.messages!!.single()
            client.toggleVote(shown, 0)
            client.toggleVote(shown, 0)
            client.toggleVote(shown, 1)
            client.toggleVote(shown, 2)
            runCurrent()
            assertFalse(client.state.busy, "a vote does not block other actions")
            changes = """{"changes":[{"id":"m1","revision":2,"message":${message(2, """{"id":"other","nickname":"Other"}""")}}]}"""
            answer.complete(Unit)
            runCurrent()
            assertEquals(listOf(sent(0, true), sent(1, true)), backend.votes)
            client.toggleVote(client.state.messages!!.single(), 1)
            runCurrent()
            assertEquals(2, backend.votes.size, "the second tap of a pair changes nothing, even after the answer")
            advanceTimeBy(500)
            // The view can still hold the message from before the change.
            client.toggleVote(shown, 0)
            runCurrent()
            assertEquals(sent(0, false), backend.votes.last())
            changes = """{"changes":[{"id":"m1","revision":3,"message":${message(3, "", """"closedAt":"2026-12-30T12:00:00Z",""")}}]}"""
            client.closePoll(shown)
            runCurrent()
            client.toggleVote(shown, 1)
            runCurrent()
            assertEquals(3, backend.votes.size, "a closed poll takes no votes")
            assertEquals(listOf("/api/v1/channels/general/messages/m1/close {}"), backend.closes)
        } finally { client.dispose() }
    }

    @Test
    fun aFailedVoteCanBeRepeatedAtOnce() = runTest {
        val backend = Fixture()
        backend.intercept = { path ->
            if ("/timeline?" in path) Reply("""{"messages":[$OPEN_POLL],"before":0,"revision":1}""")
            else if (path.endsWith("/votes") && backend.votes.isEmpty()) {
                backend.votes += "lost"
                error("Request lost")
            } else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            val shown = client.state.messages!!.single()
            client.toggleVote(shown, 0)
            runCurrent()
            assertNotNull(client.state.error)
            client.toggleVote(shown, 0)
            runCurrent()
            assertEquals(2, backend.votes.size, "the first tap changed nothing, so the second is not a repeat")
            assertNull(client.state.error)
        } finally { client.dispose() }
    }

    @Test
    fun answersForAPreviousSessionDoNotReachTheNextOne() = runTest {
        val backend = Fixture()
        val answers = mutableListOf<CompletableDeferred<Unit>>()
        backend.intercept = { path ->
            if ("/timeline?" in path) Reply("""{"messages":[$OPEN_POLL],"before":0,"revision":1}""")
            else if (path.endsWith("/votes") || path.endsWith("/polls")) {
                CompletableDeferred<Unit>().also { answers += it }.await()
                throw ServerError("poll_closed", 409)
            } else null
        }
        val store = guest()
        val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        val results = mutableListOf<String>()
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.toggleVote(client.state.messages!!.single(), 0)
            client.sendPoll("old", "Where?", listOf("Here", "There")) { results += "old $it" }
            runCurrent()
            client.signOut()
            runCurrent()
            store.saveSecret("guest:$ORIGIN", "guest-session")
            client.connect(ORIGIN)
            runCurrent()
            client.sendPoll("new", "Where?", listOf("Here", "There")) { results += "new $it" }
            runCurrent()
            assertEquals(3, answers.size)
            answers.take(2).forEach { it.complete(Unit) }
            runCurrent()
            assertTrue(client.state.sending, "the new poll is still on its way")
            assertNull(client.state.error)
            assertTrue(results.isEmpty())
            answers[2].complete(Unit)
            runCurrent()
            assertEquals(listOf("new false"), results)
            assertFalse(client.state.sending)
        } finally { client.dispose() }
    }

    @Test
    fun lateAnswersToAReactionAndAMessageDoNotReachTheNextSession() = runTest {
        val backend = Fixture()
        val answers = mutableListOf<CompletableDeferred<Unit>>()
        backend.intercept = { path ->
            if ("/timeline?" in path) Reply("""{"messages":[$OPEN_POLL],"before":0,"revision":1}""")
            else if (path.endsWith("/reactions") || path.endsWith("/messages")) {
                CompletableDeferred<Unit>().also { answers += it }.await()
                throw ServerError("rate_limited", 429)
            } else null
        }
        val store = guest()
        val client = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.toggleReaction(client.state.messages!!.single(), "👍")
            client.send("Hello") { error("The message was refused") }
            runCurrent()
            client.signOut()
            runCurrent()
            store.saveSecret("guest:$ORIGIN", "guest-session")
            client.connect(ORIGIN)
            runCurrent()
            client.toggleReaction(client.state.messages!!.single(), "👍")
            client.send("Hello") { error("The message was refused") }
            runCurrent()
            assertEquals(4, answers.size)
            answers.take(2).forEach { it.complete(Unit) }
            runCurrent()
            assertNull(client.state.error)
            assertTrue(client.state.sending, "the new message is still on its way")
            client.toggleReaction(client.state.messages!!.single(), "👍")
            runCurrent()
            assertEquals(4, answers.size, "the new reaction is still on its way")
            answers.drop(2).forEach { it.complete(Unit) }
            runCurrent()
            assertEquals("rate_limited", client.state.error)
            assertFalse(client.state.sending)
        } finally { client.dispose() }
    }

    @Test
    fun theSameTextWrittenAgainAfterAFailedSendIsANewMessage() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.saveDraft("general", "ok")
            client.send("ok") { error("The first response should be lost") }
            runCurrent()
            client.saveDraft("general", "")
            client.saveDraft("general", "ok")
            client.send("ok") { }
            runCurrent()
            assertEquals(2, backend.sends.size)
            assertNotEquals(backend.sends[0], backend.sends[1])
        } finally { client.dispose() }
    }

    @Test
    fun theSamePollKeepsItsRequestAfterALostAnswer() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        val results = mutableListOf<Boolean>()
        fun id(index: Int) = backend.polls[index].getValue("requestId").jsonPrimitive.content
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.saveDraft("general", "unsent text")
            client.sendPoll("form", " Where? ", listOf(" Here ", "\t", "There")) { results += it }
            runCurrent()
            assertEquals(listOf(false), results)
            assertNotNull(client.state.error)
            assertFalse(client.state.sending)
            client.sendPoll("form", "Where?", listOf("Here", "There")) { results += it }
            runCurrent()
            assertEquals(listOf(false, true), results)
            assertNull(client.state.error)
            assertEquals(id(0), id(1))
            assertEquals("Where?", backend.polls[0].getValue("question").jsonPrimitive.content)
            assertEquals("""["Here","There"]""", backend.polls[0].getValue("options").toString())
            client.sendPoll("form", "Where?", listOf("Here", "There")) { results += it }
            runCurrent()
            assertNotEquals(id(1), id(2), "a confirmed poll is over")
            client.sendPoll("form", "Where?", listOf("Here", "here")) { results += it }
            runCurrent()
            assertEquals(3, backend.polls.size)
            assertEquals("pollDuplicate", client.state.error)
            assertEquals("unsent text", client.draft("general"))
            assertTrue(backend.sends.isEmpty())
        } finally { client.dispose() }
    }

    @Test
    fun aDiscardedPollDoesNotLendItsRequestToTheNextOne() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.sendPoll("form", "Where?", listOf("Here", "There")) {}
            runCurrent()
            assertNotNull(client.state.error, "the answer was lost")
            client.sendPoll("another form", "Where?", listOf("Here", "There")) {}
            runCurrent()
            assertEquals(2, backend.polls.map { it.getValue("requestId") }.distinct().size)
        } finally { client.dispose() }
    }

    @Test
    fun aPollForAnArchivedChannelIsRefusedWithAReason() = runTest {
        val backend = Fixture()
        backend.intercept = { path ->
            if (path == "/api/v1/me") Reply(MEMBERSHIP.replace("\"kind\":\"text\"", "\"kind\":\"text\",\"archived\":true")) else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        val results = mutableListOf<Boolean>()
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals(true, client.state.channel?.archived)
            client.sendPoll("form", "Where?", listOf("Here", "There")) { results += it }
            runCurrent()
            assertEquals(listOf(false), results)
            assertEquals("channel_archived", client.state.error)
            assertTrue(backend.polls.isEmpty())
        } finally { client.dispose() }
    }

    @Test
    fun aPollSentFromAnOldWindowReturnsToTheNewestMessages() = runTest {
        val backend = Fixture()
        fun message(sequence: Int) = """{"id":"m$sequence","authorId":"user-2","nickname":"Other","body":"Hello",""" +
            """"sequence":$sequence,"revision":$sequence,"bodyRevision":0}"""
        backend.intercept = { path ->
            when {
                "around=" in path -> Reply("""{"messages":[${message(20)}],"before":20,"after":20,"revision":100}""")
                "/timeline?" in path -> Reply("""{"messages":[${message(100)}],"before":0,"revision":100}""")
                path.endsWith("/polls") -> Reply(message(101))
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            client.openMessage("general", 20)
            runCurrent()
            assertTrue(client.state.openedWindow)
            client.sendPoll("form", "Where?", listOf("Here", "There")) {}
            runCurrent()
            assertFalse(client.state.openedWindow)
            assertEquals("m101", client.state.messages?.last()?.id)
        } finally { client.dispose() }
    }

    @Test
    fun messagesInOtherChannelsStayMarkedUntilTheyAreOpened() = runTest {
        val backend = TwoChannels()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        backend.fixture.onEvents = { notify ->
            notify(Event(1, "ready"))
            for (event in events) notify(event)
        }
        fun message(channel: String, author: String) = events.trySend(Event(1, "message.created", buildJsonObject {
            put("channelId", channel)
            put("authorId", author)
        }))
        val client = backend.client(testScheduler)
        try {
            client.connect(ORIGIN)
            runCurrent()
            message("alternate", "user-1")
            message("general", "user-2")
            events.trySend(Event(1, "messages.changed", buildJsonObject { put("channelId", "alternate") }))
            runCurrent()
            assertEquals(emptySet(), client.state.unread)
            message("alternate", "user-2")
            runCurrent()
            assertEquals(setOf("alternate"), client.state.unread)
            client.select(requireNotNull(client.state.membership).channels.last())
            runCurrent()
            assertEquals(emptySet(), client.state.unread)
        } finally { client.dispose() }
    }

    @Test
    fun unreadChannelsAreSharedWithTheOtherDevices() = runTest {
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        val reports = mutableListOf<String>()
        val backend = object : MobileTransport {
            var sequence = 5L
            var failReport = true
            var alternateUnread = true
            var memberships = 0
            override suspend fun request(origin: String, path: String, payload: JsonElement?, cookie: String?,
                                         bearer: String?, methodOverride: HttpMethod?): Reply = when {
                path == "/api/v1/state" -> Reply("""{"name":"Yapper","configured":true,"openAdmission":true}""")
                path == "/api/v1/me" -> {
                    memberships++
                    val unread = if (alternateUnread) "[\"general\",\"alternate\"]" else "[\"general\"]"
                    Reply(MEMBERSHIP.replace("}]}",
                        "},{\"id\":\"alternate\",\"name\":\"alternate\",\"kind\":\"text\"}],\"unread\":$unread}"))
                }
                path == "/api/v1/events/ticket" -> Reply("""{"ticket":"dummy"}""")
                path.endsWith("/read") -> {
                    reports += "$path $payload"
                    if (failReport) error("Report lost")
                    Reply("""{"saved":true}""")
                }
                "/timeline?" in path -> Reply("""{"messages":[${message(5)}],"before":0,"revision":5}""")
                sequence > path.substringAfter("after=").toLong() ->
                    Reply("""{"changes":[{"id":"m$sequence","revision":$sequence,"message":${message(sequence)}}]}""")
                else -> Reply("""{"changes":[]}""")
            }
            private fun message(number: Long) =
                """{"id":"m$number","authorId":"user-2","nickname":"Other","body":"Hello","sequence":$number,"revision":$number,"bodyRevision":0}"""
            override suspend fun upload(origin: String, path: String, file: String, size: Long, cookie: String,
                                        bearer: String?, progress: (Long) -> Unit) = error("Unexpected upload")
            override suspend fun download(origin: String, path: String, file: String, cookie: String, bearer: String?,
                                          progress: (Long) -> Unit) = error("Unexpected download")
            override suspend fun events(origin: String, ticket: String, event: suspend (Event) -> Unit) {
                event(Event(1, "ready"))
                for (next in events) event(next)
            }
            override fun close() = Unit
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        fun report(sequence: Int) = "/api/v1/channels/general/read {\"sequence\":$sequence}"
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals(setOf("alternate"), client.state.unread)
            assertEquals(listOf(report(5)), reports)
            backend.failReport = false
            advanceTimeBy(1_001)
            assertEquals(listOf(report(5), report(5)), reports, "a lost report is repeated")

            // Nobody sees messages that arrive behind another app.
            client.backgrounded()
            backend.sequence = 6
            events.trySend(Event(1, "message.created", buildJsonObject { put("channelId", "general") }))
            advanceTimeBy(5_000)
            assertEquals(2, reports.size)
            client.foregrounded()
            runCurrent()
            assertEquals(listOf(report(5), report(5), report(6)), reports)

            events.trySend(Event(1, "channel.read", buildJsonObject {
                put("channelId", "alternate")
                put("sequence", 5)
            }))
            advanceTimeBy(251)
            assertEquals(setOf("alternate"), client.state.unread, "a newer message remains")
            backend.alternateUnread = false
            val memberships = backend.memberships
            repeat(3) {
                events.trySend(Event(1, "messages.changed", buildJsonObject { put("channelId", "alternate") }))
            }
            advanceTimeBy(251)
            assertEquals(emptySet(), client.state.unread)
            assertEquals(memberships + 1, backend.memberships, "changes close together share one read")
        } finally { client.dispose() }
    }

    @Test
    fun savedSessionIsReadTogetherWithTheServerDescription() = runTest {
        val backend = Fixture()
        val description = CompletableDeferred<Unit>()
        val paths = mutableListOf<String>()
        backend.intercept = { path ->
            paths += path
            if (path == "/api/v1/state") description.await()
            null
        }
        // Without "ready" nothing reads the membership again.
        backend.onEvents = { awaitCancellation() }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals(setOf("/api/v1/state", "/api/v1/me"), paths.toSet())
            assertNull(client.state.membership)
            description.complete(Unit)
            runCurrent()
            assertEquals("user-1", client.state.membership?.participant?.id)
            assertEquals(1, paths.count { it == "/api/v1/me" })
        } finally { client.dispose() }
    }

    @Test
    fun earlyMembershipFailureDoesNotReplaceTheServerFailure() = runTest {
        val backend = Fixture()
        backend.intercept = { path ->
            if (path == "/api/v1/me") throw ServerError("access_denied", 401)
            if (path == "/api/v1/state") Reply("""{"name":"Yapper","configured":false,"openAdmission":true}""") else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertEquals("setup_required", client.state.error)
        } finally { client.dispose() }
    }

    @Test
    fun historyFailureKeepsTheConnectionAndRetries() = runTest {
        val backend = TwoChannels()
        var failing = true
        backend.fault = { path -> if (failing && "/timeline?" in path) throw ServerError("service_unavailable", 503) }
        val client = backend.client(testScheduler)
        try {
            client.connect(ORIGIN)
            runCurrent()
            assertTrue(client.state.connected)
            assertEquals("service_unavailable", client.state.error)
            failing = false
            advanceTimeBy(4_001)
            assertEquals("general history", client.state.messages?.single()?.body)
            assertNull(client.state.error)
            assertEquals(1, backend.fixture.tickets)
        } finally { client.dispose() }
    }

    @Test
    fun sentMessageAppearsFromTheReplyAndDraftsStayWithTheirChannel() = runTest {
        val backend = TwoChannels()
        val client = backend.client(testScheduler)
        try {
            client.connect(ORIGIN)
            runCurrent()
            val (_, alternate) = requireNotNull(client.state.membership).channels
            client.saveDraft("general", "Hello")
            val reply = CompletableDeferred<Unit>()
            backend.holdSend = reply
            val changes = backend.fixture.deltas
            client.send("Hello") { }
            runCurrent()
            assertTrue(client.state.sending)
            assertFalse(client.state.busy)
            client.select(alternate)
            client.saveDraft("alternate", "Another thought")
            runCurrent()
            assertEquals("alternate history", client.state.messages?.single()?.body)
            reply.complete(Unit)
            runCurrent()
            assertFalse(client.state.sending)
            assertEquals("", client.draft("general"))
            assertEquals("Another thought", client.draft("alternate"))
            assertEquals(changes + 1, backend.fixture.deltas)
            client.select(requireNotNull(client.state.membership).channels.first())
            assertEquals(listOf("general history", "Hello"), client.state.messages?.map { it.body })

            // The user kept typing while the message was on its way.
            backend.holdSend = CompletableDeferred<Unit>().also { hold ->
                client.saveDraft("general", "Hello")
                client.send("Hello") { }
                runCurrent()
                client.saveDraft("general", "Hello again")
                hold.complete(Unit)
            }
            runCurrent()
            assertEquals("Hello again", client.draft("general"))
        } finally { client.dispose() }
    }

    @Test
    fun silentConnectionIsReplacedOnlyAfterAnAnnouncedHeartbeat() = runTest {
        for (announced in listOf(false, true)) {
            val backend = Fixture()
            backend.onEvents = { notify ->
                notify(Event(1, "ready", if (announced) buildJsonObject { put("heartbeat", 20) } else null))
                delay(20_000)
                notify(Event(1, "heartbeat"))
                awaitCancellation()
            }
            val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
            try {
                client.connect(ORIGIN)
                runCurrent()
                advanceTimeBy(69_999)
                assertEquals(1, backend.tickets)
                assertTrue(client.state.connected)
                advanceTimeBy(1_002)
                assertEquals(if (announced) 2 else 1, backend.tickets)
            } finally { client.dispose() }
        }
    }

    @Test
    fun retriesSlowDownAndAReturningNetworkConnectsAtOnce() = runTest {
        val backend = Fixture()
        var offline = true
        backend.intercept = { path ->
            if (offline && path == "/api/v1/events/ticket") {
                backend.tickets++
                error("Offline")
            } else null
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            advanceTimeBy(300_000)
            // A fixed two-second retry would have made 150 attempts.
            assertTrue(backend.tickets in 12..25, "${backend.tickets} attempts")
            offline = false
            val attempts = backend.tickets
            client.networkAvailable()
            runCurrent()
            assertTrue(client.state.connected)
            assertEquals(attempts + 1, backend.tickets)
            client.foregrounded()
            runCurrent()
            assertEquals(attempts + 1, backend.tickets)
        } finally { client.dispose() }
    }

    @Test
    fun lastServerOpensOnStartUntilTheUserLeavesIt() = runTest {
        val store = guest()
        val backend = Fixture()
        fun start() = MobileClient(store, false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        val first = start()
        first.resume()
        runCurrent()
        assertEquals("server", first.state.screen)
        first.connect(ORIGIN)
        runCurrent()
        first.dispose()

        var offline = true
        backend.intercept = { if (offline) error("Offline") else null }
        val second = start()
        second.resume()
        runCurrent()
        assertEquals("server", second.state.screen)
        assertEquals("network_error", second.state.error)
        offline = false
        second.networkAvailable()
        runCurrent()
        assertEquals("chat", second.state.screen)
        assertTrue(second.state.connected)
        second.switchServer()
        runCurrent()
        second.dispose()

        val third = start()
        third.resume()
        runCurrent()
        assertEquals("server", third.state.screen)
        assertFalse(third.state.busy)
        assertEquals(1, third.state.savedServers.size)
        third.dispose()
    }

    @Test
    fun ownerReplacesAModeratorPassword() = runTest {
        val backend = Fixture()
        val paths = mutableListOf<String>()
        backend.intercept = { path ->
            paths += path
            when (path) {
                "/api/v1/participants" -> Reply("""{"members":[{"id":"mod","role":"moderator","registered":true},{"id":"visitor","role":"participant"}]}""")
                "/api/v1/participants/mod/password" -> Reply("""{"saved":true}""")
                else -> null
            }
        }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            var page: StaffPage? = null
            client.staffPage("participants", "", "en") { page = it }
            runCurrent()
            val options = requireNotNull(page).items.map { item -> item.actions.find { it.key == "resetPassword" } }
            assertNull(options[1])
            val reset = requireNotNull(options[0])
            val outcomes = mutableListOf<StaffResult>()
            client.applyStaff(reset, listOf("too short"), outcomes::add)
            runCurrent()
            assertFalse("/api/v1/participants/mod/password" in paths)
            client.applyStaff(reset, listOf("a long enough password"), outcomes::add)
            runCurrent()
            assertTrue("/api/v1/participants/mod/password" in paths)
            assertEquals(listOf(StaffResult(error = "invalid_password"), StaffResult()), outcomes)
        } finally { client.dispose() }
    }

    @Test
    fun auditShowsWhenAnActionIsNotConfirmed() = runTest {
        val backend = Fixture()
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect(ORIGIN)
            runCurrent()
            backend.intercept = { path ->
                if (path == "/api/v1/moderation/audit") Reply(
                    """{"events":[{"action":"reset_password","createdAt":"c"},{"action":"reset_password","createdAt":"b","outcome":"failed"},{"action":"reset_password","createdAt":"a","outcome":"unknown"}]}"""
                ) else null
            }
            var page: StaffPage? = null
            client.staffPage("moderationLog", "", "en") { page = it }
            runCurrent()
            val done = "Moderator password reset"
            assertEquals(
                listOf(done, "$done · Not carried out", "$done · Outcome unconfirmed. It may have taken effect."),
                requireNotNull(page).items.map { it.title },
            )
        } finally { client.dispose() }
    }

    /** Two text channels with one message each, and sends that the server confirms. */
    private inner class TwoChannels {
        val fixture = Fixture()
        val timelines = mutableListOf<String>()
        var holdTimeline: CompletableDeferred<Unit>? = null
        var holdSend: CompletableDeferred<Unit>? = null
        var fault: (String) -> Unit = {}
        private var sequence = 5L

        init {
            fixture.intercept = { path ->
                fault(path)
                val channel = path.substringAfter("/channels/").substringBefore('/')
                when {
                    path == "/api/v1/me" -> Reply(MEMBERSHIP.replace("}]}", "},{\"id\":\"alternate\",\"name\":\"alternate\",\"kind\":\"text\"}]}"))
                    "/timeline?" in path -> {
                        timelines += channel
                        holdTimeline?.await()
                        Reply("""{"messages":[${message("$channel-message", "$channel history", 5)}],"before":0,"revision":5}""")
                    }
                    path.endsWith("/messages") -> {
                        holdSend?.await()
                        sequence++
                        Reply(message("sent-$sequence", "Hello", sequence))
                    }
                    else -> null
                }
            }
        }

        private fun message(id: String, body: String, revision: Long) =
            """{"id":"$id","authorId":"user-1","nickname":"Friend","channelId":"c","requestId":"r","sequence":$revision,"body":"$body","createdAt":"2026-01-01T00:00:00Z","revision":$revision,"bodyRevision":0}"""

        fun client(scheduler: TestCoroutineScheduler) =
            MobileClient(guest(), false, fixture, StandardTestDispatcher(scheduler)) { scheduler.currentTime }
    }

    private fun guest() = MemoryStore().apply { saveSecret("guest:$ORIGIN", "guest-session") }

    @Test
    fun pauseEndsAnInterruptedSearchPageAndKeepsItsResultsForARetry() = runTest {
        val backend = Fixture()
        val held = CompletableDeferred<Unit>()
        val events = EventQueue<Event>(EventQueue.UNLIMITED)
        var reads = 0
        var denied = false
        backend.onEvents = { notify -> notify(Event(1, "ready")); for (event in events) notify(event) }
        backend.intercept = { path -> when {
            path == "/api/v1/me" && denied -> throw ServerError("access_denied", 403)
            path == "/api/v1/messages/search" -> {
                reads++
                if (reads == 2) held.await()
                if (reads == 1) searchPage(2, 2) else searchPage(1, 0)
            }
            else -> null
        } }
        val client = MobileClient(guest(), false, backend, StandardTestDispatcher(testScheduler))
        try {
            client.connect(ORIGIN); runCurrent()
            client.search("needle", null); runCurrent()
            client.searchMore(); runCurrent()
            assertTrue(client.state.search.loadingMore)
            denied = true
            events.send(Event(1, "members.changed")); runCurrent()
            assertEquals("access_denied", client.state.connectionProblem)
            assertFalse(client.state.search.loadingMore)
            assertEquals("access_denied", client.state.search.error)
            assertEquals("2", client.state.search.results.single().messageId)
            denied = false
            client.reconnect(); runCurrent()
            client.searchMore(); runCurrent()
            assertEquals(listOf("2", "1"), client.state.search.results.map { it.messageId })
            assertNull(client.state.search.error)
        } finally { held.complete(Unit); client.dispose(); events.close() }
    }

    private val OPEN_POLL = """{"id":"m1","authorId":"user-1","nickname":"Friend","body":"Where?","sequence":1,"revision":1,""" +
        """"bodyRevision":0,"poll":{"voters":[],"options":[{"text":"Here","voters":[]},{"text":"There","voters":[]}]}}"""

    private class Fixture : MobileTransport {
        var intercept: suspend (String) -> Reply? = { null }
        var bearer: String? = null
        var tickets = 0
        var invitations = 0
        var deltas = 0
        var failRefresh = false
        var ticketError: ServerError? = null
        var blockFirstDelta: CompletableDeferred<Unit>? = null
        val deltaStarted = CompletableDeferred<Unit>()
        val sends = mutableListOf<String>()
        val reactions = mutableListOf<String>()
        val polls = mutableListOf<JsonObject>()
        val votes = mutableListOf<String>()
        val closes = mutableListOf<String>()
        var onEvents: suspend (suspend (Event) -> Unit) -> Unit = { notify ->
            notify(Event(1, "ready"))
            awaitCancellation()
        }

        override suspend fun request(
            origin: String,
            path: String,
            payload: JsonElement?,
            cookie: String?,
            bearer: String?,
            methodOverride: HttpMethod?,
        ): Reply = intercept(path.also { this.bearer = bearer }) ?: when {
            path == "/api/v1/state" -> Reply("""{"name":"Yapper","configured":true,"openAdmission":true}""")
            path == "/api/v1/me" -> {
                if (failRefresh) error("Membership fetch failed")
                Reply(MEMBERSHIP)
            }
            path == "/api/v1/events/ticket" -> {
                tickets++
                ticketError?.let { throw it }
                Reply("""{"ticket":"dummy"}""")
            }
            path.contains("/timeline?") -> Reply("""{"messages":[],"before":0,"revision":0}""")
            path.contains("/messages/changes?") -> {
                deltas++
                if (deltas == 1) {
                    deltaStarted.complete(Unit)
                    blockFirstDelta?.await()
                }
                Reply("""{"changes":[]}""")
            }
            path == "/api/v1/invitations" -> {
                invitations++
                Reply("""{"token":"one-time-code"}""")
            }
            path.endsWith("/messages") -> {
                sends += payload!!.jsonObject.getValue("requestId").jsonPrimitive.content
                if (sends.size == 1) error("Response lost after commit")
                Reply("{}")
            }
            path.endsWith("/reactions") -> {
                reactions += "$path $payload"
                Reply("""{"saved":true}""")
            }
            path.endsWith("/polls") -> {
                polls += payload!!.jsonObject
                if (polls.size == 1) error("Response lost after commit")
                Reply("{}")
            }
            path.endsWith("/votes") -> {
                votes += "$path $payload"
                Reply("""{"saved":true,"revision":3}""")
            }
            path.endsWith("/close") -> {
                closes += "$path $payload"
                Reply("""{"saved":true}""")
            }
            else -> error("Unexpected request path $path")
        }

        override suspend fun upload(origin: String, path: String, file: String, size: Long, cookie: String,
                                    bearer: String?, progress: (Long) -> Unit) = error("Unexpected upload")
        override suspend fun download(origin: String, path: String, file: String, cookie: String, bearer: String?,
                                      progress: (Long) -> Unit) = error("Unexpected download")
        override suspend fun events(origin: String, ticket: String, event: suspend (Event) -> Unit) = onEvents(event)
        override fun close() = Unit
    }
}
