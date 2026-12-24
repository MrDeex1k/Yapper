package pl.yapper.mobile

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import yapper.Message
import yapper.QUICK_REACTIONS
import yapper.Reaction
import yapper.reactionChoices
import yapper.reactionName

private val ChipShape = RoundedCornerShape(16.dp)
private val ChoiceShape = RoundedCornerShape(10.dp)
/** A screen reader reads the first names; the panel lists everyone. */
private const val SPOKEN_NAMES = 12

/** The reactions under a message. A tap adds or withdraws one, and a long press shows who reacted. */
@Composable
internal fun MessageReactions(message: Message, self: String?, readOnly: Boolean, enabled: Boolean,
    toggle: (String) -> Unit, showPeople: () -> Unit) {
    if (message.reactions.isEmpty()) return
    val locale = LocalCopy.current
    val people = copy("whoReacted")
    FlowRow(Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 2.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        message.reactions.forEach { reaction ->
            key(reaction.emoji) {
                val own = reaction.isOwn(self)
                val label = "${reactionName(reaction.emoji, locale)}: ${reaction.who(SPOKEN_NAMES)}"
                Row(Modifier.clip(ChipShape).background(if (own) Accent.copy(alpha = .2f) else Panel)
                    .border(1.dp, if (own) Accent else Line, ChipShape)
                    .combinedClickable(enabled = enabled || readOnly, role = if (readOnly) Role.Button else Role.Checkbox,
                        onLongClickLabel = people, onLongClick = showPeople) {
                        if (readOnly) showPeople() else toggle(reaction.emoji)
                    }
                    .semantics {
                        contentDescription = label
                        if (!readOnly) toggleableState = ToggleableState(own)
                    }
                    .heightIn(min = 32.dp).padding(horizontal = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(reaction.emoji, Modifier.clearAndSetSemantics {}, fontSize = 15.sp)
                    Text(reaction.participants.size.toString(), Modifier.clearAndSetSemantics {},
                        color = if (own) Foreground else Muted, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
    }
}

/** Offers the emoji and lists who reacted. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReactionSheet(message: Message, self: String?, readOnly: Boolean, enabled: Boolean,
    toggle: (String) -> Unit, close: () -> Unit) {
    val locale = LocalCopy.current
    var expanded by remember { mutableStateOf(false) }
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = Background) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 12.dp, end = 12.dp, bottom = 16.dp)) {
            if (!readOnly) {
                SheetHeading(copy("addReaction"))
                FlowRow(Modifier.fillMaxWidth()) {
                    reactionChoices.take(if (expanded) reactionChoices.size else QUICK_REACTIONS).forEach { choice ->
                        key(choice.emoji) {
                            val own = message.reactions.any { it.emoji == choice.emoji && it.isOwn(self) }
                            val label = reactionName(choice.emoji, locale)
                            Box(Modifier.size(48.dp).clip(ChoiceShape).background(if (own) Accent.copy(alpha = .2f) else Background)
                                .toggleable(own, enabled, Role.Checkbox) { close(); toggle(choice.emoji) }
                                .semantics { contentDescription = label }, contentAlignment = Alignment.Center) {
                                Text(choice.emoji, Modifier.clearAndSetSemantics {}, fontSize = 24.sp)
                            }
                        }
                    }
                    if (!expanded) IconButton(onClick = { expanded = true }, modifier = Modifier.size(48.dp)) {
                        Glyph(R.drawable.yapper_ellipsis, label = copy("moreReactions"))
                    }
                }
            }
            if (message.reactions.isNotEmpty()) {
                SheetHeading(copy("whoReacted"))
                message.reactions.forEach { reaction ->
                    val label = "${reactionName(reaction.emoji, locale)}: ${reaction.who()}"
                    Row(Modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = label }
                        .padding(horizontal = 6.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(reaction.emoji, fontSize = 18.sp)
                        Text(reaction.who(), Modifier.weight(1f), color = Foreground, fontSize = 15.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun SheetHeading(text: String) {
    Text(text, Modifier.padding(start = 6.dp, top = 8.dp, bottom = 6.dp).semantics { heading() },
        color = Muted, fontSize = 13.sp, fontWeight = FontWeight.Medium)
}

private fun Reaction.isOwn(self: String?) = self != null && includes(self)
