package pl.yapper.mobile

import android.animation.ValueAnimator
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.activity.result.contract.ActivityResultContract
import androidx.annotation.RequiresApi
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.content.ReceiveContentListener
import androidx.compose.foundation.content.TransferableContent
import androidx.compose.foundation.content.consume
import androidx.core.graphics.drawable.toDrawable
import androidx.exifinterface.media.ExifInterface
import yapper.Attachment
import yapper.MAX_FILE_BYTES
import yapper.PickedFile
import java.io.File
import java.io.IOException

/** Asks where to save a file. */
internal class SaveFile : ActivityResultContract<Attachment, Uri?>() {
    override fun createIntent(context: Context, input: Attachment): Intent =
        Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
            .setType(input.image?.type
                ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(input.name.substringAfterLast('.', "").lowercase())
                ?: "application/octet-stream")
            .putExtra(Intent.EXTRA_TITLE, input.name)

    override fun parseResult(resultCode: Int, intent: Intent?): Uri? = intent?.data
}

/** Takes files that the person pastes, drops on the message field, or inserts with the keyboard. */
@OptIn(ExperimentalFoundationApi::class)
internal class FileReceiver(private val add: (List<Uri>) -> Unit) : ReceiveContentListener {
    override fun onReceive(transferableContent: TransferableContent): TransferableContent? {
        val files = mutableListOf<Uri>()
        val rest = transferableContent.consume { item ->
            item.uri?.takeIf { it.scheme == ContentResolver.SCHEME_CONTENT }?.let(files::add) == true
        }
        if (files.isNotEmpty()) add(files)
        return rest
    }
}

/** Other apps answer these questions, so any of them can fail. */
internal fun ContentResolver.describe(source: Uri): PickedFile {
    val described = runCatching {
        query(source, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { row ->
            if (!row.moveToFirst()) return@use null
            PickedFile(row.value(OpenableColumns.DISPLAY_NAME, Cursor::getString).orEmpty(),
                row.value(OpenableColumns.SIZE, Cursor::getLong)?.coerceAtLeast(0) ?: 0)
        }
    }.getOrNull()
    val name = described?.name.orEmpty().ifBlank {
        // A keyboard or the clipboard often gives no name.
        val type = runCatching { getType(source) }.getOrNull()
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(type)
        (if (type?.startsWith("image/") == true) "image" else "file") + extension?.let { ".$it" }.orEmpty()
    }
    return PickedFile(name, described?.size ?: 0)
}

private fun <T> Cursor.value(column: String, read: Cursor.(Int) -> T): T? =
    getColumnIndex(column).takeIf { it >= 0 && !isNull(it) }?.let { read(it) }

/** Stops soon after the size limit, because the size that another app reports can be wrong. */
internal fun ContentResolver.copyInto(target: File, source: Uri): Boolean = runCatching {
    val input = openInputStream(source) ?: throw IOException()
    input.use {
        target.outputStream().use { output ->
            val buffer = ByteArray(64 * 1024)
            var copied = 0L
            while (copied <= MAX_FILE_BYTES) {
                val count = input.read(buffer)
                if (count < 0) break
                output.write(buffer, 0, count)
                copied += count
            }
        }
    }
}.onFailure { target.delete() }.isSuccess

internal fun ContentResolver.copyFrom(source: File, target: Uri): Boolean = runCatching {
    val output = openOutputStream(target, "wt") ?: throw IOException()
    output.use { source.inputStream().use { input -> input.copyTo(output) } }
}.isSuccess

internal fun ContentResolver.deleteDocument(target: Uri) {
    runCatching { DocumentsContract.deleteDocument(this, target) }
}

/** Reads an image upright and at most [edge] pixels long. Returns null if the system cannot read it. */
internal fun decodeImage(context: Context, path: String, edge: Int): Drawable? = runCatching {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) decode(path, edge) else decodeOnOldSystem(context, path, edge)
}.getOrNull()

@RequiresApi(Build.VERSION_CODES.P)
private fun decode(path: String, edge: Int): Drawable =
    ImageDecoder.decodeDrawable(ImageDecoder.createSource(File(path))) { decoder, info, _ ->
        val scale = edge.toFloat() / maxOf(info.size.width, info.size.height)
        if (scale < 1) decoder.setTargetSize(
            (info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
    }

/** Shows only the first frame of an animation. */
private fun decodeOnOldSystem(context: Context, path: String, edge: Int): Drawable? {
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(path, options)
    options.inJustDecodeBounds = false
    options.inSampleSize = 1
    while (maxOf(options.outWidth, options.outHeight) / options.inSampleSize > edge) options.inSampleSize *= 2
    val stored = BitmapFactory.decodeFile(path, options) ?: return null
    val turn = Matrix()
    when (ExifInterface(path).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> turn.setScale(-1f, 1f)
        ExifInterface.ORIENTATION_ROTATE_180 -> turn.setRotate(180f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> turn.setScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> { turn.setRotate(90f); turn.postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_90 -> turn.setRotate(90f)
        ExifInterface.ORIENTATION_TRANSVERSE -> { turn.setRotate(-90f); turn.postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_270 -> turn.setRotate(270f)
    }
    val upright = if (turn.isIdentity) stored else
        Bitmap.createBitmap(stored, 0, 0, stored.width, stored.height, turn, true)
    return upright.toDrawable(context.resources)
}

/** Does nothing for a still image, or when the person turned animations off. */
internal fun Drawable.animate(run: Boolean) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P || this !is AnimatedImageDrawable) return
    if (run && ValueAnimator.areAnimatorsEnabled()) start() else stop()
}
