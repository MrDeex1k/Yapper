package pl.yapper.mobile

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** One row of a rounded group. The first and the last row round the corners of the group. */
@Composable
internal fun SettingsRow(first: Boolean = true, last: Boolean = true, onClick: (() -> Unit)? = null,
    enabled: Boolean = true, content: @Composable RowScope.() -> Unit) {
    val top = if (first) 12.dp else 0.dp
    val bottom = if (last) 12.dp else 0.dp
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(top, top, bottom, bottom)).background(Selected)) {
        Row(
            Modifier.fillMaxWidth()
                .then(if (onClick == null) Modifier else Modifier.clickable(enabled, role = Role.Button, onClick = onClick))
                .heightIn(min = 52.dp).padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            content = content,
        )
        if (!last) HorizontalDivider(Modifier.padding(start = 16.dp), color = ControlLine.copy(alpha = .4f))
    }
}

/** A row that opens a page or a form. */
@Composable
internal fun SettingsLinkRow(title: String, first: Boolean = true, last: Boolean = true,
    destructive: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    SettingsRow(first, last, onClick, enabled) {
        Text(title, Modifier.weight(1f), color = if (destructive) Danger else Foreground)
        Glyph(R.drawable.yapper_chevron_down, Modifier.rotate(-90f), size = 16)
    }
}

@Composable
internal fun DialogAction(label: String, enabled: Boolean = true, color: Color = Foreground, action: () -> Unit) {
    TextButton(onClick = action, enabled = enabled, colors = ButtonDefaults.textButtonColors(contentColor = color)) {
        Text(label)
    }
}

@Composable
internal fun SettingsHeading(text: String) {
    Text(text, Modifier.padding(start = 16.dp, top = 8.dp, bottom = 6.dp), color = Muted, fontSize = 13.sp, fontWeight = FontWeight.Medium)
}
