package pl.yapper.mobile

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import yapper.webAddresses

private val LinkStyle = TextLinkStyles(SpanStyle(color = Accent, textDecoration = TextDecoration.Underline))

/** Turns web addresses in a message into links. All other text stays exactly as the author wrote it. */
internal fun linkedText(body: String): AnnotatedString = buildAnnotatedString {
    append(body)
    for (range in webAddresses(body)) {
        addLink(LinkAnnotation.Url(body.substring(range), LinkStyle), range.first, range.last + 1)
    }
}
