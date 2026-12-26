package pl.yapper.mobile

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale
import kotlinx.coroutines.delay
import yapper.Channel
import yapper.StaffItem
import yapper.StaffOption
import yapper.StaffPage
import yapper.StaffResult
import yapper.applyStaff
import yapper.channelStaffActions
import yapper.filteredStaffPage
import yapper.staffSections

private const val SEARCH_DELAY_MS = 300L

internal class StaffPanelState {
    var section by mutableStateOf("")
        private set
    var channel by mutableStateOf<Channel?>(null)
    var search by mutableStateOf("")
        private set
    var role by mutableStateOf("")
        private set
    var cursor by mutableStateOf("")
        private set
    var page by mutableStateOf<StaffPage?>(null)
    /** The page on screen stays visible until its replacement arrives. */
    var stale by mutableStateOf(true)
    var problem by mutableStateOf<String?>(null)
    var form by mutableStateOf<StaffActionForm?>(null)
    var invitation by mutableStateOf<String?>(null)

    fun open(next: String) {
        section = next
        search = ""
        role = ""
        page = null
        problem = null
        restart()
    }

    fun find(text: String) { search = text; restart() }
    fun show(filter: String) { role = filter; restart() }
    fun more(next: String) { cursor = next; stale = true }

    fun finish(result: StaffResult) {
        problem = result.error
        invitation = result.value
        form = null
        stale = true
    }

    private fun restart() { cursor = ""; stale = true }
}

@Composable
internal fun StaffSettings(model: MobileModel, panel: StaffPanelState) {
    val member = model.state.membership
    val section = panel.section
    val cursor = panel.cursor
    val busy = model.state.busy
    val channel = panel.channel
    val search = panel.search
    val filterRole = panel.role
    LaunchedEffect(panel, section, cursor, search, filterRole, panel.stale, busy) {
        if (section.isNotEmpty() && !busy && panel.stale) {
            // Each typed character restarts this effect, so only a pause in typing sends a request.
            if (search.isNotEmpty()) delay(SEARCH_DELAY_MS)
            model.client.filteredStaffPage(section, cursor, search, filterRole, model.locale) {
                if (model.staffPanel === panel && panel.section == section && panel.cursor == cursor && panel.search == search && panel.role == filterRole) {
                    panel.page = it
                    panel.stale = false
                }
            }
        }
    }
    // A server event can bring the new list after the request that caused it has ended.
    LaunchedEffect(panel, member?.channels, member?.categories) {
        if (panel.section == "manageChannels") panel.stale = true
    }
    fun choose(action: StaffOption, name: String?) {
        if (action.runsAtOnce) model.client.applyStaff(action, emptyList()) { panel.finish(it) }
        else panel.form = StaffActionForm(action, name)
    }
    val title = channel?.let { opened -> member?.channels?.firstOrNull { it.id == opened.id }?.name ?: opened.name }
        ?: copy(section.ifEmpty { "preferences" })
    val noResults = copy("noResults")
    val sections = staffSections(member?.participant?.role.orEmpty()).map { it to copy(it) }
    val dates = remember(model.locale) {
        DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)
            .withLocale(Locale.forLanguageTag(model.locale)).withZone(ZoneId.systemDefault())
    }
    LazyColumn(Modifier.fillMaxWidth().heightIn(min = 320.dp, max = 560.dp), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
        item {
            Row(Modifier.padding(bottom = 12.dp).heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
                if (section.isNotEmpty()) IconButton(onClick = { panel.open("") }, Modifier.offset(x = (-12).dp)) {
                    Glyph(R.drawable.yapper_arrow_right, Modifier.rotate(180f), Foreground, copy("back"))
                }
                Text(title, Modifier.offset(x = if (section.isEmpty()) 0.dp else (-8).dp).semantics { heading() }, fontSize = 20.sp, fontWeight = FontWeight.Bold,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (section == "membersAndRoles") item { RoleFilter(panel) }
        (panel.problem ?: panel.page?.error)?.let { item { Text(copy(it), Modifier.padding(bottom = 12.dp), color = Danger) } }
        if (channel != null) {
            val current = member?.channels?.firstOrNull { it.id == channel.id }
            val actions = current?.let { model.client.channelStaffActions(it, model.locale) }.orEmpty()
            if (actions.isEmpty()) item { Text(noResults, color = Muted) }
            itemsIndexed(actions) { index, action ->
                SettingsLinkRow(action.label, index == 0, index == actions.lastIndex, action.destructive, !busy) { choose(action, title) }
            }
        } else if (section.isEmpty()) {
            itemsIndexed(sections) { index, (key, label) ->
                SettingsLinkRow(label, index == 0, index == sections.lastIndex) { panel.open(key) }
            }
        } else {
            val current = panel.page
            if (current == null) item { CircularProgressIndicator(Modifier.size(24.dp), color = Muted) }
            else {
                if (current.items.isEmpty() && current.error == null) item { Text(noResults, color = Muted) }
                staffItems(current.items, title, dates, busy, panel::more, ::choose)
            }
        }
    }
    panel.form?.let { form ->
        StaffActionDialog(model, form, onCancel = { panel.form = null }, onFinish = {
            if (model.staffPanel === panel && panel.form === form) panel.finish(it)
        })
    }
    panel.invitation?.let { token -> InvitationDialog(token) { panel.invitation = null } }
}

@Composable
private fun RoleFilter(panel: StaffPanelState) {
    Column(Modifier.padding(bottom = 12.dp)) {
        Field(copy("searchRoles"), panel.search, { panel.find(it.take(64)) })
        Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("" to "allRoles", "participant" to "participant", "moderator" to "moderator").forEach { (key, label) ->
                FilterChip(selected = panel.role == key, onClick = { panel.show(key) }, label = { Text(copy(label)) },
                    colors = FilterChipDefaults.filterChipColors(labelColor = Muted,
                        selectedContainerColor = Selected, selectedLabelColor = Foreground))
            }
        }
    }
}

/** Several actions without a subject belong to the whole section, so each gets a row of its own. */
private fun LazyListScope.staffItems(items: List<StaffItem>, title: String, dates: DateTimeFormatter, busy: Boolean,
    more: (String) -> Unit, choose: (StaffOption, String?) -> Unit) {
    val (groups, rows) = items.partition { it.actions.size > 1 && it.actions.all { action -> action.subject.isEmpty() } }
    groups.forEach { group ->
        if (group.title != title) item { SettingsHeading(group.title) }
        itemsIndexed(group.actions) { index, action ->
            SettingsLinkRow(action.label, index == 0, index == group.actions.lastIndex, action.destructive, !busy) { choose(action, null) }
        }
        item { Spacer(Modifier.height(16.dp)) }
    }
    itemsIndexed(rows) { index, row ->
        val next = row.actions.firstOrNull()?.takeIf { it.key == "more" }
        if (next != null) SettingsLinkRow(next.label, index == 0, index == rows.lastIndex, enabled = !busy) { more(next.subject) }
        else SettingsRow(index == 0, index == rows.lastIndex) {
            Column(Modifier.weight(1f)) {
                Text(row.title)
                // Invitations and the moderation log give a timestamp here.
                val detail = runCatching { dates.format(Instant.parse(row.detail)) }.getOrDefault(row.detail)
                if (detail.isNotEmpty()) Text(detail, color = Muted, fontSize = 13.sp)
            }
            StaffItemActions(row, busy) { choose(it, row.title) }
        }
    }
}

@Composable
private fun StaffItemActions(item: StaffItem, busy: Boolean, choose: (StaffOption) -> Unit) {
    val single = item.actions.singleOrNull()
    if (single != null) {
        OutlinedButton(onClick = { choose(single) }, enabled = !busy, shape = RoundedCornerShape(8.dp),
            contentPadding = PaddingValues(horizontal = 12.dp),
            colors = ButtonDefaults.outlinedButtonColors(contentColor = if (single.destructive) Danger else Foreground)) {
            Text(single.label, fontSize = 13.sp)
        }
    } else if (item.actions.isNotEmpty()) Box {
        var open by remember { mutableStateOf(false) }
        IconButton(onClick = { open = true }, enabled = !busy) {
            Glyph(R.drawable.yapper_ellipsis_vertical, label = "${copy("actions")} · ${item.title}")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            // Destructive actions come last, away from the others.
            val (destructive, ordinary) = item.actions.partition { it.destructive }
            ordinary.forEach { StaffMenuItem(it) { open = false; choose(it) } }
            if (ordinary.isNotEmpty() && destructive.isNotEmpty()) HorizontalDivider(color = Line)
            destructive.forEach { StaffMenuItem(it) { open = false; choose(it) } }
        }
    }
}

@Composable
private fun StaffMenuItem(action: StaffOption, onClick: () -> Unit) {
    DropdownMenuItem(text = { Text(action.label, color = if (action.destructive) Danger else Foreground) }, onClick = onClick)
}

@Composable
private fun InvitationDialog(token: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val label = copy("invitationCode")
    AlertDialog(onDismissRequest = onDismiss, containerColor = Panel, title = { Text(label, fontSize = 20.sp) },
        text = { SelectionContainer { Text(token) } },
        confirmButton = {
            DialogAction(copy("copy"), color = Accent) {
                context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, token))
                onDismiss()
            }
        },
        dismissButton = { DialogAction(copy("dismiss"), action = onDismiss) })
}
