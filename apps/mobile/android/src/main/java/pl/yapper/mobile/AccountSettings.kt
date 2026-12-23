package pl.yapper.mobile

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/** Lives in the model, so a rotated screen keeps the form. */
internal sealed interface AccountDialog {
    data object SignOutEverywhere : AccountDialog

    class Password : AccountDialog {
        var current by mutableStateOf("")
        var replacement by mutableStateOf("")
        var repeated by mutableStateOf("")
        var error by mutableStateOf<String?>(null)
        var saved by mutableStateOf(false)
        val filled get() = current.isNotEmpty() && replacement.isNotEmpty() && repeated.isNotEmpty()
    }
}

@Composable
internal fun AccountSettings(model: MobileModel, dialog: AccountDialog) {
    val busy = model.state.busy
    val close = { if (!model.state.busy) model.accountDialog = null }
    when (dialog) {
        AccountDialog.SignOutEverywhere -> AlertDialog(
            onDismissRequest = close,
            title = { Text(copy("signOutEverywhere")) },
            text = { Text(copy("signOutEverywhereNotice")) },
            confirmButton = {
                TextButton(enabled = !busy, onClick = {
                    model.accountDialog = null
                    model.leaveVoice()
                    model.client.signOutEverywhere()
                }) { Text(copy("signOutEverywhere"), color = Danger) }
            },
            dismissButton = { TextButton(onClick = close) { Text(copy("cancel")) } },
        )
        is AccountDialog.Password -> AlertDialog(
            onDismissRequest = close,
            title = { Text(copy("changePassword")) },
            text = {
                if (dialog.saved) Text(copy("passwordChanged"))
                else Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                    Text(copy("changePasswordNotice"), color = Muted)
                    Field(copy("currentPassword"), dialog.current, { dialog.current = it }, password = true)
                    Field(copy("newPassword"), dialog.replacement, { dialog.replacement = it }, password = true)
                    Field(copy("repeatPassword"), dialog.repeated, { dialog.repeated = it }, password = true)
                    dialog.error?.let { Text(copy(it), color = Danger) }
                }
            },
            confirmButton = {
                if (dialog.saved) TextButton(onClick = close) { Text(copy("dismiss")) }
                else TextButton(enabled = !busy && dialog.filled, onClick = {
                    dialog.error = null
                    model.client.changePassword(dialog.current, dialog.replacement, dialog.repeated) { problem ->
                        dialog.error = problem
                        dialog.saved = problem == null
                    }
                }) { Text(copy("changePassword")) }
            },
            dismissButton = { if (!dialog.saved) TextButton(enabled = !busy, onClick = close) { Text(copy("cancel")) } },
        )
    }
}
