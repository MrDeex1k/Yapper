package pl.yapper.mobile

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import kotlinx.coroutines.launch
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.focusable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import kotlinx.coroutines.delay
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.content.contentReceiver
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.keepScreenOn
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModelProvider
import com.twilio.audioswitch.AudioDevice
import yapper.Attachment
import yapper.Channel
import yapper.Membership
import yapper.Message
import yapper.MobileState
import yapper.canSaveEdit
import yapper.canSend
import yapper.messageLength
import yapper.mobileText
import yapper.voiceStaffActions
import yapper.StaffPage
import java.time.Instant
import java.time.ZoneId
import java.time.chrono.IsoChronology
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeFormatterBuilder
import java.time.format.FormatStyle
import java.util.Locale

internal val Background = Color(0xFF1B1B1E)
internal val Navigation = Color(0xFF111113)
internal val Panel = Color(0xFF222225)
internal val Selected = Color(0xFF2D2D32)
internal val Line = Color(0xFF343438)
internal val ControlLine = Color(0xFF5D5D65)
internal val Foreground = Color(0xFFF1F1F3)
internal val Muted = Color(0xFFA6A6AE)
internal val Accent = Color(0xFFAC89FC)
private val AvatarColors = listOf(Color(0xFF394356), Color(0xFF31504B), Color(0xFF574139), Color(0xFF513E50))
internal val Danger = Color(0xFFFFB4B9)
internal val LocalCopy = compositionLocalOf { "en" }

@Composable internal fun copy(key: String) = mobileText(LocalCopy.current, key)

class MainActivity : ComponentActivity() {
    private val model by lazy { ViewModelProvider(this)[MobileModel::class.java] }

    override fun onStart() {
        super.onStart()
        model.client.foregrounded()
    }

    override fun onStop() {
        model.client.backgrounded()
        super.onStop()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val bars = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(
                primary = Accent, onPrimary = Navigation, surface = Background,
                onSurface = Foreground, onSurfaceVariant = Muted, outline = ControlLine,
                surfaceVariant = Panel, error = Danger,
            )) {
                CompositionLocalProvider(LocalCopy provides model.locale) {
                    Surface(color = Background, modifier = Modifier.fillMaxSize()) {
                        Box(Modifier.windowInsetsPadding(WindowInsets.safeDrawing).imePadding()) {
                            if (model.state.screen == "chat") Workspace(model) else Entry(model)
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun Glyph(resource: Int, modifier: Modifier = Modifier, color: Color = Muted, label: String? = null, size: Int = 20) {
    Icon(painterResource(resource), label, tint = color, modifier = modifier.size(size.dp))
}

@Composable
internal fun Field(label: String, value: String, change: (String) -> Unit,
    modifier: Modifier = Modifier, password: Boolean = false, keyboard: KeyboardType = KeyboardType.Text) {
    OutlinedTextField(
        value = value, onValueChange = change, label = { Text(label) }, singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = if (password) KeyboardType.Password else keyboard),
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
        shape = RoundedCornerShape(8.dp), modifier = modifier.fillMaxWidth(),
        colors = OutlinedTextFieldDefaults.colors(
            unfocusedContainerColor = Navigation, focusedContainerColor = Navigation,
            unfocusedBorderColor = ControlLine, focusedBorderColor = Accent,
        ),
    )
}

@Composable
internal fun Primary(label: String, enabled: Boolean = true, action: () -> Unit) {
    Button(onClick = action, enabled = enabled, shape = RoundedCornerShape(8.dp),
        colors = ButtonDefaults.buttonColors(containerColor = Foreground, contentColor = Navigation),
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
        Text(label, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun Mark() {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        Image(painterResource(R.drawable.yapper_brand), null, Modifier.size(34.dp).clip(RoundedCornerShape(8.dp)))
        Text("Yapper", color = Foreground, fontSize = 20.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun Language(model: MobileModel) {
    TextButton(onClick = model::changeLanguage, modifier = Modifier.heightIn(min = 48.dp)) {
        Text(model.locale.uppercase(), color = Muted)
    }
}

@Composable
private fun Entry(model: MobileModel) {
    val state = model.state
    var address by rememberSaveable { mutableStateOf("") }
    var nickname by rememberSaveable(state.origin) { mutableStateOf("") }
    var invitation by remember(state.origin) { mutableStateOf("") }
    var username by rememberSaveable(state.origin) { mutableStateOf("") }
    var password by remember(state.origin) { mutableStateOf("") }
    var staff by rememberSaveable(state.origin) { mutableStateOf(false) }
    val installation = state.installation
    BackHandler(enabled = installation != null && !state.busy) { model.client.switchServer() }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 540.dp).fillMaxWidth().fillMaxHeight()
            .verticalScroll(rememberScrollState()).padding(horizontal = 22.dp)) {
            Row(Modifier.fillMaxWidth().heightIn(min = 62.dp), verticalAlignment = Alignment.CenterVertically) {
                Mark()
                Spacer(Modifier.weight(1f))
                Language(model)
            }
            HorizontalDivider(color = Line)
            Spacer(Modifier.height(32.dp))
            Text(copy(if (installation == null) "chooseServer" else if (staff) "staffSignIn" else "join"),
                fontSize = 29.sp, lineHeight = 34.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(8.dp))
            if (installation == null) {
                Text(copy("serverAddressHint"), color = Muted, fontSize = 14.sp)
                Spacer(Modifier.height(18.dp))
                if (state.savedServers.isNotEmpty()) {
                    Text(copy("savedServers"), color = Muted, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.height(5.dp))
                    state.savedServers.forEach { server ->
                        Surface(shape = RoundedCornerShape(9.dp), color = Panel,
                            border = androidx.compose.foundation.BorderStroke(1.dp, Line),
                            onClick = { model.client.connect(server.origin) }, enabled = !state.busy,
                            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                Glyph(R.drawable.yapper_server, color = Accent)
                                Column(Modifier.weight(1f)) {
                                    Text(server.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(server.origin, color = Muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                                Glyph(R.drawable.yapper_arrow_right, color = Accent)
                            }
                        }
                    }
                    Spacer(Modifier.height(14.dp))
                }
                Field(copy("serverAddress"), address, { address = it }, keyboard = KeyboardType.Uri)
                Spacer(Modifier.height(12.dp))
                Primary(copy("connectServer"), address.isNotBlank() && !state.busy) { model.client.connect(address) }
            } else {
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(9.dp)).background(Panel).padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Glyph(R.drawable.yapper_server, color = Accent)
                    Column(Modifier.weight(1f)) {
                        Text(copy("currentServer"), color = Muted, fontSize = 12.sp)
                        Text(installation.name, fontWeight = FontWeight.SemiBold)
                        Text(state.origin, color = Muted, fontSize = 12.sp)
                    }
                }
                Spacer(Modifier.height(12.dp))
                if (staff) {
                    Field(copy("username"), username, { username = it })
                    Field(copy("password"), password, { password = it }, password = true)
                } else {
                    Field(copy("nickname"), nickname, { nickname = it.take(32) })
                    if (!installation.openAdmission) Field(copy("invitation"), invitation, { invitation = it.take(128) })
                }
                Spacer(Modifier.height(12.dp))
                Primary(copy(if (staff) "signIn" else "joinAction"), !state.busy &&
                    if (staff) username.isNotBlank() && password.isNotBlank() else
                        nickname.isNotBlank() && (installation.openAdmission || invitation.isNotBlank())) {
                    if (staff) model.client.signIn(username, password) else model.client.join(nickname, invitation)
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    TextButton(onClick = model.client::switchServer, enabled = !state.busy) { Text(copy("back")) }
                    TextButton(onClick = { staff = !staff }, enabled = !state.busy) {
                        Text(copy(if (staff) "joinAction" else "staffSignIn"))
                    }
                }
            }
            state.error?.let { Text(copy(it), color = Danger, modifier = Modifier.padding(top = 12.dp)) }
            if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 12.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Workspace(model: MobileModel) {
    val state = model.state
    val member = state.membership ?: return
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    var audioPanel by rememberSaveable { mutableStateOf(false) }
    var voiceStaffTarget by remember { mutableStateOf<VoiceStaffTarget?>(null) }
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val microphonePermission = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(), model::microphonePermissionResult,
    )
    // The app has no background audio, so a locked screen would end the call.
    BoxWithConstraints(Modifier.fillMaxSize().then(if (state.voice != null) Modifier.keepScreenOn() else Modifier)) {
        val expanded = maxWidth >= 760.dp
        val sidebarWidth = (maxWidth * 0.24f).coerceIn(240.dp, 320.dp)
        LaunchedEffect(expanded) { if (expanded) drawer.close() }
        BackHandler(enabled = !expanded && drawer.isOpen) { scope.launch { drawer.close() } }
        ModalNavigationDrawer(
            drawerState = drawer,
            gesturesEnabled = !expanded,
            drawerContent = {
                if (!expanded) ModalDrawerSheet(
                    modifier = Modifier.width(minOf(350.dp, maxWidth * 0.88f)),
                    drawerContainerColor = Navigation,
                    windowInsets = WindowInsets(0, 0, 0, 0),
                ) {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(copy("channels"), Modifier.weight(1f), fontWeight = FontWeight.Bold)
                        TextButton(onClick = { scope.launch { drawer.close() } }) { Text(copy("close")) }
                    }
                    WorkspaceChannels(model, member, Modifier.fillMaxSize(),
                        openStaffPanel = model::openStaffPanel, onChannelSelected = { scope.launch { drawer.close() } })
                }
            },
        ) {
            Row(Modifier.fillMaxSize()) {
                if (expanded) {
                    WorkspaceChannels(model, member, Modifier.width(sidebarWidth).fillMaxHeight(),
                        openStaffPanel = model::openStaffPanel, onChannelSelected = { focus.clearFocus() })
                    VerticalDivider(color = Line)
                }
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) { WorkspaceHeader(state, expanded) { focus.clearFocus(); scope.launch { drawer.open() } } }
                        IconButton(onClick = { focus.clearFocus(); model.searchOpen = true }, enabled =
                            state.channel != null && !drawer.isOpen && !audioPanel && voiceStaffTarget == null &&
                            model.staffPanel == null && model.accountDialog == null && model.messageEdit == null && !model.messageOverlayOpen) {
                            Glyph(R.drawable.yapper_search, label = copy("searchMessages"))
                        }
                    }
                    val connectionProblem = state.connectionProblem
                    if (connectionProblem != null) {
                        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(copy(connectionProblem), Modifier.weight(1f), color = Danger, fontSize = 12.sp)
                            TextButton(onClick = model.client::reconnect, enabled = !state.busy) { Text(copy("reconnect")) }
                        }
                    } else if (!state.connected) {
                        Text(copy("connecting"), color = Muted, fontSize = 12.sp,
                            modifier = Modifier.padding(start = 16.dp, bottom = 5.dp))
                    }
                    HorizontalDivider(color = Line)
                    Chat(model, Modifier.weight(1f))
                    state.voice?.let { voice ->
                        HorizontalDivider(color = Line)
                        Row(Modifier.fillMaxWidth().background(Navigation).padding(horizontal = 12.dp, vertical = 3.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(voice.channel.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(copy(when {
                                    !voice.connected -> "connecting"
                                    voice.deafened -> "soundOff"
                                    !voice.canPublish -> "listeningOnly"
                                    voice.microphone -> "micActive"
                                    else -> "micMuted"
                                }), color = Muted, fontSize = 12.sp)
                            }
                            IconButton(enabled = voice.connected && voice.canPublish && !voice.deafened, onClick = {
                                if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                                    model.toggleMic()
                                } else if (model.prepareMicrophonePermission()) {
                                    microphonePermission.launch(Manifest.permission.RECORD_AUDIO)
                                }
                            }) { Glyph(if (voice.microphone) R.drawable.yapper_mic else R.drawable.yapper_mic_off,
                                color = if (voice.microphone) Accent else Foreground, label = copy(if (voice.microphone) "micOn" else "micOff")) }
                            IconButton(onClick = model::toggleDeafen) { Glyph(R.drawable.yapper_headphones,
                                color = if (voice.deafened) Accent else Muted, label = copy(if (voice.deafened) "undeafen" else "deafen")) }
                            IconButton(onClick = { audioPanel = true }) { Glyph(R.drawable.yapper_sliders_horizontal, label = copy("audioSettings")) }
                            IconButton(onClick = model::leaveVoice) { Glyph(R.drawable.yapper_phone_off, color = Danger, label = copy("leaveVoice")) }
                        }
                    }
                }
            }
        }
    }
    model.staffPanel?.let { panel ->
        ModalBottomSheet(onDismissRequest = model::closeStaffPanel, containerColor = Background) {
            StaffSettings(model, panel)
        }
    }
    model.accountDialog?.let { AccountSettings(model, it) }
    val audio = state.voice
    if (audioPanel && audio != null) ModalBottomSheet(onDismissRequest = { audioPanel = false }, containerColor = Background) {
        Column(Modifier.heightIn(max = 460.dp).verticalScroll(rememberScrollState()).padding(18.dp)) {
            Text(copy("audioSettings"), fontSize = 19.sp, fontWeight = FontWeight.Bold)
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(
                value = model.microphoneOnJoin,
                role = Role.Checkbox,
                onValueChange = model::changeMicrophoneOnJoin,
            ), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Checkbox(checked = model.microphoneOnJoin, onCheckedChange = null)
                Text(copy("microphoneOnJoin"))
            }
            if (model.audioDevices.isNotEmpty()) {
                Text(copy("outputDevice"), color = Muted, modifier = Modifier.padding(top = 8.dp))
                (listOf(null) + model.audioDevices).forEach { device ->
                    val label = when (device) {
                        null -> copy("automatic")
                        is AudioDevice.Speakerphone -> copy("speaker")
                        is AudioDevice.Earpiece -> copy("earpiece")
                        is AudioDevice.WiredHeadset -> copy("wiredHeadset")
                        else -> device.name
                    }
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable { model.selectAudio(device) },
                        verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(selected = device == model.chosenOutput, onClick = null)
                        Text(label, Modifier.padding(start = 10.dp))
                    }
                }
            }
            Text(copy("participants"), fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 10.dp))
            audio.peers.forEach { peer ->
                val label = when {
                    peer.microphoneMuted -> copy("micMuted")
                    peer.speaking -> copy("speaking")
                    else -> ""
                }
                val color = when {
                    peer.microphoneMuted -> Danger
                    peer.speaking -> Color(0xFF64DBA0)
                    else -> Muted
                }
                Row(Modifier.semantics(mergeDescendants = true) {
                    if (label.isNotEmpty()) stateDescription = label
                }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.size(7.dp).background(color, CircleShape))
                    Text(if (peer.local) "${peer.name} · ${copy("you")}" else peer.name, Modifier.weight(1f))
                    if (!peer.local && peer.mediaIdentity.isNotEmpty() && state.membership?.participant?.role in setOf("owner", "moderator")) {
                        val actionsLabel = "${copy("participantActions")} · ${peer.name}"
                        IconButton(enabled = !state.busy, onClick = {
                            voiceStaffTarget = VoiceStaffTarget(audio.channel.id, peer.mediaIdentity, peer.name)
                        }) { Glyph(R.drawable.yapper_ellipsis_vertical, label = actionsLabel) }
                    }
                }
                if (!peer.local) {
                    var level by remember(peer.id) { mutableFloatStateOf(model.volume(peer.id)) }
                    val volumeLabel = "${copy("volume")} · ${peer.name}"
                    Slider(value = level, onValueChange = { level = it; model.changeVolume(peer.id, it) },
                        modifier = Modifier.padding(bottom = 6.dp).semantics { contentDescription = volumeLabel })
                }
            }
            if (audio.peers.isEmpty()) Text(copy("noResults"), color = Muted, modifier = Modifier.padding(vertical = 12.dp))
        }
    }
    if (model.searchOpen) MessageSearch(model)
    voiceStaffTarget?.let { target ->
        VoiceStaffActions(model, target, onDismiss = { voiceStaffTarget = null })
    }
}

@Composable
private fun WorkspaceHeader(state: MobileState, expanded: Boolean, toggleDrawer: () -> Unit) {
    val navigationAction = if (expanded) Modifier else Modifier.clickable(onClick = toggleDrawer)
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).then(navigationAction).padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        if (!expanded) Glyph(R.drawable.yapper_panel_left, label = copy("channels"))
        if (state.channel != null) Glyph(R.drawable.yapper_hash, size = 17)
        Text(state.channel?.name ?: copy("channels"), Modifier.weight(1f),
            fontSize = 16.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        val status = state.connectionProblem ?: if (state.connected) "connected" else "connecting"
        val statusLabel = copy(status)
        val statusColor = when {
            state.connectionProblem != null -> Danger
            state.connected -> Color(0xFF64DBA0)
            else -> Color(0xFFE1B67B)
        }
        Box(Modifier.size(7.dp).background(statusColor, CircleShape)
            .semantics { contentDescription = statusLabel })
    }
}

@Composable
private fun WorkspaceChannels(
    model: MobileModel,
    member: Membership,
    modifier: Modifier,
    openStaffPanel: () -> Unit,
    onChannelSelected: () -> Unit,
) {
    val state = model.state
    var options by remember { mutableStateOf(false) }
    val connectionAllowed = state.connectionProblem == null
    LazyColumn(modifier.background(Navigation)) {
        item(key = "server") {
            Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(state.installation?.name.orEmpty(), fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(member.participant.nickname, fontSize = 12.sp, color = Muted)
                }
                Language(model)
                Box {
                    IconButton(onClick = { options = true }) {
                        Glyph(R.drawable.yapper_sliders_horizontal, label = copy("preferences"))
                    }
                    DropdownMenu(expanded = options, onDismissRequest = { options = false }) {
                        DropdownMenuItem(text = { Text(copy("denseChat")) },
                            trailingIcon = { Checkbox(checked = model.denseChat, onCheckedChange = null) },
                            onClick = { model.changeAppearance(!model.denseChat, model.neutralAvatars) })
                        DropdownMenuItem(text = { Text(copy("neutralAvatars")) },
                            trailingIcon = { Checkbox(checked = model.neutralAvatars, onCheckedChange = null) },
                            onClick = { model.changeAppearance(model.denseChat, !model.neutralAvatars) })
                        DropdownMenuItem(text = { Text(copy("resetAppearance")) },
                            enabled = model.denseChat || model.neutralAvatars, onClick = { model.changeAppearance(false, false) })
                        HorizontalDivider(color = Line)
                        if (member.participant.role in setOf("owner", "moderator")) {
                            DropdownMenuItem(text = { Text(copy("admissionSettings")) }, onClick = { options = false; openStaffPanel() })
                        }
                        DropdownMenuItem(text = { Text(copy("changeServer")) }, onClick = {
                            options = false; model.leaveVoice(); model.client.switchServer()
                        })
                        if (member.account) {
                            DropdownMenuItem(text = { Text(copy("changePassword")) }, onClick = {
                                options = false; model.accountDialog = AccountDialog.Password()
                            })
                            DropdownMenuItem(text = { Text(copy("signOut")) }, onClick = {
                                options = false; model.leaveVoice(); model.client.signOut()
                            })
                            DropdownMenuItem(text = { Text(copy("signOutEverywhere")) }, onClick = {
                                options = false; model.accountDialog = AccountDialog.SignOutEverywhere
                            })
                        }
                    }
                }
            }
        }
        for (group in member.channelGroups) {
            if (group.category.name.isNotEmpty()) item(key = "category:${group.category.id}") {
                Text(group.category.name, Modifier.padding(start = 14.dp, top = 8.dp), color = Muted)
            }
            for ((kind, channels) in listOf("text" to group.text, "voice" to group.voice)) {
                if (channels.isEmpty()) continue
                item(key = "heading:${group.category.id}:$kind") {
                    Text(copy(if (kind == "text") "textChannels" else "voiceChannels"),
                        Modifier.padding(start = 14.dp, top = 6.dp), fontSize = 12.sp, color = Muted)
                }
                items(channels, key = { "channel:${it.id}" }) { channel ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) {
                            ChannelRow(channel, state.channel?.id == channel.id || state.voice?.channel?.id == channel.id,
                                unread = channel.id in state.unread,
                                enabled = connectionAllowed && (kind == "text" || !state.joiningVoice)) {
                                if (kind == "text") model.client.select(channel) else model.joinVoice(channel)
                                onChannelSelected()
                            }
                        }
                        if (member.participant.role in setOf("owner", "moderator")) {
                            val channelActionsLabel = "${copy("channelActions")} · ${channel.name}"
                            IconButton(enabled = connectionAllowed && !state.busy, onClick = {
                                model.openStaffPanel()
                                model.staffPanel?.channel = channel
                            }) { Glyph(R.drawable.yapper_ellipsis_vertical, label = channelActionsLabel) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChannelRow(channel: Channel, selected: Boolean, unread: Boolean, enabled: Boolean, choose: () -> Unit) {
    val unreadLabel = copy("unreadMessages")
    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 1.dp).clip(RoundedCornerShape(7.dp))
        .background(if (selected) Selected else Navigation).clickable(enabled = enabled, role = Role.Button, onClick = choose)
        .semantics {
            this.selected = selected
            if (unread) stateDescription = unreadLabel
        }.heightIn(min = 44.dp)
        .padding(horizontal = 9.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Glyph(if (channel.kind == "text") R.drawable.yapper_hash else R.drawable.yapper_volume_2,
            color = if (selected) Accent else Muted, size = 16)
        Text(channel.name, Modifier.weight(1f), color = if (selected || unread) Foreground else Muted,
            fontWeight = if (unread) FontWeight.SemiBold else null, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (unread) Box(Modifier.size(8.dp).clip(CircleShape).background(Accent))
        if (channel.archived) Text(copy("archived"), fontSize = 11.sp, color = Muted)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Chat(model: MobileModel, modifier: Modifier) {
    val state = model.state
    val channel = state.channel
    val me = state.membership?.participant
    val list = key(channel?.id) { rememberLazyListState() }
    val draft = model.draft
    var delete by remember(channel?.id) { mutableStateOf<Message?>(null) }
    var reacting by rememberSaveable(channel?.id) { mutableStateOf<String?>(null) }
    var votes by rememberSaveable(channel?.id) { mutableStateOf<String?>(null) }
    var closing by remember(channel?.id) { mutableStateOf<Message?>(null) }
    val pollDraft = model.pollDraft?.takeIf { it.channelId == channel?.id }
    val messages = state.messages
    var previousLatest by remember(list) { mutableLongStateOf(0L) }
    SideEffect {
        val latest = messages?.lastOrNull()?.sequence ?: 0L
        if (state.targetSequence == null && !state.hasNewer && previousLatest > 0 && latest > previousLatest && !list.canScrollBackward) {
            // Override key anchoring only when the reader was already at the newest end.
            list.requestScrollToItem(0)
        }
        previousLatest = latest
    }
    val target = state.targetSequence
    var highlighted by remember(state.navigation) { mutableStateOf(target.takeIf { model.shownNavigation != state.navigation }) }
    val targetFocus = remember(state.navigation) { FocusRequester() }
    val missing = target != null && messages != null && messages.none { it.sequence == target }
    // The missing notice belongs to its sequence, between the returned neighbours.
    val rows = remember(messages, target) {
        messages.orEmpty().asReversed().map<Message, Message?> { it }.toMutableList().apply {
            if (missing) add(indexOfFirst { it != null && it.sequence < target }.let { if (it < 0) size else it }, null)
        }
    }
    LaunchedEffect(state.navigation, messages != null) {
        // A rotation or another channel must not repeat a scroll that already happened.
        if (messages == null || model.shownNavigation == state.navigation) return@LaunchedEffect
        model.shownNavigation = state.navigation
        if (target != null) {
            val index = rows.indexOfFirst { it?.sequence == target || it == null }
            if (index >= 0) {
                if (list.layoutInfo.viewportSize.height == 0) withFrameNanos { }
                // Leave room for the messages after it, which are below in a reversed list.
                list.scrollToItem(index, -list.layoutInfo.viewportSize.height / 3)
                // Wait for the selected lazy row to be placed before requesting focus.
                withFrameNanos { }
                try { targetFocus.requestFocus() } catch (_: IllegalStateException) { /* The row may have left the screen. */ }
            }
            delay(1800)
            highlighted = null
        } else list.scrollToItem(0)
    }
    val actionsAllowed = !state.busy && state.connectionProblem == null
    val context = LocalContext.current
    val times = remember(model.locale) {
        DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)
            .withLocale(Locale.forLanguageTag(model.locale)).withZone(ZoneId.systemDefault())
    }
    val shortTimes = remember(model.locale) {
        val pattern = DateTimeFormatterBuilder.getLocalizedDateTimePattern(
            null, FormatStyle.SHORT, IsoChronology.INSTANCE, Locale.forLanguageTag(model.locale),
        )
        DateTimeFormatter.ofPattern(if ('H' in pattern) "HH:mm" else "h:mm")
            .withLocale(Locale.forLanguageTag(model.locale)).withZone(ZoneId.systemDefault())
    }
    val days = remember(model.locale) {
        DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL)
            .withLocale(Locale.forLanguageTag(model.locale)).withZone(ZoneId.systemDefault())
    }
    // A new oldest message starts this again, but a failed request does not, so it cannot repeat in a loop.
    LaunchedEffect(list, messages?.firstOrNull()?.id, state.hasOlder) {
        if (state.hasOlder) snapshotFlow {
            val layout = list.layoutInfo
            list.canScrollBackward && (layout.visibleItemsInfo.lastOrNull()?.index ?: 0) >= layout.totalItemsCount - 5
        }.collect { nearOldest -> if (nearOldest) model.client.loadOlder() }
    }
    LaunchedEffect(list, state.hasNewer, state.loadingNewer) {
        if (state.hasNewer && !state.loadingNewer) snapshotFlow {
            !list.canScrollBackward && list.isScrollInProgress
        }.collect { atNewest -> if (atNewest) model.client.loadNewer() }
    }
    val haptics = LocalHapticFeedback.current
    val actionsLabel = copy("actions")
    val copyLabel = copy("copyMessage")
    val copiedLabel = copy("messageCopied")
    fun copyMessage(message: Message) {
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(copyLabel, message.body))
        // Newer versions of Android confirm a copy themselves.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) Toast.makeText(context, copiedLabel, Toast.LENGTH_SHORT).show()
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments(), model::addFiles)
    val saver = rememberLauncherForActivityResult(SaveFile(), model::saveFile)
    fun save(file: Attachment) {
        model.savedFile = file
        saver.launch(file)
    }
    var enlarged by rememberSaveable(channel?.id) { mutableStateOf<String?>(null) }
    val shownFile = enlarged?.let { id -> messages.orEmpty().firstNotNullOfOrNull { message -> message.attachments.find { it.id == id } } }
    val reactionMessage = reacting?.let { id -> messages?.find { it.id == id } }
    val shownPoll = votes?.let { id -> messages?.find { it.id == id }?.poll?.takeIf { it.votes > 0 } }
    val closingMessage = closing?.let { target ->
        if (channel?.archived == true) null
        else messages?.find { it.id == target.id && it.poll?.closedAt == null }
    }
    // A remote deletion, close, or archive removes the sheet without invoking its dismiss callback.
    SideEffect {
        if (messages != null) {
            if (shownFile == null) enlarged = null
            if (reactionMessage == null) reacting = null
            if (shownPoll == null) votes = null
            if (closingMessage == null) closing = null
        }
        model.messageOverlayOpen = delete != null || reactionMessage != null || shownFile != null ||
            shownPoll != null || closingMessage != null || pollDraft != null
    }
    DisposableEffect(model) { onDispose { model.messageOverlayOpen = false } }
    val received = remember(model) { FileReceiver(model::addFiles) }
    val maySend = canSend(draft, state.files) && !state.sending && state.connectionProblem == null
    fun send() = model.sendDraft { list.requestScrollToItem(0) }
    Column(modifier.fillMaxWidth()) {
        if (state.openedWindow || target != null) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = model.client::backToNewest, modifier = Modifier.weight(1f).heightIn(min = 48.dp)) {
                Text(copy("backToNewest") + if (state.newerArrived) " •" else "")
            }
            if (state.hasNewer) TextButton(onClick = model.client::loadNewer, enabled = !state.loadingNewer,
                modifier = Modifier.weight(1f).heightIn(min = 48.dp)) { Text(copy("loadNewer")) }
        }
        if (channel == null || messages == null || messages.isEmpty() && !state.hasOlder && !missing) {
            Box(Modifier.weight(1f).fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    if (channel != null && messages != null) {
                        Box(Modifier.size(54.dp).clip(RoundedCornerShape(11.dp)).background(Selected), contentAlignment = Alignment.Center) {
                            Glyph(R.drawable.yapper_hash, size = 26)
                        }
                        Spacer(Modifier.height(12.dp))
                    }
                    Text(copy(if (channel == null) "noChannels" else if (messages == null) "loadingHistory" else "emptyChat"),
                        fontWeight = FontWeight.Bold, fontSize = 18.sp)
                    if (channel != null && messages != null && !channel.archived) Text(copy("emptyChatDescription"), color = Muted, fontSize = 13.sp)
                }
            }
        } else {
            LazyColumn(state = list, reverseLayout = true, contentPadding = PaddingValues(vertical = 10.dp),
                modifier = Modifier.weight(1f).fillMaxWidth()) {
                itemsIndexed(rows, key = { _, message -> message?.id ?: "missing-target" }) { index, message ->
                    if (message == null) {
                        Text(copy("messageMissing"), Modifier.fillMaxWidth().padding(16.dp)
                            .focusRequester(targetFocus).focusable(), color = Muted)
                        return@itemsIndexed
                    }
                    // Each day starts with its date, in the reader's time zone.
                    val previous = rows.getOrNull(index + 1) ?: rows.getOrNull(index + 2)
                    val older = previous?.createdAt
                    val day = remember(message.createdAt, older, days) {
                        days.dayOf(message.createdAt)?.takeIf { it != older?.let(days::dayOf) }
                    }
                    val grouped = previous?.authorId == message.authorId && day == null && older != null &&
                        remember(older, message.createdAt) {
                            runCatching {
                                val start = Instant.parse(older)
                                val end = Instant.parse(message.createdAt)
                                end >= start && end <= start.plusSeconds(300)
                            }.getOrDefault(false)
                        }
                    val own = message.authorId == me?.id
                    var actionsOpen by remember { mutableStateOf(false) }
                    val mayDelete = own || me?.role in setOf("owner", "moderator")
                    Column(Modifier.fillMaxWidth()
                        .background(if (message.sequence == highlighted) Selected else Background)
                        .then(if (message.sequence == target) Modifier.focusRequester(targetFocus).focusable() else Modifier)) {
                        if (day != null) Text(day, Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp).semantics { heading() },
                            color = Muted, fontSize = 12.sp, textAlign = TextAlign.Center)
                        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = if (model.denseChat) 1.dp else 5.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            val avatar = message.authorId.lastOrNull()?.digitToIntOrNull(16)?.let { AvatarColors[it % 4] } ?: Selected
                            val time = remember(message.createdAt, times) {
                                runCatching { times.format(Instant.parse(message.createdAt)) }.getOrNull()
                            }
                            // The gutter keeps the time, so a continued message needs no line of its own for it.
                            if (grouped) Text(remember(message.createdAt, shortTimes) {
                                runCatching { shortTimes.format(Instant.parse(message.createdAt)) }.getOrDefault("")
                            }, Modifier.width(34.dp).padding(top = 4.dp).semantics { contentDescription = "${message.nickname} $time" },
                                color = Muted, fontSize = 10.sp, lineHeight = 14.sp, maxLines = 1, softWrap = false, textAlign = TextAlign.Center)
                            else Box(Modifier.size(34.dp).clip(CircleShape).background(if (model.neutralAvatars) Selected else avatar), contentAlignment = Alignment.Center) {
                                Text(message.nickname.take(1).uppercase(), color = Foreground, fontWeight = FontWeight.SemiBold)
                            }
                            Column(Modifier.weight(1f)) {
                                if (!grouped) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                                    Text(message.nickname, Modifier.weight(1f, fill = false), fontSize = 13.sp,
                                        maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Bold)
                                    if (time != null) Text(time, modifier = Modifier.semantics { contentDescription = "${message.nickname} $time" }, color = Muted, fontSize = 11.sp, maxLines = 1)
                                    if (message.editedAt != null) Text(copy("messageEdited"), color = Muted, fontSize = 11.sp)
                                }
                                if (message.body.isNotEmpty()) Text(remember(message.body) { linkedText(message.body) }, Modifier.fillMaxWidth()
                                    .pointerInput(message) { detectTapGestures(onLongPress = { actionsOpen = true }) }
                                    .semantics { onLongClick(actionsLabel) { actionsOpen = true; true } },
                                    color = Foreground, fontSize = 15.sp)
                                if (grouped && message.editedAt != null) Text(copy("messageEdited"), color = Muted, fontSize = 11.sp)
                                message.poll?.let { poll ->
                                    MessagePoll(poll, me?.id, readOnly = channel.archived, enabled = state.connectionProblem == null,
                                        toggle = { model.client.toggleVote(message, it) }, showVotes = { votes = message.id })
                                }
                                message.attachments.forEach { file ->
                                    MessageFile(model, file, enlarge = { enlarged = file.id }, save = { save(file) })
                                }
                                MessageReactions(message, me?.id, readOnly = channel.archived, enabled = state.connectionProblem == null,
                                    toggle = {
                                        haptics.performHapticFeedback(HapticFeedbackType.ContextClick)
                                        model.client.toggleReaction(message, it)
                                    }, showPeople = { reacting = message.id })
                            }
                            val mayReact = !channel.archived || message.reactions.isNotEmpty()
                            if (mayDelete || message.body.isNotEmpty() || mayReact) Box {
                                // The button keeps its full size for a finger without making a one-line message taller.
                                IconButton(onClick = { actionsOpen = true }, modifier = Modifier.size(24.dp, 22.dp).requiredSize(44.dp)) {
                                    Glyph(R.drawable.yapper_ellipsis_vertical, label = actionsLabel, size = 18, color = Muted)
                                }
                                DropdownMenu(expanded = actionsOpen, onDismissRequest = { actionsOpen = false }) {
                                    if (mayReact) DropdownMenuItem(enabled = channel.archived || state.connectionProblem == null,
                                        leadingIcon = { Glyph(R.drawable.yapper_smile_plus) },
                                        text = { Text(copy(if (channel.archived) "whoReacted" else "addReaction")) }, onClick = {
                                            actionsOpen = false
                                            reacting = message.id
                                        })
                                    if (message.body.isNotEmpty()) DropdownMenuItem(
                                        leadingIcon = { Glyph(R.drawable.yapper_copy) }, text = { Text(copyLabel) }, onClick = {
                                            actionsOpen = false
                                            copyMessage(message)
                                        })
                                    if (own && !channel.archived && message.poll?.let { it.closedAt == null } == true) DropdownMenuItem(
                                        enabled = actionsAllowed, leadingIcon = { Glyph(R.drawable.yapper_chart_bar) },
                                        text = { Text(copy("closePoll")) }, onClick = {
                                            actionsOpen = false
                                            closing = message
                                        })
                                    if (own && !channel.archived && message.poll == null) DropdownMenuItem(enabled = actionsAllowed,
                                        leadingIcon = { Glyph(R.drawable.yapper_pencil) }, text = { Text(copy("editMessage")) }, onClick = {
                                            actionsOpen = false
                                            model.openMessageEdit(message)
                                        })
                                    if (mayDelete) DropdownMenuItem(enabled = actionsAllowed,
                                        leadingIcon = { Glyph(R.drawable.yapper_trash_2, color = Danger) },
                                        text = { Text(copy("deleteMessage"), color = Danger) }, onClick = {
                                            actionsOpen = false
                                            delete = message
                                        })
                                }
                            }
                        }
                    }
                }
                if (state.hasOlder) item {
                    TextButton(onClick = model.client::loadOlder, enabled = !state.loadingOlder && state.connectionProblem == null, modifier = Modifier.fillMaxWidth()) {
                        Text(copy("loadOlder"))
                    }
                }
            }
        }
        val error = model.localError ?: state.error
        error?.let { Row(Modifier.fillMaxWidth().padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(copy(it), Modifier.weight(1f), color = Danger, fontSize = 13.sp)
            TextButton(onClick = { model.localError = null; model.client.dismissError() }) { Text(copy("dismiss")) }
        } }
        if (channel?.archived == true) {
            Text(copy("archivedNotice"), color = Muted, modifier = Modifier.padding(14.dp), fontSize = 13.sp)
        } else if (channel != null) {
            HorizontalDivider(color = Line)
            if (state.files.isNotEmpty()) DraftFiles(model)
            Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(enabled = state.connectionProblem == null, onClick = { picker.launch(arrayOf("*/*")) }) {
                    Glyph(R.drawable.yapper_paperclip, label = copy("addFiles"))
                }
                IconButton(enabled = state.connectionProblem == null, onClick = model::openPollForm) {
                    Glyph(R.drawable.yapper_chart_bar, label = copy("createPoll"))
                }
                OutlinedTextField(model.draftField, placeholder = { Text(copy("messagePlaceholder")) },
                    enabled = state.connectionProblem == null, lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 4),
                    // For a connected keyboard. Enter alone starts a new line.
                    modifier = Modifier.weight(1f).contentReceiver(received).onPreviewKeyEvent {
                        val shortcut = it.isCtrlPressed && it.key == Key.Enter
                        if (shortcut && it.type == KeyEventType.KeyDown && maySend) send()
                        shortcut
                    },
                    shape = RoundedCornerShape(9.dp), isError = messageLength(draft) > 2000,
                    supportingText = if (messageLength(draft) > 2000) ({ Text(copy("invalid_message")) }) else null)
                IconButton(enabled = maySend, onClick = ::send) { Glyph(R.drawable.yapper_arrow_right, color = if (maySend) Accent else Muted, label = copy("send")) }
            }
        }
    }
    shownFile?.let { file ->
        ImageViewer(model, file, save = { save(file) }, close = { enlarged = null })
    }
    reactionMessage?.let { message ->
        ReactionSheet(message, me?.id, readOnly = channel?.archived != false, enabled = state.connectionProblem == null,
            toggle = { model.client.toggleReaction(message, it) }, close = { reacting = null })
    }
    shownPoll?.let { VotesSheet(it) { votes = null } }
    pollDraft?.let { PollForm(model, it) { list.requestScrollToItem(0) } }
    closingMessage?.let { message ->
        AlertDialog(onDismissRequest = { closing = null }, title = { Text(copy("closePoll")) },
            text = { Text(copy("confirmClosePoll")) },
            confirmButton = { TextButton(enabled = actionsAllowed, onClick = { model.client.closePoll(message); closing = null }) {
                Text(copy("closePoll"), color = Danger)
            } },
            dismissButton = { TextButton(onClick = { closing = null }) { Text(copy("cancel")) } })
    }
    model.messageEdit?.let { edit ->
        AlertDialog(onDismissRequest = model::closeMessageEdit, title = { Text(copy("editMessage")) },
            text = {
                val invalid = messageLength(edit.body) > 2000
                OutlinedTextField(edit.body, { edit.body = it }, maxLines = 6, isError = invalid,
                    supportingText = if (invalid) ({ Text(copy("invalid_message")) }) else null)
            },
            confirmButton = { TextButton(enabled = actionsAllowed && canSaveEdit(edit.message, edit.body), onClick = {
                model.client.edit(edit.message, edit.body) { if (it && model.messageEdit === edit) model.closeMessageEdit() }
            }) { Text(copy("save")) } },
            dismissButton = { TextButton(onClick = model::closeMessageEdit) { Text(copy("cancel")) } })
    }
    delete?.let { message ->
        AlertDialog(onDismissRequest = { delete = null }, title = { Text(copy("deleteMessage")) },
            text = { Text(copy(if (message.attachments.isEmpty()) "confirmMessageDelete" else "confirmMessageDeleteFiles")) },
            confirmButton = { TextButton(enabled = actionsAllowed, onClick = { model.client.delete(message); delete = null }) {
                Text(copy("deleteMessage"), color = Danger)
            } },
            dismissButton = { TextButton(onClick = { delete = null }) { Text(copy("cancel")) } })
    }
}

private fun DateTimeFormatter.dayOf(timestamp: String): String? = runCatching { format(Instant.parse(timestamp)) }.getOrNull()

private data class VoiceStaffTarget(val channel: String, val identity: String, val name: String)

@Composable
private fun VoiceStaffActions(model: MobileModel, target: VoiceStaffTarget, onDismiss: () -> Unit) {
    var page by remember(target) { mutableStateOf<StaffPage?>(null) }
    var form by remember(target) { mutableStateOf<StaffActionForm?>(null) }
    LaunchedEffect(target, model.state.busy) {
        if (page == null && !model.state.busy) {
            model.client.voiceStaffActions(target.identity, target.channel, model.locale) { page = it }
        }
    }
    val open = form
    if (open != null) {
        StaffActionDialog(model, open, onCancel = { form = null }, onFinish = { result ->
            form = null
            if (result.error == null) onDismiss() else page = StaffPage(emptyList(), result.error)
        })
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = Panel,
        title = { Text(target.name, fontSize = 20.sp) },
        text = {
            Column {
                val current = page
                val actions = current?.items.orEmpty().flatMap { it.actions }
                if (current == null) CircularProgressIndicator(Modifier.size(24.dp), color = Muted)
                else if (actions.isEmpty()) Text(copy(current.error ?: "noResults"))
                actions.forEachIndexed { index, action ->
                    SettingsLinkRow(action.label, index == 0, index == actions.lastIndex, action.destructive, !model.state.busy) {
                        form = StaffActionForm(action, target.name)
                    }
                }
            }
        },
        confirmButton = { DialogAction(copy("dismiss"), action = onDismiss) },
    )
}
