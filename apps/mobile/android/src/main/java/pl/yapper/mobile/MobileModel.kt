package pl.yapper.mobile

import android.Manifest
import android.app.Application
import android.content.pm.PackageManager
import android.content.ContentResolver
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.viewModelScope
import com.twilio.audioswitch.AudioDevice
import com.twilio.audioswitch.AudioDeviceChangeListener
import io.livekit.android.LiveKit
import io.livekit.android.events.DisconnectReason
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.track.RemoteAudioTrack
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import yapper.Attachment
import yapper.Channel
import yapper.DeviceStore
import yapper.MAX_FILES
import yapper.MAX_FILE_BYTES
import yapper.Message
import yapper.MobileClient
import yapper.MobileState
import yapper.MicrophoneIntent
import yapper.VoiceGrant
import yapper.VoicePeer
import java.io.File
import java.security.KeyStore
import java.util.Locale
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private class Storage(context: Context) : DeviceStore {
    private val settings = context.getSharedPreferences("yapper-settings", Context.MODE_PRIVATE)
    private val secrets = context.getSharedPreferences("yapper-secrets", Context.MODE_PRIVATE)
    private val alias = "yapper-mobile-session-v1"

    private fun key(): SecretKey {
        val vault = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (vault.getKey(alias, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance("AES", "AndroidKeyStore").run {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build())
            generateKey()
        }
    }

    override fun readSecret(key: String): String? = runCatching {
        val encoded = secrets.getString(key, null) ?: return null
        val (iv, body) = encoded.split('.', limit = 2)
        Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, Base64.decode(iv, Base64.NO_WRAP)))
            updateAAD(key.encodeToByteArray())
            doFinal(Base64.decode(body, Base64.NO_WRAP)).decodeToString()
        }
    }.getOrNull()

    override fun saveSecret(key: String, value: String): Boolean = runCatching {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        cipher.updateAAD(key.encodeToByteArray())
        val iv = Base64.encodeToString(cipher.iv, Base64.NO_WRAP)
        val body = Base64.encodeToString(cipher.doFinal(value.encodeToByteArray()), Base64.NO_WRAP)
        secrets.edit().putString(key, "$iv.$body").commit()
    }.getOrDefault(false)

    override fun removeSecret(key: String) { secrets.edit().remove(key).apply() }
    override fun readSetting(key: String): String? = settings.getString(key, null)
    override fun saveSetting(key: String, value: String) { settings.edit().putString(key, value).apply() }
}

private const val VOLUMES = "voice-volumes"
private const val KEPT_VOLUMES = 200
private const val STABLE_CALL_MS = 10_000L
private const val DRAFT_OWNER = "draftOwner"
private const val DRAFT_CHANNEL = "draftChannel"
private const val DRAFT_BODY = "draftBody"

class MobileModel(app: Application, private val saved: SavedStateHandle) : AndroidViewModel(app) {
    private val store = Storage(app)
    val client = MobileClient(store, BuildConfig.DEBUG, app.cacheDir.path)
    var state by mutableStateOf(client.state)
        private set
    var locale by mutableStateOf(store.readSetting("locale") ?: Locale.getDefault().language.takeIf { it == "pl" } ?: "en")
        private set
    var localError by mutableStateOf<String?>(null)
    var microphoneOnJoin by mutableStateOf(store.readSetting("microphone-on-join") == "true")
        private set

    var denseChat by mutableStateOf(store.readSetting("denseChat") == "true")
        private set
    var neutralAvatars by mutableStateOf(store.readSetting("neutralAvatars") == "true")
        private set

    fun changeAppearance(dense: Boolean, neutral: Boolean) {
        denseChat = dense
        neutralAvatars = neutral
        store.saveSetting("denseChat", dense.toString())
        store.saveSetting("neutralAvatars", neutral.toString())
    }

    fun changeMicrophoneOnJoin(enabled: Boolean) {
        microphoneOnJoin = enabled
        store.saveSetting("microphone-on-join", enabled.toString())
    }
    /** The draft of the open channel. */
    val draftField = TextFieldState()
    val draft get() = draftField.text.toString()
    internal var searchOpen by mutableStateOf(false)
    internal var messageOverlayOpen by mutableStateOf(false)
    /** The last search navigation already scrolled to. It outlives a rotation, like the reading position. */
    internal var shownNavigation = 0L
    internal var staffPanel by mutableStateOf<StaffPanelState?>(null)
        private set
    internal var accountDialog by mutableStateOf<AccountDialog?>(null)
    internal var messageEdit by mutableStateOf<MessageEdit?>(null)
        private set
    internal var pollDraft by mutableStateOf<PollDraft?>(null)
        private set
    var audioDevices by mutableStateOf<List<AudioDevice>>(emptyList())
        private set
    var audioOutput by mutableStateOf<AudioDevice?>(null)
        private set
    /** Null while the system chooses the output. */
    var chosenOutput by mutableStateOf<AudioDevice?>(null)
        private set
    private var room: Room? = null
    private var grant: VoiceGrant? = null
    private var connection: Job? = null
    private var observer: Job? = null
    private var deafened = false
    private val mic = MicrophoneIntent()
    private var micCommand: Job? = null
    private var permissionTarget: Pair<String, Long>? = null
    private var audioListener: AudioDeviceChangeListener? = null
    /** The newest change is last. Only people who are not at full volume are listed. */
    private val volumes = store.readSetting(VOLUMES).orEmpty().lines().mapNotNull { line ->
        line.substringAfter('=', "").toFloatOrNull()?.let { line.substringBefore('=') to it }
    }.toMap(LinkedHashMap())

    private val connectivity = app.getSystemService(ConnectivityManager::class.java)
    private var network: Network? = null
    private val networkObserver = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            // Registering reports the current network too, and that one is not news.
            if (network == this@MobileModel.network) return
            this@MobileModel.network = network
            client.networkAvailable()
        }

        override fun onLost(network: Network) {
            if (network == this@MobileModel.network) this@MobileModel.network = null
        }
    }

    init {
        client.observe {
            val previous = state.membership?.participant
            val current = it.membership?.participant
            val personChanged = state.origin != it.origin || previous?.id != current?.id
            if (personChanged || previous?.role != current?.role) {
                closeStaffPanel()
                accountDialog = null
            }
            // A new role keeps the chat, so an unsent poll or edit stays open.
            val chatChanged = personChanged || state.channel?.id != it.channel?.id
            if (chatChanged) { searchOpen = false; closeMessageEdit(); closePollForm() }
            state = it
            if (chatChanged) {
                restoreDraft(it)
                showDraft()
            }
            if (it.connectionProblem != null && room != null) closeVoice(failed = false)
        }
        network = connectivity.activeNetwork
        connectivity.registerDefaultNetworkCallback(networkObserver, Handler(Looper.getMainLooper()))
        client.resume()
        viewModelScope.launch { snapshotFlow { draft }.collect(::keepChange) }
    }

    /** Android can end the process in the background. The draft on screen survives that. */
    private fun restoreDraft(current: MobileState) {
        if (current.membership == null) return
        val channel = saved.get<String>(DRAFT_CHANNEL) ?: return
        if (current.membership?.participant?.id != saved.get<String>(DRAFT_OWNER)) return
        val body = saved.get<String>(DRAFT_BODY).orEmpty()
        saved.remove<String>(DRAFT_CHANNEL)
        saved.remove<String>(DRAFT_BODY)
        if (client.draft(channel).isEmpty()) client.saveDraft(channel, body)
    }

    private fun showDraft() {
        val channel = state.channel?.id
        val body = channel?.let(client::draft).orEmpty()
        // Setting the same text again would move the cursor.
        if (body != draft) draftField.setTextAndPlaceCursorAtEnd(body)
        if (channel != null) keepDraft(channel)
    }

    private fun keepDraft(channel: String) {
        saved[DRAFT_OWNER] = state.membership?.participant?.id
        saved[DRAFT_CHANNEL] = channel
        saved[DRAFT_BODY] = draft
    }

    private fun keepChange(body: String) {
        val channel = state.channel?.id ?: return
        client.saveDraft(channel, body)
        keepDraft(channel)
    }

    fun sendDraft(sent: () -> Unit) {
        client.send(draft) {
            showDraft()
            sent()
        }
    }

    fun addFiles(sources: List<Uri>) {
        val channel = state.channel?.id ?: return
        val resolver = getApplication<Application>().contentResolver
        // Another app chooses these addresses. Only `content:` ones cannot point into the private files of Yapper.
        val readable = sources.filter { it.scheme == ContentResolver.SCHEME_CONTENT }
        viewModelScope.launch {
            val files = withContext(Dispatchers.IO) { readable.take(MAX_FILES + 1).map(resolver::describe) }
            if (state.channel?.id != channel) return@launch
            client.addFiles(files).forEachIndexed { index, key ->
                if (files[index].size <= MAX_FILE_BYTES) launch { copyFile(key, readable[index]) }
            }
        }
    }

    private suspend fun copyFile(key: String, source: Uri) {
        val resolver = getApplication<Application>().contentResolver
        val path = client.newLocalFile()
        if (withContext(Dispatchers.IO) { resolver.copyInto(File(path), source) }) client.provideFile(key, path)
        else client.failFile(key)
    }

    /** The person chooses a place for the file before it is downloaded. */
    internal var savedFile: Attachment? = null

    internal fun saveFile(target: Uri?) {
        val file = savedFile
        savedFile = null
        val resolver = getApplication<Application>().contentResolver
        if (target == null) return
        // Android can end the process while the person chooses a place.
        if (file == null) {
            viewModelScope.launch(Dispatchers.IO) { resolver.deleteDocument(target) }
            return
        }
        client.download(file) { path ->
            viewModelScope.launch {
                val saved = withContext(Dispatchers.IO) {
                    (path != null && resolver.copyFrom(File(path), target)).also { if (!it) resolver.deleteDocument(target) }
                }
                if (path != null) {
                    client.removeDownload(path)
                    if (!saved) client.reportError("fileNotSaved")
                }
            }
        }
    }

    internal fun openStaffPanel() { staffPanel = StaffPanelState() }

    internal fun closeStaffPanel() { staffPanel = null }

    internal fun openMessageEdit(message: Message) {
        client.dismissError()
        messageEdit = MessageEdit(message)
    }

    internal fun closeMessageEdit() { messageEdit = null }

    internal fun openPollForm() {
        client.dismissError()
        pollDraft = state.channel?.let { PollDraft(it.id) }
    }

    internal fun closePollForm() { pollDraft = null }

    fun changeLanguage() {
        locale = if (locale == "pl") "en" else "pl"
        store.saveSetting("locale", locale)
    }

    fun joinVoice(channel: Channel) {
        if (state.joiningVoice || state.voice?.channel?.id == channel.id) return
        leaveVoice()
        client.requestVoice(channel) { startVoice(it, recovery = false) }
    }

    private fun startVoice(next: VoiceGrant, recovery: Boolean) {
        val session = LiveKit.create(getApplication<Application>())
        room = session
        grant = next
        if (!recovery) deafened = false
        val listener: AudioDeviceChangeListener = { devices, selected ->
            viewModelScope.launch {
                if (room === session) {
                    audioDevices = devices
                    audioOutput = selected
                    // A disconnected device gives the choice back to the system.
                    if (chosenOutput !in devices) chosenOutput = null
                }
            }
        }
        audioListener = listener
        session.audioSwitchHandler?.registerAudioDeviceChangeListener(listener)
        var wasConnected = false
        var stable = false
        var connectedAt: Long? = null
        // Time spent reconnecting does not count towards a stable call.
        fun endConnectedPeriod() {
            connectedAt?.let { if (SystemClock.elapsedRealtime() - it >= STABLE_CALL_MS) stable = true }
            connectedAt = null
        }
        observer = viewModelScope.launch {
            session.events.collect { event ->
                if (room !== session) return@collect
                when (event) {
                    is RoomEvent.Disconnected -> {
                        val recoverable = event.reason in setOf(
                            DisconnectReason.SERVER_SHUTDOWN, DisconnectReason.STATE_MISMATCH,
                            DisconnectReason.SIGNAL_CLOSE, DisconnectReason.CONNECTION_TIMEOUT,
                            DisconnectReason.MEDIA_FAILURE,
                        )
                        // A room that drops again right after its recovery is not worth another attempt.
                        endConnectedPeriod()
                        val resume = recoverable && wasConnected && (!recovery || stable)
                        closeVoice(failed = true, willRecover = resume)
                        if (resume) client.recoverVoice(next.identity) { startVoice(it, recovery = true) }
                    }
                    is RoomEvent.Reconnected -> {
                        connectedAt = SystemClock.elapsedRealtime()
                        updateVoice(session, next)
                        val mayPublish = session.localParticipant.permissions?.canPublish != false
                        if (mic.resume(SystemClock.elapsedRealtime()) && mayPublish && canUseMicrophone()) setMicrophone(true)
                    }
                    is RoomEvent.Reconnecting -> {
                        endConnectedPeriod()
                        mic.interrupt(SystemClock.elapsedRealtime(), session.localParticipant.isMicrophoneEnabled)
                        updateVoice(session, next)
                        applyMicrophone()
                    }
                    is RoomEvent.TrackSubscribed -> {
                        applyParticipantVolume(session, event.participant.identity?.value?.substringBefore(':'))
                        updateVoice(session, next)
                    }
                    else -> updateVoice(session, next)
                }
            }
        }
        connection = viewModelScope.launch {
            try {
                session.connect(next.url, next.token)
                wasConnected = true
                connectedAt = SystemClock.elapsedRealtime()
                if (room === session) {
                    updateVoice(session, next)
                    if (!recovery && microphoneOnJoin && canUseMicrophone() &&
                        getApplication<Application>().checkSelfPermission(Manifest.permission.RECORD_AUDIO) ==
                        PackageManager.PERMISSION_GRANTED
                    ) setMicrophone(true)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                if (room === session) closeVoice(failed = true)
            }
        }
    }

    private fun canUseMicrophone(): Boolean =
        state.voice?.connected == true && grant?.canPublish == true && !deafened

    fun prepareMicrophonePermission(): Boolean {
        val identity = grant?.identity ?: return false
        if (!canUseMicrophone() || permissionTarget != null) return false
        permissionTarget = identity to mic.revision
        return true
    }

    fun microphonePermissionResult(granted: Boolean) {
        val target = permissionTarget ?: return
        permissionTarget = null
        if (target.first != grant?.identity || target.second != mic.revision || !canUseMicrophone()) return
        if (granted) setMicrophone(true) else localError = "microphone_denied"
    }

    fun toggleMic() {
        if (canUseMicrophone()) setMicrophone(!mic.enabled)
    }

    private fun setMicrophone(enabled: Boolean) {
        if (room == null) return
        mic.update(enabled)
        applyMicrophone()
    }

    private fun applyMicrophone() {
        val session = room ?: return
        val currentGrant = grant ?: return
        if (micCommand?.isActive == true) return
        micCommand = viewModelScope.launch {
            while (room === session) {
                val revision = mic.revision
                val target = mic.enabled && canUseMicrophone()
                try {
                    val applied = session.localParticipant.setMicrophoneEnabled(target)
                    check(!target || applied)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    if (room === session && !target && session.localParticipant.isMicrophoneEnabled) {
                        closeVoice(failed = true)
                        break
                    }
                    if (room === session && revision == mic.revision) {
                        mic.update(false)
                        localError = "voice_error"
                        updateVoice(session, currentGrant)
                        break
                    }
                }
                if (room === session) updateVoice(session, currentGrant)
                if (revision == mic.revision) break
            }
        }
    }

    fun toggleDeafen() {
        val session = room ?: return
        val currentGrant = grant ?: return
        deafened = !deafened
        if (deafened) setMicrophone(false)
        applyParticipantVolume(session, null)
        updateVoice(session, currentGrant)
    }

    fun selectAudio(device: AudioDevice?) {
        try {
            room?.audioSwitchHandler?.selectDevice(device)
            chosenOutput = device
        } catch (_: Exception) {
            localError = "audio_device_error"
        }
    }

    fun volume(id: String): Float = volumes[id] ?: 1f

    fun changeVolume(id: String, level: Float) {
        volumes.remove(id)
        if (level != 1f) volumes[id] = level
        if (volumes.size > KEPT_VOLUMES) volumes.remove(volumes.keys.first())
        store.saveSetting(VOLUMES, volumes.entries.joinToString("\n") { "${it.key}=${it.value}" })
        room?.let { applyParticipantVolume(it, id) }
    }

    private fun applyParticipantVolume(session: Room, target: String?) {
        session.remoteParticipants.values.forEach { participant ->
            val id = participant.identity?.value?.substringBefore(':') ?: return@forEach
            if (target != null && id != target) return@forEach
            val level = if (deafened) 0.0 else volume(id).toDouble()
            participant.audioTrackPublications.forEach { (_, track) ->
                (track as? RemoteAudioTrack)?.setVolume(level)
            }
        }
    }

    private fun updateVoice(session: Room, currentGrant: VoiceGrant) {
        val speaking = session.activeSpeakers.mapNotNull { it.identity?.value }.toSet()
        val remote = session.remoteParticipants.values.mapNotNull { participant ->
            val identity = participant.identity?.value ?: return@mapNotNull null
            val id = identity.substringBefore(':')
            VoicePeer(id, participant.name ?: id, identity in speaking, microphoneMuted = !participant.isMicrophoneEnabled, mediaIdentity = identity)
        }.sortedBy { it.name }
        val me = state.membership?.participant
        val peers = if (me == null || session.state != Room.State.CONNECTED) remote else
            listOf(VoicePeer(me.id, me.nickname, currentGrant.identity in speaking, local = true, microphoneMuted = !session.localParticipant.isMicrophoneEnabled)) + remote
        client.voiceUpdate(currentGrant.identity, session.state == Room.State.CONNECTED,
            session.localParticipant.isMicrophoneEnabled, deafened, peers)
    }

    fun leaveVoice() {
        closeVoice(failed = false)
        client.cancelVoice()
    }

    private fun closeVoice(failed: Boolean, willRecover: Boolean = false) {
        val session = room ?: return
        val identity = grant?.identity
        room = null
        grant = null
        observer?.cancel()
        observer = null
        connection?.cancel()
        connection = null
        mic.update(false)
        micCommand?.cancel()
        micCommand = null
        audioListener?.let { session.audioSwitchHandler?.unregisterAudioDeviceChangeListener(it) }
        audioListener = null
        audioDevices = emptyList()
        audioOutput = null
        chosenOutput = null
        session.disconnect()
        session.release()
        if (!willRecover) deafened = false
        if (identity != null && !willRecover) client.voiceEnded(identity, failed)
    }

    override fun onCleared() {
        connectivity.unregisterNetworkCallback(networkObserver)
        leaveVoice()
        client.dispose()
    }
}

internal class MessageEdit(val message: Message) {
    var body by mutableStateOf(message.body)
}
