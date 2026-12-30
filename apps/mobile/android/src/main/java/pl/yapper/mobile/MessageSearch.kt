package pl.yapper.mobile

import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import yapper.Segment
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** No rememberSaveable, SavedStateHandle, suggestions, or keyboard learning for private queries. */
@Composable
internal fun MessageSearch(model: MobileModel) {
    val state = model.state
    val search = state.search
    val channels = remember(state.membership?.channels) {
        state.membership?.channels.orEmpty().associateBy { it.id }
    }
    val visibleResults = remember(search.results, channels) {
        search.results.filter { it.channelId in channels }
    }
    val dates = remember(model.locale) {
        DateTimeFormatter.ofPattern("d MMM uuuu · HH:mm", Locale.forLanguageTag(model.locale)).withZone(ZoneId.systemDefault())
    }
    val privateInput = remember {
        PlatformTextInputInterceptor { request, next ->
            next.startInputMethod(object : PlatformTextInputMethodRequest {
                override fun createInputConnection(outAttributes: EditorInfo): InputConnection {
                    return request.createInputConnection(outAttributes).also {
                        outAttributes.imeOptions = outAttributes.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                    }
                }
            })
        }
    }
    val title = copy("searchMessages")
    val field = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    fun submit() {
        // The keyboard would cover most of the results.
        keyboard?.hide()
        model.client.search(search.query, search.channelId)
    }
    Dialog(onDismissRequest = { model.searchOpen = false }, properties = DialogProperties(
        usePlatformDefaultWidth = false, decorFitsSystemWindows = false,
    )) {
        BackHandler { model.searchOpen = false }
        LaunchedEffect(Unit) { if (!search.submitted) field.requestFocus() }
        Surface(color = Background, modifier = Modifier.fillMaxSize().semantics { paneTitle = title }) {
            Column(Modifier.fillMaxSize().systemBarsPadding().imePadding().padding(horizontal = 16.dp)) {
                Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    InterceptPlatformTextInput(interceptor = privateInput) {
                        OutlinedTextField(value = search.query,
                            onValueChange = { model.client.updateSearch(it, search.channelId) },
                            label = { Text(title) }, singleLine = true,
                            trailingIcon = {
                                IconButton(onClick = ::submit) { Glyph(R.drawable.yapper_search, label = title) }
                            },
                            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
                            keyboardActions = KeyboardActions(onSearch = { submit() }),
                            modifier = Modifier.weight(1f).focusRequester(field))
                    }
                    TextButton(onClick = { model.searchOpen = false }, modifier = Modifier.heightIn(min = 48.dp)) { Text(copy("close")) }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(selected = search.channelId == null, onClick = { model.client.updateSearch(search.query, null) },
                        label = { Text(copy("searchAllChannels")) }, modifier = Modifier.weight(1f).heightIn(min = 48.dp))
                    FilterChip(selected = search.channelId != null, onClick = { model.client.updateSearch(search.query, state.channel?.id) },
                        label = { Text(copy("searchThisChannel")) }, modifier = Modifier.weight(1f).heightIn(min = 48.dp))
                }
                if (search.loading) LinearProgressIndicator(Modifier.fillMaxWidth())
                LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
                    if (!search.submitted) item { Text(copy("searchHint"), Modifier.padding(vertical = 16.dp), color = Muted) }
                    if (search.loading) item { Text(copy("searchLoading"), Modifier.padding(vertical = 16.dp)) }
                    items(visibleResults, key = { it.messageId }) { result ->
                        TextButton(onClick = {
                            model.searchOpen = false
                            model.client.openMessage(result.channelId, result.sequence)
                        }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                            Column(Modifier.fillMaxWidth().padding(vertical = 8.dp)) {
                                Text("#${channels[result.channelId]?.name} · ${result.nickname}", color = Foreground, fontWeight = FontWeight.SemiBold)
                                Text(remember(result.createdAt, dates) { runCatching { dates.format(Instant.parse(result.createdAt)) }.getOrDefault(result.createdAt) },
                                    style = MaterialTheme.typography.labelMedium, color = Muted)
                                if (result.excerpt.isNotEmpty()) Text(remember(result.excerpt) { markedSegments(result.excerpt) }, color = Foreground)
                                result.fileName?.let { Text(remember(it) { markedSegments(it) }, color = Foreground) }
                            }
                        }
                        HorizontalDivider(color = Line)
                    }
                    if (search.submitted && !search.loading && search.error == null && search.before == 0L && visibleResults.isEmpty()) item {
                        Text(copy("searchEmpty"), Modifier.padding(vertical = 16.dp))
                    }
                    search.error?.let { error -> item {
                        Text(copy(error), Modifier.padding(vertical = 12.dp), color = Danger)
                        if (error != "searchHint") TextButton(onClick = {
                            if (search.before != 0L) model.client.searchMore() else submit()
                        }, modifier = Modifier.heightIn(min = 48.dp)) { Text(copy("retry")) }
                    } }
                    if (search.error == null && search.before != 0L) item {
                        TextButton(onClick = model.client::searchMore, enabled = !search.loadingMore,
                            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                            Text(copy(if (search.loadingMore) "searchLoading" else "searchMore"))
                        }
                    }
                }
            }
        }
    }
}

private fun markedSegments(segments: List<Segment>) = buildAnnotatedString {
    for (segment in segments) {
        val start = length
        append(segment.text)
        if (segment.match) addStyle(SpanStyle(fontWeight = FontWeight.Bold, textDecoration = TextDecoration.Underline), start, length)
    }
}
