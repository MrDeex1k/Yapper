package pl.yapper.mobile

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import yapper.StaffOption
import yapper.StaffPage
import yapper.applyStaff
import yapper.filteredStaffPage
import yapper.channelStaffActions
import yapper.voiceStaffActions
import yapper.Channel
import yapper.staffSections

private const val SEARCH_DELAY_MS = 300L

internal class StaffPanelState {
    var section by mutableStateOf("")
    var channel by mutableStateOf<Channel?>(null)
    var search by mutableStateOf("")
    var role by mutableStateOf("")
    var cursor by mutableStateOf("")
    var page by mutableStateOf<StaffPage?>(null)
    var form by mutableStateOf<StaffActionForm?>(null)
    var invitation by mutableStateOf<String?>(null)
}

internal class StaffActionForm(val action: StaffOption) {
    val inputs = action.fields.map { it.value }.toMutableStateList()
    var error by mutableStateOf<String?>(null)
}

@Composable
internal fun StaffSettings(model: MobileModel, panel: StaffPanelState) {
    val role = model.state.membership?.participant?.role.orEmpty()
    val section = panel.section
    val cursor = panel.cursor
    val busy = model.state.busy
    val channel = panel.channel
    val search = panel.search
    val filterRole = panel.role
    LaunchedEffect(panel, section, cursor, search, filterRole, panel.page == null, busy) {
        if (section.isNotEmpty() && !busy && panel.page == null) {
            // Each typed character restarts this effect, so only a pause in typing sends a request.
            if (search.isNotEmpty()) delay(SEARCH_DELAY_MS)
            model.client.filteredStaffPage(section, cursor, search, filterRole, model.locale) {
                if (model.staffPanel === panel && panel.section == section && panel.cursor == cursor && panel.search == search && panel.role == filterRole) panel.page = it
            }
        }
    }
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 510.dp), contentPadding = PaddingValues(16.dp)) {
        item {
            Text(channel?.name ?: copy(if (section.isEmpty()) "preferences" else section), fontSize = 22.sp, fontWeight = FontWeight.Bold)
            if (section.isNotEmpty()) TextButton(onClick = { panel.section = ""; panel.cursor = ""; panel.page = null }) { Text(copy("back")) }
            if (section == "membersAndRoles") {
                Field(copy("searchRoles"), search, { panel.search = it.take(64); panel.cursor = ""; panel.page = null })
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    listOf("" to "allRoles", "participant" to "participant", "moderator" to "moderator").forEach { (key, label) ->
                        FilterChip(selected = filterRole == key, onClick = { panel.role = key; panel.cursor = ""; panel.page = null }, label = { Text(copy(label)) })
                    }
                }
            }
        }
        if (channel != null) {
            val current = model.state.membership?.channels?.firstOrNull { it.id == channel.id }
            if (current != null) items(model.client.channelStaffActions(current, model.locale)) { action ->
                TextButton(onClick = { panel.form = StaffActionForm(action) }, enabled = !busy) { Text(action.label) }
            }
        } else if (section.isEmpty()) {
            items(staffSections(role)) { item ->
                TextButton(onClick = { panel.section = item; panel.page = null }) { Text(copy(item)) }
            }
        } else {
            val current = panel.page
            if (current == null) item { CircularProgressIndicator(Modifier.size(24.dp)) }
            else {
                current.error?.let { item { Text(copy(it), color = Danger) } }
                items(current.items) { item ->
                    HorizontalDivider(color = Line)
                    Text(item.title, Modifier.padding(top = 9.dp), fontWeight = FontWeight.SemiBold)
                    if (item.detail.isNotEmpty()) Text(item.detail, color = Muted, fontSize = 12.sp)
                    item.actions.forEach { action ->
                        TextButton(onClick = {
                            if (action.key == "more") {
                                panel.cursor = action.subject
                                panel.page = null
                            } else panel.form = StaffActionForm(action)
                        }, enabled = !model.state.busy) { Text(action.label) }
                    }
                }
            }
        }
    }
    panel.form?.let { form ->
        val action = form.action
        val inputs = form.inputs
        fun submit(values: List<String>) {
            model.client.applyStaff(action, values) { result ->
                if (model.staffPanel === panel && panel.form === form) {
                    // After an error the form stays open with the entered values.
                    form.error = result.error
                    if (result.error == null) {
                        panel.invitation = result.value
                        panel.page = null
                        panel.form = null
                    }
                }
            }
        }
        AlertDialog(onDismissRequest = { if (!busy) panel.form = null }, title = { Text(action.label) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    action.fields.forEachIndexed { index, field ->
                        Field(copy(field.label), inputs[index], { inputs[index] = it },
                            password = field.kind == "password",
                            keyboard = when (field.kind) {
                                "number" -> KeyboardType.Number
                                "decimal" -> KeyboardType.Decimal
                                else -> KeyboardType.Text
                            })
                    }
                    if (action.key == "resetPassword") Text(copy("passwordResetNotice"), color = Muted, fontSize = 13.sp)
                    if (action.key in setOf("archiveChannel", "deleteChannel")) {
                        Text(model.state.membership?.channels?.firstOrNull { it.id == action.subject }?.name.orEmpty())
                        Text(copy(if (action.key == "deleteChannel") "deleteChannelWarning" else "archiveChannelWarning"))
                    }
                    form.error?.let { Text(copy(it), color = Danger, fontSize = 13.sp) }
                    if (action.key == "moveCategory") {
                        TextButton(enabled = !busy, onClick = { submit(listOf("")) }) { Text(copy("uncategorized")) }
                        model.state.membership?.categories.orEmpty().forEach { category ->
                            TextButton(enabled = !busy, onClick = { submit(listOf(category.id)) }) { Text(category.name) }
                        }
                    }
                }
            },
            confirmButton = {
                if (action.key != "moveCategory") TextButton(enabled = !model.state.busy,
                    onClick = { submit(inputs.toList()) }) { Text(copy("save")) }
            },
            dismissButton = { TextButton(enabled = !busy, onClick = { panel.form = null }) { Text(copy("cancel")) } })
    }
    panel.invitation?.let { token ->
        AlertDialog(onDismissRequest = { panel.invitation = null }, title = { Text(copy("invitationCode")) },
            text = { SelectionContainer { Text(token) } },
            confirmButton = { TextButton(onClick = { panel.invitation = null }) { Text(copy("dismiss")) } })
    }
}
