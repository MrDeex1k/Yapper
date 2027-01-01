package yapper

import io.ktor.http.HttpMethod
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.io.files.Path
import kotlinx.io.files.SystemTemporaryDirectory
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.add
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlin.time.Clock
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/** A connection has this long to deliver its first event. */
private const val OPENING_MS = 15_000L
/** Connections that end sooner keep the growing delay, so a flapping server is not hammered. */
private const val STABLE_MS = 10_000L
/** Reading several new messages in a row sends one report. */
private const val REPORT_MS = 1_000L
/** Changes of unread channels that arrive this close together cause one membership read. */
private const val VERIFY_MS = 250L
private const val KEPT_HISTORIES = 20
private const val LAST_SERVER = "lastServer"

private class SilentConnection : Exception("No data within the announced interval")

class MobileClient internal constructor(
    private val store: DeviceStore,
    private val debugLoopback: Boolean,
    private val transport: MobileTransport,
    private val dispatcher: CoroutineDispatcher,
    cache: Path = SystemTemporaryDirectory,
    // Wall time, because monotonic clocks can stop while the device sleeps.
    private val now: () -> Long = { Clock.System.now().toEpochMilliseconds() },
) {
    /** Temporary copies of files go to [cacheDirectory], which the client empties when it starts. */
    constructor(store: DeviceStore, debugLoopback: Boolean, cacheDirectory: String) :
        this(store, debugLoopback, Transport(), Dispatchers.Main, cache = Path(cacheDirectory))

    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private var listener: ((MobileState) -> Unit)? = null
    private var socket: Job? = null
    private var pendingGrant: VoiceGrant? = null
    private var voiceGeneration = 0L
    private class Session(val origin: String, val staff: Boolean, secret: String) {
        val cookie = "${cookieName(origin, staff)}=$secret"
        val tokenLock = Mutex()
        val membershipLock = Mutex()
        var accountToken: Pair<String, TimeMark>? = null
    }

    private var session: Session? = null
    private var attempt = 0
    private var waiting = false
    private var lastDataAt = 0L
    private var silenceMs = 0L
    private var memberSync: Job? = null
    private var memberStale = false
    private var memberWaiting = false
    private var memberFailures = 0
    /** Ordered from the least to the most recently opened channel. */
    private val histories = LinkedHashMap<String, History>()
    private var history: History? = null
    private var opened: History? = null
    private var searchJob: Job? = null
    private var searchGeneration = 0L
    private val drafts = mutableMapOf<String, String>()
    private val local = LocalFiles(cache)
    private val fileDrafts: FileDrafts = FileDrafts(scope, local, ::showFiles)
    private val downloads = mutableMapOf<String, Job>()
    private val imageLimit = Semaphore(4)
    private val imageLocks = mutableMapOf<String, Mutex>()
    private var unread = Unread()
    private var report: Job? = null
    private var verification: Job? = null
    private var visible = true
    private var unreachableServer: String? = null
    private val pendingSends = PendingSends(store)
    private var pendingPoll: PollRequest? = null
    /** Reactions on their way, as the message with the emoji. */
    private val changingReactions = mutableSetOf<Pair<String, String>>()
    /** Votes on their way, as the message with the option. */
    private val changingVotes = mutableSetOf<Pair<String, Int>>()
    private var lastVote: Pair<Pair<String, Int>, Long>? = null
    /** Votes accepted by the server whose message revision has not been refreshed yet. */
    private val syncedVotes = mutableMapOf<Pair<String, Int>, Pair<Boolean, Long>>()

    var state = MobileState(savedServers = readServers())
        private set

    fun observe(update: (MobileState) -> Unit) {
        listener = update
        update(state)
    }

    private fun set(next: MobileState) {
        if (state == next) return
        if (state.messages !== next.messages && syncedVotes.isNotEmpty()) {
            syncedVotes.entries.removeAll { (choice, saved) ->
                val message = next.messages?.find { it.id == choice.first }
                message?.poll == null || message.poll.closedAt != null || message.revision >= saved.second
            }
        }
        state = next
        listener?.invoke(next)
    }

    private fun action(work: suspend () -> Unit) {
        if (!state.busy) perform({ copy(busy = it) }, work = work)
    }

    /** Marks only its own kind of work, so sending or loading does not block the other actions. */
    private fun perform(mark: MobileState.(Boolean) -> MobileState, valid: () -> Boolean = { true }, work: suspend () -> Unit): Job {
        set(state.mark(true).copy(error = null))
        return scope.launch {
            try {
                work()
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: Exception) {
                if (valid()) set(state.copy(error = failure.errorCode))
            } finally {
                if (valid()) set(state.mark(false))
            }
        }
    }

    private fun readServers(): List<SavedServer> = runCatching {
        wire.decodeFromString<Map<String, String>>(store.readSetting("servers") ?: "{}")
            .map { SavedServer(it.key, it.value) }
    }.getOrDefault(emptyList())

    private fun remember(origin: String, name: String) {
        val saved = (listOf(SavedServer(origin, name)) + state.savedServers.filter { it.origin != origin }).take(20)
        store.saveSetting("servers", wire.encodeToString(saved.associate { it.origin to it.name }))
        set(state.copy(savedServers = saved))
    }

    /** Returns to the last used server when the app starts. */
    fun resume() {
        if (state.origin.isNotEmpty()) return
        val origin = store.readSetting(LAST_SERVER) ?: state.savedServers.firstOrNull()?.origin ?: return
        if (origin.isEmpty()) return
        action {
            try {
                open(origin)
            } catch (failure: Exception) {
                if (failure !is ServerError && failure !is CancellationException) unreachableServer = origin
                throw failure
            }
        }
    }

    fun connect(address: String) = action { open(address) }

    private suspend fun open(address: String) {
        unreachableServer = null
        val origin = serverOrigin(address, debugLoopback)
        val saved = savedSessions(origin)
        coroutineScope {
            // A returning person waits for one round trip instead of two.
            val early = saved.firstOrNull()?.let { async { attemptMembership(it) } }
            open(origin, saved) { early?.await() }
        }
    }

    private fun savedSessions(origin: String) = listOf("staff" to true, "guest" to false).mapNotNull { (kind, isAccount) ->
        store.readSecret("$kind:$origin")?.takeIf(::validCredential)?.let { Session(origin, isAccount, it) }
    }

    /** Keeps the failure as a value, because it must not end the request for the server's description. */
    private suspend fun attemptMembership(authenticated: Session): Result<Membership> = try {
        Result.success(readMembership(authenticated))
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (failure: Exception) {
        Result.failure(failure)
    }

    private suspend fun open(origin: String, saved: List<Session>, early: suspend () -> Result<Membership>?) {
        val installation = wire.decodeFromString<Installation>(transport.request(origin, "/api/v1/state").body)
        if (!installation.configured) throw ServerError("setup_required")
        resetSession()
        set(state.copy(origin = origin, installation = installation))
        remember(origin, installation.name)
        store.saveSetting(LAST_SERVER, origin)

        for ((index, candidate) in saved.withIndex()) {
            session = candidate
            try {
                activate((if (index == 0) early() else null)?.getOrThrow() ?: readMembership(candidate))
                break
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: Exception) {
                session = null
                if (failure !is ServerError || failure.status >= 500) {
                    // The saved identity still works later, so do not ask for a new one.
                    set(state.copy(origin = "", installation = null))
                    throw failure
                }
                if (failure.code in setOf("participant_banned", "ip_blocked") ||
                    failure.status !in setOf(401, 403)
                ) throw failure
                if (candidate.staff && failure.status == 401) store.removeSecret("staff:$origin")
            }
        }
    }

    fun join(nickname: String, invitation: String) = action {
        val payload = buildJsonObject {
            put("nickname", nickname.trim())
            put("invitation", invitation.trim())
        }
        admit("/api/v1/guests", payload, false)
    }

    fun signIn(username: String, password: String) = action {
        val payload = buildJsonObject {
            put("username", username.trim())
            put("password", password)
        }
        admit("/api/auth/sign-in/username", payload, true)
    }

    private suspend fun admit(path: String, payload: JsonObject, staff: Boolean) {
        val origin = state.origin
        if (origin.isEmpty()) return
        val name = cookieName(origin, staff)
        val existing = if (staff) null else store.readSecret("guest:$origin")?.takeIf(::validCredential)
        val reply = try {
            transport.request(origin, path, payload, cookie = existing?.let { "$name=$it" })
        } catch (failure: ServerError) {
            throw if (staff) failure.forPassword() else failure
        }
        val secret = reply.cookies.firstNotNullOfOrNull {
            it.substringBefore(';').takeIf { pair -> pair.startsWith("$name=") }?.substringAfter('=')
        } ?: existing ?: throw ServerError(if (staff) "login_failed" else "access_denied")
        if (!validCredential(secret)) throw ServerError("access_denied")
        session = Session(origin, staff, secret)
        val saved = store.saveSecret("${if (staff) "staff" else "guest"}:$origin", secret)
        activate(readMembership(currentSession()))
        if (!saved) set(state.copy(error = "session_not_saved"))
    }

    private fun currentSession(): Session = session ?: throw ServerError("access_denied", 401)

    private suspend fun request(
        path: String,
        payload: JsonElement? = null,
        method: HttpMethod? = null,
        authenticated: Session = currentSession(),
    ): String {
        return authorized(path, authenticated) { bearer ->
            transport.request(authenticated.origin, path, payload, authenticated.cookie, bearer, method).body
        }
    }

    private suspend fun <T> authorized(path: String, authenticated: Session, send: suspend (String?) -> T): T {
        if (!authenticated.staff || !path.startsWith("/api/v1/")) return send(null)
        val cached = authenticated.accountToken
        val token = accountToken(authenticated)
        try {
            return send(token)
        } catch (failure: ServerError) {
            if (cached?.first != token || !failure.mayRejectToken) throw failure
        }
        // The server denies before it changes anything, so one retry with a new token is safe.
        // The clock that measures the token's age can stop while the device sleeps.
        return send(accountToken(authenticated, rejected = token))
    }

    private suspend fun accountToken(authenticated: Session, rejected: String? = null): String =
        authenticated.tokenLock.withLock {
            authenticated.accountToken
                ?.takeIf { it.first != rejected && it.second.elapsedNow().inWholeMilliseconds < 240_000 }?.first
                ?: wire.decodeFromString<AccountToken>(
                    transport.request(authenticated.origin, "/api/auth/token", cookie = authenticated.cookie).body,
                ).token.also { authenticated.accountToken = it to TimeSource.Monotonic.markNow() }
        }

    private suspend fun readMembership(authenticated: Session): Membership =
        wire.decodeFromString(request("/api/v1/me", authenticated = authenticated))

    private fun activate(member: Membership) {
        acceptMembership(member)
        show(member.defaultTextChannel())
        attempt = 0
        startEvents()
    }

    /** Keeps the unread list apart, because it changes more often than the rest of the membership. */
    private fun acceptMembership(member: Membership) {
        member.unread?.let(unread::refreshed)
        val channels = member.channels.map { it.id }.toSet()
        set(state.copy(membership = member.copy(unread = null), unread = unread.channels,
            search = state.search.copy(results = state.search.results.filter { it.channelId in channels })))
    }

    private fun Membership.defaultTextChannel() = channels.firstOrNull { it.kind == "text" && !it.archived }
        ?: channels.firstOrNull { it.kind == "text" }

    private fun startEvents() {
        socket?.cancel()
        val authenticated = currentSession()
        waiting = false
        val stream = scope.launch(start = CoroutineStart.LAZY) {
            while (isActive && session === authenticated) {
                var readyAt: Long? = null
                try {
                    listen(authenticated) { readyAt = now() }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: ServerError) {
                    if (failure.status == 401 || failure.status == 403) {
                        pause(authenticated, failure.code)
                        return@launch
                    }
                    // Everyone loses the connection at once during a restart, so spread the returns.
                    if (failure.code == SERVER_RESTART) attempt = maxOf(attempt, 1)
                } catch (_: Exception) {
                    // Retry with a fresh ticket and reconcile from the server.
                }
                if (session !== authenticated) return@launch
                set(state.copy(connected = false))
                if (readyAt?.let { now() - it >= STABLE_MS } == true) attempt = 0
                // Also reconcile while the event transport is unavailable.
                refreshMember()
                syncChat()
                waiting = true
                delay(retryDelay(attempt++))
                waiting = false
            }
        }
        socket = stream
        stream.start()
    }

    private suspend fun listen(authenticated: Session, ready: () -> Unit) {
        val ticket = wire.decodeFromString<Ticket>(
            request("/api/v1/events/ticket", buildJsonObject {}, authenticated = authenticated),
        )
        silenceMs = 0
        coroutineScope {
            var watchdog: Job? = null
            fun expectData(limit: Long) {
                watchdog?.cancel()
                watchdog = launch {
                    delay(limit)
                    throw SilentConnection()
                }
            }
            expectData(OPENING_MS)
            transport.events(authenticated.origin, ticket.ticket) { event ->
                // The socket reads on threads of its own, but the state and its listener belong to the dispatcher.
                withContext(dispatcher) {
                    lastDataAt = now()
                    if (event.type == "ready") {
                        // Older servers do not announce heartbeats, so their silence proves nothing.
                        silenceMs = (event.payload?.get("heartbeat")?.jsonPrimitive?.longOrNull ?: 0) * 2_500
                        ready()
                        set(state.copy(connected = true, connectionProblem = null))
                    }
                    if (silenceMs > 0) expectData(silenceMs) else watchdog?.cancel()
                    receive(event)
                }
            }
            watchdog?.cancel()
        }
    }

    private fun receive(event: Event) {
        when (event.type) {
            "ready" -> {
                refreshMember()
                syncChat()
                reportRead()
            }
            "catalog.changed", "members.changed" -> refreshMember()
            "message.created", "messages.changed" -> {
                val channelId = event.payload?.get("channelId")?.jsonPrimitive?.contentOrNull
                if (channelId == null || channelId == state.channel?.id) {
                    if (opened != null && history?.suspendsRead == true &&
                        event.type == "message.created" && event.payload?.get("authorId")?.jsonPrimitive?.contentOrNull != state.membership?.participant?.id
                    ) {
                        // The mark stays in the channel list when the person leaves without reading on.
                        unread.announce(channelId ?: return, event.payload["sequence"]?.jsonPrimitive?.longOrNull ?: 0)
                        opened?.newerArrived = true
                        set(state.copy(newerArrived = history?.messages != null, unread = unread.channels))
                    }
                    if (!receiveMessage(event)) syncChat()
                    return
                }
                if (event.type == "messages.changed" && channelId in state.unread) verifyUnread()
                val authorId = event.payload["authorId"]?.jsonPrimitive?.contentOrNull
                if (event.type == "message.created" && authorId != state.membership?.participant?.id) {
                    unread.announce(channelId, event.payload["sequence"]?.jsonPrimitive?.longOrNull ?: 0)
                    set(state.copy(unread = unread.channels))
                }
            }
            "channel.read" -> {
                val channelId = event.payload?.get("channelId")?.jsonPrimitive?.contentOrNull ?: return
                val sequence = event.payload["sequence"]?.jsonPrimitive?.longOrNull ?: return
                if (!unread.readElsewhere(channelId, sequence)) verifyUnread()
                set(state.copy(unread = unread.channels))
            }
        }
    }

    private fun receiveMessage(event: Event): Boolean {
        val payload = event.payload ?: return false
        val target = history ?: return false
        if (opened?.suspendsRead == true) return false
        // Older servers do not name the previous revision.
        val previous = payload["previousRevision"]?.jsonPrimitive?.longOrNull ?: return false
        val message = runCatching { wire.decodeFromJsonElement<Message>(payload) }.getOrNull() ?: return false
        if (!target.receive(message, previous)) return false
        publish(target)
        return true
    }

    /** Stops all work until the user reconnects: the server ended this identity's access. */
    private fun pause(authenticated: Session, problem: String) {
        if (session !== authenticated) return
        cancelVoice()
        memberSync?.cancel()
        verification?.cancel()
        searchGeneration++
        searchJob?.cancel()
        history?.cancel()
        val search = state.search
        set(state.copy(connected = false, connectionProblem = problem, loadingOlder = false, loadingNewer = false,
            // An interrupted search can be tried again after the person reconnects.
            search = if (search.loading || search.loadingMore) search.copy(loading = false, loadingMore = false, error = problem) else search))
        socket?.cancel()
    }

    fun reconnect() {
        if (state.busy || state.connectionProblem == null || session == null) return
        set(state.copy(connectionProblem = null))
        attempt = 0
        startEvents()
    }

    /** The device gained or changed its network. A connection from before cannot be trusted. */
    fun networkAvailable() {
        if (retryUnreachable() || session == null || state.membership == null || state.connectionProblem != null) return
        set(state.copy(connected = false))
        startEvents()
    }

    /** The app returned to the screen. Timers may have stopped, so check the connection now. */
    fun foregrounded() {
        visible = true
        reportRead()
        if (retryUnreachable() || session == null || state.membership == null || state.connectionProblem != null) return
        if (state.connected) {
            if (silenceMs == 0L || now() - lastDataAt <= silenceMs / 2) return
            set(state.copy(connected = false))
        } else if (!waiting) return
        startEvents()
    }

    /** The app left the screen, so new messages in the open channel are not read yet. */
    fun backgrounded() {
        visible = false
    }

    private fun retryUnreachable(): Boolean {
        if (unreachableServer == null || state.busy) return false
        resume()
        return true
    }

    /** Reads the membership in the background. A failure is retried and keeps the live connection. */
    /** Asks the server whether channels are still unread. */
    private fun verifyUnread() {
        if (verification?.isActive == true) return
        verification = scope.launch {
            delay(VERIFY_MS)
            refreshMember()
        }
    }

    private fun refreshMember() {
        val authenticated = session ?: return
        memberStale = true
        if (memberSync?.isActive == true && !memberWaiting) return
        memberSync?.cancel()
        memberWaiting = false
        memberSync = scope.launch {
            while (memberStale && session === authenticated && state.connectionProblem == null) {
                memberStale = false
                try {
                    syncMember()
                    memberFailures = 0
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    if (failure is ServerError && (failure.status == 401 || failure.status == 403)) {
                        pause(authenticated, failure.code)
                        return@launch
                    }
                    memberStale = true
                    memberWaiting = true
                    delay(retryDelay(memberFailures++, 2_000))
                    memberWaiting = false
                }
            }
        }
    }

    private suspend fun syncMember() {
        val authenticated = session ?: return
        authenticated.membershipLock.withLock {
            if (session !== authenticated) return
            unread.refreshing()
            val next = readMembership(authenticated)
            if (session !== authenticated) return
            val selected = state.channel?.id
            val channel = next.channels.find { it.id == selected && it.kind == "text" } ?: next.defaultTextChannel()
            acceptMembership(next)
            if (channel?.id != selected) show(channel) else set(state.copy(channel = channel))
        }
    }

    fun select(channel: Channel) {
        if (state.connectionProblem != null || channel.kind != "text") return
        if (state.channel?.id == channel.id) {
            if (opened != null || state.targetSequence != null) backToNewest()
            return
        }
        show(channel)
    }

    private fun keepHistory(item: History) {
        histories.remove(item.channelId)
        histories[item.channelId] = item
        if (histories.size > KEPT_HISTORIES) histories.remove(histories.keys.first())
    }

    /** Opens a channel from memory at once and reads only what changed since the last visit. */
    private fun show(channel: Channel?, bumpNavigation: Boolean = false) {
        history?.cancel()
        history?.let { if (it === histories[it.channelId]) it.trimCache() }
        opened = null
        if (channel?.id != state.channel?.id && state.search.channelId != null) updateSearch(state.search.query, channel?.id)
        val next = channel?.let { histories.remove(it.id) ?: History(it.id) }
        history = next
        if (next != null) keepHistory(next)
        unread.show(channel?.id)
        set(state.copy(channel = channel, messages = next?.messages, files = currentFiles(channel), hasOlder = next != null && next.before != 0L,
            loadingOlder = false, loadingNewer = false, hasNewer = false, catchingUp = false,
            openedWindow = false, targetSequence = null, newerArrived = false, unread = unread.channels,
            navigation = if (bumpNavigation) state.navigation + 1 else state.navigation))
        syncChat()
    }

    private fun publish(source: History) {
        if (source !== history) return
        if (!source.suspendsRead) source.newerArrived = false
        if (opened === source && !source.suspendsRead) keepHistory(source)
        set(state.copy(messages = source.messages, hasOlder = source.before != 0L,
            hasNewer = source.after != 0L, catchingUp = source.catchingUp,
            newerArrived = source.newerArrived))
        if (source.suspendsRead) return
        unread.show(source.channelId)
        if (state.unread != unread.channels) set(state.copy(unread = unread.channels))
        val self = state.membership?.participant?.id
        val newest = source.messages?.lastOrNull { it.authorId != self } ?: return
        unread.seen(source.channelId, newest.sequence)
        if (!unread.hasReports || report?.isActive == true) return
        report = scope.launch {
            delay(REPORT_MS)
            reportRead()
        }
    }

    /** Tells the server how far the person read, so their other devices drop the marks. */
    private fun reportRead() {
        val authenticated = session ?: return
        if (!visible || state.connectionProblem != null || opened?.suspendsRead == true) return
        val source = unread
        for ((channelId, sequence) in source.takeReports()) scope.launch {
            try {
                request("/api/v1/channels/$channelId/read", buildJsonObject { put("sequence", sequence) },
                    authenticated = authenticated)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                source.failed(channelId, sequence)
            }
        }
    }

    private fun syncChat() {
        val target = history ?: return
        val authenticated = session ?: return
        if (state.connectionProblem != null) return
        target.stale = true
        if (target.sync?.isActive == true && !target.waiting) return
        target.sync?.cancel()
        target.waiting = false
        target.sync = scope.launch {
            while (target.stale) {
                target.stale = false
                try {
                    target.lock.withLock { readLatest(target, authenticated) }
                    target.failures = 0
                    if (target.reported != null && state.error == target.reported) set(state.copy(error = null))
                    target.reported = null
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    if (target !== history || session !== authenticated) return@launch
                    val denied = failure is ServerError && (failure.status == 401 || failure.status == 403)
                    // A background refresh retries quietly, but an empty channel needs an explanation.
                    if (denied || target.messages == null && target.reported == null) {
                        target.reported = failure.errorCode
                        set(state.copy(error = failure.errorCode))
                    }
                    if (denied) return@launch
                    target.stale = true
                    target.waiting = true
                    delay(retryDelay(target.failures++, 2_000))
                    target.waiting = false
                }
            }
        }
    }

    private suspend fun readPage(target: History, authenticated: Session, before: Long) {
        val cursor = if (before == 0L && target.around != null) "around=${target.around}" else "before=$before"
        val page = wire.decodeFromString<Timeline>(
            request("/api/v1/channels/${target.channelId}/timeline?$cursor", authenticated = authenticated),
        )
        if (session !== authenticated || target !== history) return
        target.before = page.before
        if (before == 0L) {
            target.revision = page.revision
            target.after = page.after
        }
        target.messages = (target.messages.orEmpty() + page.messages).distinctBy { it.id }.sortedBy { it.sequence }
        publish(target)
    }

    private suspend fun readLatest(target: History, authenticated: Session) {
        if (target.revision == null) readPage(target, authenticated, 0)
        while (true) {
            val cursor = target.revision ?: return
            val batch = wire.decodeFromString<Changes>(
                request("/api/v1/channels/${target.channelId}/messages/changes?after=$cursor", authenticated = authenticated),
            ).changes
            if (session !== authenticated || target !== history) return
            val next = batch.maxOfOrNull { it.revision } ?: cursor
            if (next <= cursor) {
                target.catchingUp = false
                publish(target)
                return
            }
            target.messages = reconcileMessages(target.messages.orEmpty(), batch, target.before, target.after)
            target.revision = next
            if (batch.size < 100) {
                target.catchingUp = false
                publish(target)
                return
            }
            publish(target)
        }
    }

    fun loadOlder() {
        val target = history ?: return
        val authenticated = session ?: return
        if (state.loadingOlder || state.connectionProblem != null || target.before == 0L) return
        target.older = perform({ copy(loadingOlder = it) }, valid = { target === history }) {
            target.lock.withLock { if (target.before != 0L) readPage(target, authenticated, target.before) }
        }
    }

    fun loadNewer() {
        val target = opened ?: return
        val authenticated = session ?: return
        if (state.loadingNewer || state.connectionProblem != null || target.after == 0L) return
        target.newer = perform({ copy(loadingNewer = it) }, valid = { target === history }) {
            var needsSync = false
            target.lock.withLock {
                if (target.after == 0L) return@withLock
                val page = wire.decodeFromString<Timeline>(request(
                    "/api/v1/channels/${target.channelId}/timeline?after=${target.after}", authenticated = authenticated,
                ))
                if (session !== authenticated || target !== history) return@withLock
                target.messages = (target.messages.orEmpty() + page.messages).distinctBy { it.id }.sortedBy { it.sequence }
                target.after = page.after
                val staleRevision = target.revision?.let { page.revision < it } == true
                if (page.after == 0L || staleRevision) {
                    target.revision = minOf(target.revision ?: page.revision, page.revision)
                    if (page.after == 0L) target.catchingUp = true
                    needsSync = true
                }
                publish(target)
            }
            // syncChat owns retries, including a failed final change read after the revision rewind.
            if (needsSync && target === history) syncChat()
        }
    }

    fun openMessage(channelId: String, sequence: Long) {
        val channel = state.membership?.channels?.find { it.id == channelId && it.kind == "text" } ?: return
        if (state.connectionProblem != null || sequence <= 0) return
        // Flush the messages already seen before suspending reports for an old window.
        reportRead()
        // The live list comes first, then the window on screen. Only a target in neither needs a request.
        val target = listOfNotNull(histories[channelId], opened?.takeIf { it.channelId == channelId })
            .firstOrNull { it.messages.orEmpty().any { message -> message.sequence == sequence } } ?: History(channelId, sequence)
        if (history === target) {
            set(state.copy(targetSequence = sequence, navigation = state.navigation + 1))
            return
        }
        history?.cancel()
        history?.let { if (it === histories[it.channelId]) it.trimCache() }
        history = target
        opened = target.takeIf { it !== histories[channelId] }
        if (target.suspendsRead) unread.show(null) else unread.show(channelId)
        set(state.copy(channel = channel, messages = target.messages, files = currentFiles(channel),
            hasOlder = target.before != 0L, hasNewer = target.after != 0L, catchingUp = target.catchingUp,
            loadingOlder = false, loadingNewer = false, openedWindow = opened != null,
            targetSequence = sequence, navigation = state.navigation + 1, newerArrived = target.newerArrived, unread = unread.channels))
        syncChat()
    }

    fun backToNewest() {
        val channel = state.channel ?: return
        if (opened == null && state.targetSequence == null) return
        show(channel, bumpNavigation = true)
    }

    /** Called only by an explicit submit action. Editing text and scope makes no request. */
    fun updateSearch(query: String, channelId: String?) {
        if (state.search.query == query && state.search.channelId == channelId) return
        searchGeneration++
        searchJob?.cancel()
        set(state.copy(search = MessageSearchState(query = query, channelId = channelId)))
    }

    fun search(query: String, channelId: String?) {
        if (state.connectionProblem != null) return
        searchGeneration++
        searchJob?.cancel()
        set(state.copy(search = MessageSearchState(query = query, channelId = channelId, submitted = true)))
        readSearch(false)
    }

    fun searchMore() {
        if (state.connectionProblem != null || state.search.before == 0L || state.search.loading || state.search.loadingMore) return
        readSearch(true)
    }

    private fun readSearch(more: Boolean) {
        val authenticated = session ?: return
        val submitted = state.search
        val generation = ++searchGeneration
        if (messageLength(submitted.query.trim()) < 3) {
            set(state.copy(search = submitted.copy(error = "searchHint")))
            return
        }
        set(state.copy(search = submitted.copy(loading = !more, loadingMore = more, error = null)))
        searchJob = scope.launch {
            try {
                val page = wire.decodeFromString<SearchPage>(request("/api/v1/messages/search", buildJsonObject {
                    put("query", submitted.query.trim())
                    submitted.channelId?.let { put("channelId", it) }
                    if (more) put("before", submitted.before)
                }, authenticated = authenticated))
                if (generation != searchGeneration || session !== authenticated) return@launch
                val listed = state.membership?.channels.orEmpty().map { it.id }.toSet()
                val current = state.search
                set(state.copy(search = current.copy(
                    results = ((if (more) current.results else emptyList()) + page.results)
                        .distinctBy { it.messageId }.filter { it.channelId in listed },
                    before = page.before, loading = false, loadingMore = false, error = null,
                )))
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (generation == searchGeneration && session === authenticated) set(state.copy(search = state.search.copy(
                    loading = false, loadingMore = false,
                    error = if (failure is ServerError && failure.status == 400) "searchHint" else failure.errorCode,
                )))
            }
        }
    }

    private fun draftKey(channelId: String) = "${state.origin}:${state.membership?.participant?.id}:$channelId"

    /** Unsent text of one channel. It stays in memory only. */
    fun draft(channelId: String): String = drafts[draftKey(channelId)].orEmpty()

    private fun sendKey(channelId: String) = "send:${state.origin}:${state.membership?.participant?.id}:$channelId"

    /** Clearing the text gives up a failed message, so the same text written again is a new one. */
    fun saveDraft(channelId: String, body: String) {
        val key = draftKey(channelId)
        // With files left, the rest of the message still waits.
        if (body.isBlank() && !drafts[key].isNullOrBlank() && fileDrafts.of(key).isEmpty()) pendingSends.forget(sendKey(channelId))
        if (body.isEmpty()) drafts.remove(key) else drafts[key] = body
    }

    private fun currentFiles(channel: Channel?): List<DraftFile> = channel?.let { fileDrafts.of(draftKey(it.id)) }.orEmpty()

    private fun showFiles() = set(state.copy(files = currentFiles(state.channel)))

    private fun uploads(authenticated: Session) = object : Uploads {
        override suspend fun reserve(name: String, size: Long) = wire.decodeFromString<Attachment>(
            request("/api/v1/attachments", buildJsonObject {
                put("name", name)
                put("size", size)
            }, authenticated = authenticated),
        ).id

        override suspend fun send(id: String, path: String, size: Long, progress: (Long) -> Unit) {
            val target = contentPath(id)
            authorized(target, authenticated) { bearer ->
                transport.upload(authenticated.origin, target, path, size, authenticated.cookie, bearer,
                    steps(size, progress))
            }
        }

        override fun discard(id: String) {
            scope.launch {
                try {
                    request("/api/v1/attachments/$id/delete", buildJsonObject {}, authenticated = authenticated)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) { }
            }
        }
    }

    private fun contentPath(id: String) = "/api/v1/attachments/$id/content"

    /** A fast connection reports more often than anyone can see. */
    private fun steps(size: Long, progress: (Long) -> Unit): (Long) -> Unit {
        var shown = 0L
        return { bytes ->
            if (bytes >= size || bytes - shown >= size / 100) {
                shown = bytes
                progress(bytes)
            }
        }
    }

    /**
     * Adds the files that fit to the open channel's message and returns their keys in the same order.
     * The app then copies each one to a [newLocalFile] and calls [provideFile] or [failFile].
     */
    fun addFiles(chosen: List<PickedFile>): List<String> {
        val channel = state.channel?.takeIf { !it.archived } ?: return emptyList()
        if (state.connectionProblem != null) return emptyList()
        val added = fileDrafts.add(draftKey(channel.id), chosen)
        if (added.size < chosen.size) set(state.copy(error = "tooManyFiles"))
        return added.map { it.key }
    }

    fun newLocalFile(): String = local.create()

    fun provideFile(key: String, path: String) {
        val authenticated = session ?: return local.remove(path)
        fileDrafts.provide(key, path, uploads(authenticated))
    }

    fun failFile(key: String) = fileDrafts.fail(key)

    fun retryFile(key: String) { session?.let { fileDrafts.retry(key, uploads(it)) } }

    fun removeFile(key: String) { session?.let { fileDrafts.remove(key, uploads(it)) } }

    private suspend fun fetch(attachment: Attachment, path: String, authenticated: Session, progress: (Long) -> Unit) {
        val source = contentPath(attachment.id)
        authorized(source, authenticated) { bearer ->
            transport.download(authenticated.origin, source, path, authenticated.cookie, bearer, progress)
        }
        if (local.size(path) != attachment.size) throw ServerError("network_error")
    }

    /**
     * Saves the file under its own name in a temporary place and returns its path, or null after a failure.
     * The app moves it to where the person wants it and then calls [removeDownload].
     */
    fun download(attachment: Attachment, completion: (String?) -> Unit) {
        val authenticated = session ?: return completion(null)
        val id = attachment.id
        if (id in downloads) return
        set(state.copy(downloads = state.downloads + (id to 0L), error = null))
        // The job must be known before it can end.
        val job = scope.launch(start = CoroutineStart.LAZY) {
            val path = local.createNamed(attachment.name)
            var complete = false
            try {
                fetch(attachment, path, authenticated, steps(attachment.size) { received ->
                    scope.launch { if (id in state.downloads) set(state.copy(downloads = state.downloads + (id to received))) }
                })
                complete = true
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                set(state.copy(error = failure.errorCode))
            } finally {
                if (!complete) local.removeNamed(path)
                if (downloads[id] === coroutineContext[Job]) {
                    downloads.remove(id)
                    set(state.copy(downloads = state.downloads - id))
                }
                completion(path.takeIf { complete })
            }
        }
        downloads[id] = job
        job.start()
    }

    fun cancelDownload(id: String) { downloads[id]?.cancel() }

    fun removeDownload(path: String) = local.removeNamed(path)

    fun reportError(key: String) = set(state.copy(error = key))

    /** The local copy of an image, or null if it cannot be loaded now. */
    suspend fun image(attachment: Attachment): String? = withContext(dispatcher) {
        val authenticated = session ?: return@withContext null
        imageLocks.getOrPut(attachment.id) { Mutex() }.withLock {
            local.image(attachment.id) ?: imageLimit.withPermit {
                val path = local.create()
                try {
                    fetch(attachment, path, authenticated) { }
                    if (session === authenticated) local.keepImage(attachment.id, path) else null
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    null
                } finally {
                    local.remove(path)
                }
            }
        }
    }

    /** Clears the channel's draft on success, unless it changed while the message was on its way. */
    fun send(body: String, completion: (Boolean) -> Unit) {
        if (state.sending || state.connectionProblem != null) return
        val owner = session ?: return
        val current = history ?: return
        val channel = state.channel?.takeIf { it.id == current.channelId && !it.archived } ?: return
        val draft = draftKey(channel.id)
        val key = sendKey(channel.id)
        val trimmed = body.trim()
        val files = fileDrafts.of(draft)
        if (files.any { it.id == null }) return
        val ids = files.mapNotNull { it.id }
        if (canSend(trimmed, files) && (opened != null || state.targetSequence != null)) backToNewest()
        val target = history ?: return
        perform({ copy(sending = it) }, valid = { session === owner }) {
            if (!canSend(trimmed, files)) throw ServerError("invalid_message")
            val id = pendingSends.prepare(key, trimmed, ids)
            val reply = request("/api/v1/channels/${channel.id}/messages", buildJsonObject {
                put("body", trimmed)
                put("requestId", id)
                if (ids.isNotEmpty()) putJsonArray("attachments") { ids.forEach { add(it) } }
            }, authenticated = owner)
            // The draft and its request ID stay, so sending it again later repeats this request.
            if (session !== owner) return@perform
            pendingSends.forget(key)
            if (drafts[draft]?.trim() == trimmed) drafts.remove(draft)
            fileDrafts.sent(draft, ids)
            showSent(reply, target)
            completion(true)
        }
    }

    /** Shows the message that the server has just stored, among the newest ones. */
    private fun showSent(reply: String, target: History) {
        if (state.channel?.id == target.channelId && (opened != null || state.targetSequence != null)) backToNewest()
        val live = histories[target.channelId] ?: target
        val sent = runCatching { wire.decodeFromString<Message>(reply) }.getOrNull()
        if (sent != null) {
            live.add(sent)
            publish(live)
        }
        // The event connection announces the message too and reads the changes before it.
        if (live === history && (sent == null || !state.connected)) syncChat()
    }

    /** Leaves the channel's draft unchanged. After a failure, the same poll from the same [form] repeats its request. */
    fun sendPoll(form: String, question: String, options: List<String>, completion: (Boolean) -> Unit) {
        if (state.sending || state.connectionProblem != null) return
        val owner = session ?: return
        val current = history ?: return
        val channel = state.channel?.takeIf { it.id == current.channelId } ?: return
        val poll = PollRequest(form, channel.id, plainLine(question), filledOptions(options))
        perform({ copy(sending = it) }, valid = { session === owner }) {
            try {
                // The channel may have been archived while the form was open.
                if (channel.archived) throw ServerError("channel_archived")
                pollProblem(poll.question, poll.options)?.let { throw ServerError(it) }
                val sent = pendingPoll?.takeIf { it == poll } ?: poll.also { pendingPoll = it }
                val reply = request("/api/v1/channels/${channel.id}/polls", buildJsonObject {
                    put("requestId", sent.id)
                    put("question", sent.question)
                    putJsonArray("options") { sent.options.forEach { add(it) } }
                }, authenticated = owner)
                if (session !== owner) return@perform
                pendingPoll = null
                showSent(reply, current)
            } catch (failure: Exception) {
                if (failure !is CancellationException && session === owner) completion(false)
                throw failure
            }
            completion(true)
        }
    }

    fun edit(message: Message, body: String, completion: (Boolean) -> Unit) = action {
        if (state.connectionProblem != null) return@action
        val channel = state.channel ?: return@action
        val trimmed = body.trim()
        if (channel.archived) return@action
        if (!canSaveEdit(message, trimmed)) throw ServerError("invalid_message")
        request("/api/v1/channels/${channel.id}/messages/${message.id}/edit", buildJsonObject {
            put("body", trimmed)
            put("bodyRevision", message.bodyRevision)
        })
        completion(true)
        syncChat()
    }

    fun delete(message: Message) = action {
        if (state.connectionProblem != null) return@action
        val channel = state.channel ?: return@action
        request("/api/v1/channels/${channel.id}/messages/${message.id}/delete", buildJsonObject {})
        syncChat()
    }

    /** Adds or withdraws the person's reaction. A repeated tap waits for the first one. */
    fun toggleReaction(message: Message, emoji: String) {
        val owner = session ?: return
        val channel = state.channel?.takeIf { !it.archived } ?: return
        val self = state.membership?.participant?.id ?: return
        if (state.connectionProblem != null) return
        val change = message.id to emoji
        if (!changingReactions.add(change)) return
        val current = state.messages?.find { it.id == message.id } ?: message
        val active = current.reactions.none { it.emoji == emoji && it.includes(self) }
        perform({ this }, valid = { session === owner }) {
            try {
                request("/api/v1/channels/${channel.id}/messages/${message.id}/reactions", buildJsonObject {
                    put("emoji", emoji)
                    put("active", active)
                }, authenticated = owner)
            } finally {
                if (session === owner) {
                    changingReactions.remove(change)
                    // A failure can mean that the shown message is out of date.
                    syncChat()
                }
            }
        }
    }

    /** Votes for the option or takes the vote back. A repeated tap waits for the first one. */
    fun toggleVote(message: Message, option: Int) {
        val owner = session ?: return
        val channel = state.channel?.takeIf { !it.archived } ?: return
        val self = state.membership?.participant?.id ?: return
        if (state.connectionProblem != null) return
        val current = state.messages?.find { it.id == message.id } ?: message
        val poll = current.poll?.takeIf { it.closedAt == null } ?: return
        val optionItem = poll.options.getOrNull(option) ?: return
        val change = message.id to option
        val synced = syncedVotes[change]?.takeIf { it.second > current.revision }?.first
        val active = !(synced ?: optionItem.includes(self))
        // The answer of a fast server arrives between the two taps of a double tap.
        val started = now()
        if (lastVote?.let { (last, at) -> last == change && started - at in 0..<DOUBLE_TAP_TIME } == true) return
        if (!changingVotes.add(change)) return
        lastVote = change to started
        perform({ this }, valid = { session === owner }) {
            try {
                val reply = request("/api/v1/channels/${channel.id}/messages/${message.id}/votes", buildJsonObject {
                    put("option", option)
                    put("active", active)
                }, authenticated = owner)
                if (session === owner) {
                    val revision = wire.decodeFromString<VoteSaved>(reply).revision
                    val shown = state.messages?.find { it.id == message.id }
                    if (shown?.poll != null && shown.poll.closedAt == null && shown.revision < revision) {
                        syncedVotes[change] = active to revision
                    } else syncedVotes.remove(change)
                }
            } catch (failure: Exception) {
                if (failure !is CancellationException && session === owner && lastVote?.first == change) {
                    lastVote = null
                }
                throw failure
            } finally {
                if (session === owner) {
                    changingVotes.remove(change)
                    // A failure can mean that the shown poll is out of date.
                    syncChat()
                }
            }
        }
    }

    fun closePoll(message: Message) {
        if (state.busy || state.connectionProblem != null) return
        val owner = session ?: return
        val channel = state.channel ?: return
        perform({ copy(busy = it) }, valid = { session === owner }) {
            request("/api/v1/channels/${channel.id}/messages/${message.id}/close", buildJsonObject {}, authenticated = owner)
            if (session === owner) syncChat()
        }
    }

    internal fun staffRequest(path: String, payload: String?, method: String,
                              refreshAdmission: Boolean = false, completion: (String?, String?) -> Unit) = action {
        val role = state.membership?.participant?.role
        if (state.connectionProblem != null || role != "owner" && role != "moderator") {
            completion(null, "access_denied")
            return@action
        }
        val resource = path.substringBefore('?')
        require(resource.startsWith("/api/v1/") && "://" !in resource && ".." !in resource)
        val reply = try {
            val body = request(path, payload?.let(wire::parseToJsonElement), HttpMethod.parse(method))
            if (refreshAdmission) {
                val installation = wire.decodeFromString<Installation>(transport.request(state.origin, "/api/v1/state").body)
                set(state.copy(installation = installation))
            }
            body
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            completion(null, (failure as? ServerError)?.code ?: "network_error")
            return@action
        }
        completion(reply, null)
        if (method != "GET") {
            if (path == "/api/v1/admission") {
                val open = wire.decodeFromString<AdmissionSetting>(reply).openAdmission
                set(state.copy(installation = state.installation?.copy(openAdmission = open)))
            }
            syncMember()
        }
    }

    fun requestVoice(channel: Channel, start: (VoiceGrant) -> Unit) {
        if (state.connectionProblem != null || channel.kind != "voice" || channel.archived) return
        joinVoice(channel, null, start)
    }

    fun recoverVoice(identity: String, start: (VoiceGrant) -> Unit) {
        scope.launch {
            while (state.joiningVoice && pendingGrant?.identity == identity) delay(25)
            val channel = state.voice?.channel ?: return@launch
            if (pendingGrant?.identity != identity) return@launch
            joinVoice(channel, identity, start)
        }
    }

    private fun joinVoice(channel: Channel, resume: String?, start: (VoiceGrant) -> Unit) {
        val authenticated = session ?: return
        if (state.joiningVoice) return
        val generation = ++voiceGeneration
        perform({ copy(joiningVoice = it) }) { openVoice(authenticated, channel, resume, generation, start) }
    }

    private suspend fun openVoice(authenticated: Session, channel: Channel, resume: String?, generation: Long,
                                  start: (VoiceGrant) -> Unit) {
        try {
            val grant = wire.decodeFromString<VoiceGrant>(request("/api/v1/voice/grant", buildJsonObject {
                put("channelId", channel.id)
                if (resume != null) put("resumeIdentity", resume)
            }, authenticated = authenticated))
            if (generation != voiceGeneration) {
                revokeVoice(grant, authenticated)
                return
            }
            val expected = state.origin.replaceFirst("http", "ws") + "/livekit"
            if (grant.url.trimEnd('/') != expected || grant.channelId != channel.id) {
                revokeVoice(grant, authenticated)
                throw ServerError("voice_error")
            }
            pendingGrant = grant
            val deafened = resume != null && state.voice?.deafened == true
            set(state.copy(voice = VoiceState(channel, deafened = deafened, canPublish = grant.canPublish)))
            start(grant)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            if (generation != voiceGeneration) return
            val prior = pendingGrant
            pendingGrant = null
            set(state.copy(voice = null))
            if (prior?.identity == resume && prior != null) {
                try { revokeVoice(prior, authenticated) } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) { }
            }
            throw failure
        }
    }

    fun voiceUpdate(identity: String, connected: Boolean, microphone: Boolean, deafened: Boolean, peers: List<VoicePeer>) {
        val voice = state.voice ?: return
        if (pendingGrant?.identity != identity) return
        set(state.copy(voice = voice.copy(
            connected = connected, microphone = microphone, deafened = deafened, peers = peers,
        )))
    }

    fun cancelVoice() {
        val identity = pendingGrant?.identity
        if (identity != null) voiceEnded(identity, false) else voiceGeneration++
    }

    fun voiceEnded(identity: String, failed: Boolean) {
        val grant = pendingGrant?.takeIf { it.identity == identity } ?: return
        voiceGeneration++
        pendingGrant = null
        val authenticated = session
        set(state.copy(voice = null, error = if (failed) "voice_error" else state.error))
        if (authenticated != null) scope.launch {
            try {
                revokeVoice(grant, authenticated)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) { }
        }
    }

    private suspend fun revokeVoice(grant: VoiceGrant, authenticated: Session) {
        request("/api/v1/voice/leave", buildJsonObject { put("identity", grant.identity) }, authenticated = authenticated)
    }

    fun switchServer() = action {
        cancelVoice()
        store.saveSetting(LAST_SERVER, "")
        resetSession()
        set(MobileState(savedServers = state.savedServers, busy = true))
    }

    fun signOut() = action {
        val authenticated = session ?: return@action
        cancelVoice()
        store.removeSecret("${if (authenticated.staff) "staff" else "guest"}:${authenticated.origin}")
        resetSession()
        if (authenticated.staff) {
            try {
                request("/api/auth/sign-out", buildJsonObject {}, authenticated = authenticated)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                set(state.copy(error = "remote_sign_out_unconfirmed"))
            }
        }
    }

    /** Reports the outcome to the form, which stays open after an error. */
    fun changePassword(current: String, replacement: String, repeated: String, completion: (String?) -> Unit) {
        val problem = when {
            replacement != repeated -> "passwordMismatch"
            codePoints(replacement) !in 12..128 -> "invalid_password"
            else -> null
        }
        if (problem != null) return completion(problem)
        action {
            val error = try {
                request("/api/auth/account/password", buildJsonObject {
                    put("currentPassword", current)
                    put("newPassword", replacement)
                })
                null
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                ((failure as? ServerError)?.forPassword() ?: failure).errorCode
            }
            completion(error)
        }
    }

    /** Keeps this session when the server cannot end the others, so the person can try again. */
    fun signOutEverywhere() = action {
        val authenticated = currentSession()
        try {
            request("/api/auth/revoke-sessions", buildJsonObject {}, authenticated = authenticated)
        } catch (failure: ServerError) {
            if (failure.status != 401) throw failure
        }
        cancelVoice()
        store.removeSecret("staff:${authenticated.origin}")
        resetSession()
    }

    private fun resetSession() {
        session = null
        socket?.cancel()
        socket = null
        pendingGrant = null
        voiceGeneration++
        memberSync?.cancel()
        memberSync = null
        memberFailures = 0
        history?.cancel()
        history = null
        opened = null
        pendingPoll = null
        changingReactions.clear()
        changingVotes.clear()
        lastVote = null
        syncedVotes.clear()
        searchGeneration++
        searchJob?.cancel()
        histories.clear()
        report?.cancel()
        verification?.cancel()
        unread = Unread()
        fileDrafts.clear()
        downloads.values.toList().forEach(Job::cancel)
        downloads.clear()
        imageLocks.clear()
        local.clear()
        set(state.copy(membership = null, channel = null, messages = null, files = emptyList(), downloads = emptyMap(), hasOlder = false, unread = emptySet(),
            voice = null, connected = false,
            connectionProblem = null, sending = false, loadingOlder = false, joiningVoice = false,
            hasNewer = false, loadingNewer = false, catchingUp = false, openedWindow = false,
            targetSequence = null, newerArrived = false, search = MessageSearchState()))
    }

    fun dismissError() = set(state.copy(error = null))

    fun dispose() {
        listener = null
        scope.cancel()
        transport.close()
    }
}

private fun cookieName(origin: String, staff: Boolean): String = when {
    staff && origin.startsWith("https://") -> "__Secure-better-auth.session_token"
    staff -> "better-auth.session_token"
    origin.startsWith("https://") -> "__Host-yapper_guest"
    else -> "yapper_guest"
}

private fun validCredential(value: String) =
    value.isNotEmpty() && value.length <= 4096 && value.all { it in '!'..'~' && it !in ";,\"\\" }
