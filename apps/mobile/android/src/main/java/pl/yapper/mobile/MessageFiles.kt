package pl.yapper.mobile

import android.graphics.drawable.Drawable
import android.widget.ImageView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import yapper.Attachment
import yapper.AttachmentImage
import yapper.DraftFile
import yapper.fileSize

private val FileShape = RoundedCornerShape(8.dp)
private const val PREVIEW_WIDTH = 360f
private const val PREVIEW_HEIGHT = 300f
/** A larger bitmap can be too big for the system to draw. */
private const val VIEWER_PIXELS = 4096
private const val MAX_ZOOM = 6f

/** Files of the message being written. */
@Composable
internal fun DraftFiles(model: MobileModel) {
    val label = copy("addedFiles")
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max).semantics { contentDescription = label }.horizontalScroll(rememberScrollState())
        .padding(start = 14.dp, end = 14.dp, top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        model.state.files.forEach { file ->
            key(file.key) {
                FileRow(file.name, Modifier.width(260.dp).fillMaxHeight(), status = { DraftStatus(file) }) {
                    if (file.canRetry) FileAction(R.drawable.yapper_rotate_cw, "retryUpload", file.name) { model.client.retryFile(file.key) }
                    FileAction(R.drawable.yapper_x, "removeFile", file.name) { model.client.removeFile(file.key) }
                }
            }
        }
    }
}

@Composable
private fun DraftStatus(file: DraftFile) {
    val error = file.error
    when {
        error != null -> Text(copy(error), Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            color = Danger, fontSize = 12.sp, lineHeight = 16.sp)
        file.id != null -> FileSize(file.size)
        else -> Progress(copy("uploading"), file.name, file.progress)
    }
}

@Composable
private fun FileSize(bytes: Long) = Text(fileSize(bytes, LocalCopy.current), color = Muted, fontSize = 12.sp, maxLines = 1)

@Composable
private fun Progress(label: String, name: String, value: Float) {
    LinearProgressIndicator({ value }, Modifier.fillMaxWidth().padding(vertical = 6.dp).height(4.dp)
        .semantics { contentDescription = "$label: $name" }, color = Accent, trackColor = Line, drawStopIndicator = {})
}

@Composable
private fun FileAction(icon: Int, label: String, name: String, action: () -> Unit) {
    val description = "${copy(label)}: $name"
    IconButton(onClick = action, modifier = Modifier.size(44.dp).semantics { contentDescription = description }) {
        Glyph(icon, size = 18)
    }
}

@Composable
private fun FileRow(name: String, modifier: Modifier, status: @Composable () -> Unit, actions: @Composable RowScope.() -> Unit) {
    Row(modifier.clip(FileShape).background(Panel).border(1.dp, Line, FileShape).padding(start = 12.dp, end = 2.dp)
        .heightIn(min = 52.dp).padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Glyph(R.drawable.yapper_file)
        Column(Modifier.weight(1f).padding(start = 10.dp)) {
            Text(name, color = Foreground, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            status()
        }
        actions()
    }
}

/** A file in a sent message. An image that cannot be shown is still a file that can be saved. */
@Composable
internal fun MessageFile(model: MobileModel, file: Attachment, enlarge: () -> Unit, save: () -> Unit) {
    val image = file.image
    var failed by remember(file.id) { mutableStateOf(false) }
    if (image != null && !failed) ImagePreview(model, file, image, enlarge) { failed = true }
    else {
        val received = model.state.downloads[file.id]
        FileRow(file.name, Modifier.padding(vertical = 4.dp).widthIn(max = 300.dp).fillMaxWidth(), status = {
            if (received == null) FileSize(file.size)
            else Progress(copy("downloadFile"), file.name, if (file.size > 0) received.toFloat() / file.size else 0f)
        }) {
            if (received == null) FileAction(R.drawable.yapper_download, "downloadFile", file.name, save)
            else FileAction(R.drawable.yapper_x, "cancelDownload", file.name) { model.client.cancelDownload(file.id) }
        }
    }
}

@Composable
private fun ImagePreview(model: MobileModel, file: Attachment, image: AttachmentImage, enlarge: () -> Unit, failed: () -> Unit) {
    val scale = minOf(PREVIEW_WIDTH / image.width, PREVIEW_HEIGHT / image.height, 1f)
    val description = "${copy("enlargeImage")}: ${file.name}"
    val edge = with(LocalDensity.current) { PREVIEW_WIDTH.dp.roundToPx() }
    // The space is taken before the image arrives, so the messages do not move.
    Box(Modifier.padding(vertical = 4.dp).width((image.width * scale).coerceAtLeast(48f).dp)
        .aspectRatio((image.width.toFloat() / image.height).coerceIn(0.2f, 5f))
        .clip(FileShape).background(Panel)
        .clickable(role = Role.Button, onClick = enlarge).semantics { contentDescription = description }) {
        Picture(model, file, edge, failed, Modifier.fillMaxSize())
    }
}

@Composable
private fun Picture(model: MobileModel, file: Attachment, edge: Int, failed: () -> Unit, modifier: Modifier) {
    val context = LocalContext.current
    val drawable by produceState<Drawable?>(null, file.id) {
        val path = model.client.image(file)
        val decoded = path?.let { withContext(Dispatchers.IO) { decodeImage(context, it, edge) } }
        if (decoded == null) failed() else value = decoded
    }
    drawable?.let { shown ->
        DisposableEffect(shown) {
            shown.animate(true)
            onDispose { shown.animate(false) }
        }
        AndroidView({ ImageView(it) }, modifier, update = { it.setImageDrawable(shown) })
    }
}

@Composable
internal fun ImageViewer(model: MobileModel, file: Attachment, save: () -> Unit, close: () -> Unit) {
    Dialog(close, DialogProperties(usePlatformDefaultWidth = false)) {
        var scale by remember { mutableFloatStateOf(1f) }
        var offset by remember { mutableStateOf(Offset.Zero) }
        fun move(size: IntSize, zoom: Float, by: Offset) {
            scale = (scale * zoom).coerceIn(1f, MAX_ZOOM)
            val x = size.width * (scale - 1) / 2
            val y = size.height * (scale - 1) / 2
            offset = (offset * zoom + by).let { Offset(it.x.coerceIn(-x, x), it.y.coerceIn(-y, y)) }
        }
        Column(Modifier.fillMaxSize().background(Navigation)) {
            Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(file.name, color = Foreground, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                    FileSize(file.size)
                }
                if (file.id in model.state.downloads)
                    FileAction(R.drawable.yapper_x, "cancelDownload", file.name) { model.client.cancelDownload(file.id) }
                else FileAction(R.drawable.yapper_download, "downloadFile", file.name, save)
                TextButton(onClick = close) { Text(copy("close")) }
            }
            Box(Modifier.weight(1f).fillMaxWidth().clipToBounds()
                .pointerInput(Unit) { detectTransformGestures { _, pan, zoom, _ -> move(size, zoom, pan) } }
                .pointerInput(Unit) {
                    detectTapGestures(onDoubleTap = { if (scale > 1) { scale = 1f; offset = Offset.Zero } else move(size, 2.5f, Offset.Zero) })
                }) {
                Picture(model, file, VIEWER_PIXELS, close, Modifier.fillMaxSize().graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y
                }.semantics { contentDescription = file.name })
            }
        }
    }
}
