package pl.yapper.mobile

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import yapper.MAX_POLL_OPTION
import yapper.MAX_POLL_OPTIONS
import yapper.MAX_POLL_QUESTION
import yapper.MIN_POLL_OPTIONS
import yapper.Message
import yapper.Poll
import yapper.PollOption
import yapper.SHOWN_VOTERS
import yapper.pollLineLength
import yapper.pollProblem
import java.util.UUID

private val OptionShape = RoundedCornerShape(8.dp)

/** The answers to the question in the text of a message. A tap votes or takes the vote back. */
@Composable
internal fun MessagePoll(poll: Poll, self: String?, readOnly: Boolean, enabled: Boolean,
    toggle: (Int) -> Unit, showVotes: () -> Unit) {
    val closed = poll.closedAt != null
    val votes = poll.votes
    val people = poll.people
    Column(Modifier.widthIn(max = 480.dp).fillMaxWidth().padding(top = 2.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (closed || !readOnly) Text(copy(if (closed) "pollClosed" else "pollHint"), color = Muted, fontSize = 12.sp)
        poll.options.forEachIndexed { index, option ->
            OptionResult(option, people, own = self != null && option.includes(self), readOnly = closed || readOnly, enabled) { toggle(index) }
        }
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically) {
            Text("${copy("pollVotes")}: $votes · ${copy("pollVoters")}: $people", Modifier.weight(1f), color = Muted, fontSize = 12.sp)
            if (votes > 0) TextButton(onClick = showVotes) { Text(copy("showVotes")) }
        }
    }
}

@Composable
private fun OptionResult(option: PollOption, people: Int, own: Boolean, readOnly: Boolean, enabled: Boolean, toggle: () -> Unit) {
    val haptics = LocalHapticFeedback.current
    var previousOwn by remember { mutableStateOf(own) }
    LaunchedEffect(own) {
        if (previousOwn != own) {
            previousOwn = own
            haptics.performHapticFeedback(HapticFeedbackType.ContextClick)
        }
    }
    val names = option.who(SHOWN_VOTERS)
    val label = "${option.text}, ${copy("pollVotes")}: ${option.voters.size}" + if (names.isEmpty()) "" else ", $names"
    Row(Modifier.fillMaxWidth().clip(OptionShape).background(Panel).border(1.dp, if (own) Accent else Line, OptionShape)
        .then(if (readOnly) Modifier.semantics(mergeDescendants = true) { selected = own }
            else Modifier.toggleable(own, enabled, Role.Checkbox) { toggle() })
        .semantics { contentDescription = label }
        .heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
            if (!readOnly) Checkbox(own, onCheckedChange = null, enabled = enabled)
            else if (own) Glyph(R.drawable.yapper_check, color = Accent, size = 18)
        }
        Column(Modifier.weight(1f).clearAndSetSemantics {}, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(option.text, Modifier.weight(1f), color = Foreground, fontSize = 15.sp)
                Text(option.voters.size.toString(), color = Muted, fontSize = 15.sp)
            }
            Box(Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp)).background(Selected)) {
                Box(Modifier.fillMaxWidth(option.voters.size.toFloat() / people.coerceAtLeast(1)).fillMaxHeight().background(Accent))
            }
            if (names.isNotEmpty()) Text(names, color = Muted, fontSize = 12.sp)
        }
    }
}

/** Names everyone who voted. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun VotesSheet(poll: Poll, close: () -> Unit) {
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = Background) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 18.dp, end = 18.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(copy("pollVotes"), Modifier.semantics { heading() }, color = Muted, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            poll.options.filter { it.voters.isNotEmpty() }.forEach { option ->
                Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(option.text, color = Foreground, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    Text(option.who(), color = Foreground, fontSize = 15.sp)
                }
            }
        }
    }
}

internal class PollField {
    var text by mutableStateOf("")
    val focus = FocusRequester()
}

/** An unsent poll. The model holds it, so it outlives a rotation but never reaches the disk. */
internal class PollDraft(val channelId: String) {
    val id = UUID.randomUUID().toString()
    val question = PollField()
    val options = mutableStateListOf<PollField>().apply { repeat(MIN_POLL_OPTIONS) { add(PollField()) } }
    /** The field that takes the focus once it is on screen. */
    var focused by mutableStateOf<PollField?>(question)

    fun add() {
        if (options.size < MAX_POLL_OPTIONS) PollField().let { options += it; focused = it }
    }

    fun remove(option: PollField) {
        val index = options.indexOf(option)
        if (index < 0 || options.size <= MIN_POLL_OPTIONS) return
        options.removeAt(index)
        focused = options[(index - 1).coerceAtLeast(0)]
    }

    /** The keyboard moves on instead of sending, because a sent poll cannot be edited. */
    fun leave(field: PollField) {
        val next = options.getOrNull(options.indexOf(field) + 1)
        if (next != null) focused = next else if (field.text.isNotBlank()) add()
    }
}

@Composable
internal fun PollForm(model: MobileModel, draft: PollDraft, sent: () -> Unit) {
    val state = model.state
    val title = copy("createPoll")
    val texts = draft.options.map { it.text }
    val archived = state.channel?.archived == true
    val problem = pollProblem(draft.question.text, texts)
    // The answer to a poll on its way decides whether the form is still needed.
    fun close() { if (!state.sending) model.closePollForm() }
    Dialog(onDismissRequest = ::close, properties = DialogProperties(
        dismissOnClickOutside = false, usePlatformDefaultWidth = false, decorFitsSystemWindows = false,
    )) {
        BackHandler { close() }
        LaunchedEffect(draft.focused) {
            draft.focused?.focus?.requestFocus()
            draft.focused = null
        }
        Surface(color = Background, modifier = Modifier.fillMaxSize().semantics { paneTitle = title }) {
            Column(Modifier.fillMaxSize().systemBarsPadding().imePadding().padding(horizontal = 16.dp)) {
                Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(title, Modifier.weight(1f).semantics { heading() }, fontSize = 18.sp, fontWeight = FontWeight.Bold)
                    TextButton(onClick = ::close, enabled = !state.sending, modifier = Modifier.heightIn(min = 48.dp)) { Text(copy("cancel")) }
                }
                Column(Modifier.weight(1f).widthIn(max = 560.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    PollInput(copy("pollQuestion"), draft.question, MAX_POLL_QUESTION, !state.sending, draft::leave)
                    draft.options.forEachIndexed { index, option ->
                        key(option) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                PollInput("${copy("pollOption")} ${index + 1}", option, MAX_POLL_OPTION, !state.sending, draft::leave, Modifier.weight(1f))
                                if (draft.options.size > MIN_POLL_OPTIONS) IconButton(enabled = !state.sending, onClick = { draft.remove(option) }) {
                                    Glyph(R.drawable.yapper_x, label = "${copy("removePollOption")} ${index + 1}")
                                }
                            }
                        }
                    }
                    if (draft.options.size < MAX_POLL_OPTIONS) TextButton(onClick = draft::add, enabled = !state.sending,
                        modifier = Modifier.heightIn(min = 48.dp)) { Text(copy("addPollOption")) }
                    val error = if (archived) "archivedNotice" else problem.takeIf { it == "pollDuplicate" } ?: state.connectionProblem ?: state.error
                    if (error != null) Text(copy(error), color = Danger, fontSize = 13.sp)
                    Primary(copy("sendPoll"), enabled = !archived && problem == null && !state.sending && state.connectionProblem == null) {
                        model.client.sendPoll(draft.id, draft.question.text, texts) { stored ->
                            if (stored && model.pollDraft === draft) {
                                model.closePollForm()
                                sent()
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PollInput(label: String, field: PollField, limit: Int, enabled: Boolean, leave: (PollField) -> Unit, modifier: Modifier = Modifier) {
    val length = pollLineLength(field.text)
    OutlinedTextField(field.text, { field.text = it }, label = { Text(label) }, singleLine = true, readOnly = !enabled,
        isError = length > limit, supportingText = if (length > limit) ({ Text("$length/$limit") }) else null,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next), keyboardActions = KeyboardActions(onNext = { leave(field) }),
        shape = OptionShape, modifier = modifier.fillMaxWidth().focusRequester(field.focus))
}
