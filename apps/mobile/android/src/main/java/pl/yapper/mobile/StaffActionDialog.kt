package pl.yapper.mobile

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import yapper.StaffOption
import yapper.StaffResult
import yapper.applyStaff

/** A staff action that waits for its values or for a confirmation. [name] is the object that it changes. */
internal class StaffActionForm(val action: StaffOption, val name: String? = null) {
    val inputs = action.fields.map { it.value }.toMutableStateList()
    var error by mutableStateOf<String?>(null)
}

internal val StaffOption.destructive get() = key in setOf(
    "deleteChannel", "mod:kick", "mod:ban", "mod:banIp", "mod:revoke_moderator", "revokeInvite", "removeFromVoice",
)

/** A change of order is easy to undo, so it needs no confirmation. */
internal val StaffOption.runsAtOnce get() = key in setOf("categoryUp", "categoryDown", "channelUp", "channelDown")

private val StaffOption.notice get() = when (key) {
    "open" -> "openAdmission"
    "close" -> "invitationOnly"
    "deleteChannel" -> "deleteChannelWarning"
    "archiveChannel" -> "archiveChannelWarning"
    "mod:mute", "mod:unmute" -> "forcedMuteScope"
    "resetPassword" -> "passwordResetNotice"
    else -> null
}

@Composable
internal fun StaffActionDialog(model: MobileModel, form: StaffActionForm, onFinish: (StaffResult) -> Unit, onCancel: () -> Unit) {
    val busy = model.state.busy
    val action = form.action
    val fields = action.fields.withIndex().filter { it.value.kind != "hidden" }
    fun submit(values: List<String>) {
        form.error = null
        model.client.applyStaff(action, values) { result ->
            // After an error the form stays open with the entered values.
            if (result.error == null || result.error == "voiceTargetGone") onFinish(result) else form.error = result.error
        }
    }
    AlertDialog(onDismissRequest = { if (!busy) onCancel() }, containerColor = Panel, title = { Text(action.label, fontSize = 20.sp) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
                if (action.key == "moveCategory") Column {
                    val destinations = listOf("" to copy("uncategorized")) +
                        model.state.membership?.categories.orEmpty().map { it.id to it.name }
                    destinations.forEachIndexed { index, (id, name) ->
                        SettingsLinkRow(name, index == 0, index == destinations.lastIndex, enabled = !busy) { submit(listOf(id)) }
                    }
                }
                fields.forEach { (index, field) ->
                    Field(copy(field.label), form.inputs[index], { form.inputs[index] = it },
                        password = field.kind == "password",
                        keyboard = when (field.kind) {
                            "number" -> KeyboardType.Number
                            "decimal" -> KeyboardType.Decimal
                            else -> KeyboardType.Text
                        })
                }
                if (form.name != null && action.fields.none { it.value == form.name }) {
                    Text(form.name, color = Foreground, fontWeight = FontWeight.SemiBold)
                }
                action.notice?.let { Text(copy(it), color = Muted) }
                form.error?.let { Text(copy(it), color = Danger) }
            }
        },
        confirmButton = {
            if (action.key != "moveCategory") DialogAction(if (fields.isEmpty()) action.label else copy("save"), !busy,
                if (action.destructive) Danger else Accent) { submit(form.inputs.toList()) }
        },
        dismissButton = { DialogAction(copy("cancel"), !busy, action = onCancel) })
}
