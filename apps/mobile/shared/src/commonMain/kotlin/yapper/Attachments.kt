package yapper

import io.ktor.utils.io.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.io.files.Path
import kotlinx.io.files.SystemFileSystem
import kotlinx.serialization.Serializable
import kotlin.math.floor
import kotlin.uuid.Uuid

const val MAX_FILES = 4
const val MAX_FILE_BYTES = 100L * 1024 * 1024
private const val KEPT_IMAGE_BYTES = 64L * 1024 * 1024

@Serializable
data class AttachmentImage(val type: String, val width: Int, val height: Int)

/** A file in a message. Only images that every client can show have an [image]. */
@Serializable
data class Attachment(val id: String, val name: String, val size: Long, val image: AttachmentImage? = null)

/** A file that the person chose, before its content is read. The size is 0 if the system does not know it. */
data class PickedFile(val name: String, val size: Long)

/** A file being added to a message. Only a ready one has an [id] that a message can carry. */
data class DraftFile(
    val key: String,
    val name: String,
    val size: Long,
    val id: String? = null,
    val sentBytes: Long = 0,
    val error: String? = null,
    /** The app's own copy of the content, which it keeps until the upload succeeds. */
    internal val path: String? = null,
) {
    /** A retry cannot help a file that the server refuses for what it is, or one that could not be read. */
    val canRetry get() = path != null && error != null && error !in setOf("attachment_too_large", "invalid_image")
    val progress get() = if (size > 0) (sentBytes.toFloat() / size).coerceIn(0f, 1f) else 0f
}

fun canSend(body: String, files: List<DraftFile>): Boolean =
    (validMessage(body) || files.isNotEmpty() && body.isBlank()) && files.all { it.id != null }

/** A message with files can lose its text, but another message cannot. */
fun canSaveEdit(message: Message, body: String): Boolean =
    validMessage(body) || message.attachments.isNotEmpty() && body.isBlank()

fun fileSize(bytes: Long, locale: String): String {
    val units = listOf("B", "KB", "MB", "GB", "TB")
    var unit = 0
    var whole = bytes
    while (whole >= 1024 && unit < units.lastIndex) {
        whole /= 1024
        unit++
    }
    val tenths = floor(bytes.toDouble() / (1L shl (10 * unit)) * 10 + 0.5).toLong()
    val fraction = if (tenths % 10 == 0L) "" else (if (locale == "pl") "," else ".") + tenths % 10
    return "${tenths / 10}$fraction ${units[unit]}"
}

/** Temporary copies of files. They never outlive the session that needed them. */
internal class LocalFiles(cache: Path) {
    private val directory = Path(cache, "attachments")
    /** Ordered from the least to the most recently shown image. */
    private val images = LinkedHashMap<String, Long>()

    init { clear() }

    fun clear() {
        images.clear()
        list(directory).forEach { entry ->
            list(entry).forEach { remove(it.toString()) }
            remove(entry.toString())
        }
    }

    private fun list(path: Path) = runCatching { SystemFileSystem.list(path) }.getOrDefault(emptyList())

    /** A failure shows up when the app writes to the file. */
    private fun makeDirectory(path: Path) {
        val _ = runCatching { SystemFileSystem.createDirectories(path) }
    }

    fun create(): String {
        makeDirectory(directory)
        return Path(directory, Uuid.random().toString()).toString()
    }

    /** Keeps the name of the file, because the system shows it when the person chooses a place for it. */
    fun createNamed(name: String): String {
        val parent = Path(create())
        makeDirectory(parent)
        val safe = name.replace('/', '_').takeUnless { it in setOf("", ".", "..") } ?: "file"
        return Path(parent, safe).toString()
    }

    fun remove(path: String) {
        val _ = runCatching { SystemFileSystem.delete(Path(path), mustExist = false) }
    }

    /** Also removes the directory that [createNamed] made for the file. */
    fun removeNamed(path: String) {
        remove(path)
        Path(path).parent?.takeIf { it.parent == directory }?.let { remove(it.toString()) }
    }

    fun size(path: String): Long? = SystemFileSystem.metadataOrNull(Path(path))?.takeIf { it.isRegularFile }?.size

    private fun imagePath(id: String) = Path(directory, "image-$id").toString()

    fun image(id: String): String? {
        val bytes = images.remove(id) ?: return null
        // The system can empty the cache of an app at any time.
        return imagePath(id).takeIf { size(it) == bytes }?.also { images[id] = bytes }
    }

    fun keepImage(id: String, path: String): String {
        val target = imagePath(id)
        SystemFileSystem.atomicMove(Path(path), Path(target))
        images[id] = size(target) ?: 0
        while (images.size > 1 && images.values.sum() > KEPT_IMAGE_BYTES) {
            val oldest = images.keys.first()
            images.remove(oldest)
            remove(imagePath(oldest))
        }
        return target
    }
}

/** What the drafts need from the server. It belongs to the session in which the upload started. */
internal interface Uploads {
    suspend fun reserve(name: String, size: Long): String
    suspend fun send(id: String, path: String, size: Long, progress: (Long) -> Unit)
    /** The server removes the file after a day even if this fails. */
    fun discard(id: String)
}

/** Files by the draft that they belong to. A person can open another channel while they are on their way. */
internal class FileDrafts(
    private val scope: CoroutineScope,
    private val local: LocalFiles,
    private val changed: () -> Unit,
) {
    private val drafts = mutableMapOf<String, List<DraftFile>>()
    private val jobs = mutableMapOf<String, Job>()
    // The server allows three uploads at once. One stays free for another device.
    private val limit = Semaphore(2)

    fun of(draft: String) = drafts[draft].orEmpty()

    /** Adds the files that fit into the message. */
    fun add(draft: String, chosen: List<PickedFile>): List<DraftFile> {
        val added = chosen.take((MAX_FILES - of(draft).size).coerceAtLeast(0)).map {
            DraftFile(Uuid.random().toString(), it.name, it.size,
                error = if (it.size > MAX_FILE_BYTES) "attachment_too_large" else null)
        }
        if (added.isNotEmpty()) set(draft, of(draft) + added)
        return added
    }

    private fun set(draft: String, files: List<DraftFile>) {
        if (files.isEmpty()) drafts.remove(draft) else drafts[draft] = files
        changed()
    }

    private fun find(key: String) = drafts.values.firstNotNullOfOrNull { files -> files.find { it.key == key } }

    /** Leaves out a file that was removed meanwhile. */
    private fun update(key: String, change: DraftFile.() -> DraftFile): Boolean {
        val draft = drafts.entries.find { (_, files) -> files.any { it.key == key } }?.key ?: return false
        set(draft, of(draft).map { if (it.key == key) it.change() else it })
        return true
    }

    /** Takes over the file at [path]. */
    fun provide(key: String, path: String, uploads: Uploads) {
        val size = local.size(path)
        val problem = when {
            size == null -> "fileUnreadable"
            size > MAX_FILE_BYTES -> "attachment_too_large"
            else -> null
        }
        val kept = update(key) { copy(size = size ?: this.size, error = problem, path = path.takeIf { problem == null }) }
        if (!kept || problem != null) local.remove(path) else upload(key, uploads)
    }

    fun fail(key: String) { update(key) { copy(error = "fileUnreadable") } }

    fun retry(key: String, uploads: Uploads) {
        if (find(key)?.canRetry != true) return
        update(key) { copy(error = null) }
        upload(key, uploads)
    }

    private fun upload(key: String, uploads: Uploads) {
        val file = find(key) ?: return
        val path = file.path ?: return
        jobs[key] = scope.launch {
            var id: String? = null
            try {
                limit.withPermit {
                    val reserved = uploads.reserve(file.name, file.size).also { id = it }
                    uploads.send(reserved, path, file.size) { sent ->
                        scope.launch { if (find(key)?.let { it.id == null && it.error == null } == true) update(key) { copy(sentBytes = sent) } }
                    }
                }
                if (update(key) { copy(id = id, sentBytes = size, path = null) }) id = null
                local.remove(path)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                update(key) { copy(error = failure.errorCode, sentBytes = 0) }
            } finally {
                id?.let(uploads::discard)
            }
        }.also { job -> job.invokeOnCompletion { if (jobs[key] === job) jobs.remove(key) } }
    }

    fun remove(key: String, uploads: Uploads) {
        val file = find(key) ?: return
        val draft = drafts.entries.first { file in it.value }.key
        set(draft, of(draft) - file)
        jobs.remove(key)?.cancel()
        file.path?.let(local::remove)
        file.id?.let(uploads::discard)
    }

    /** The message carries these files now. */
    fun sent(draft: String, ids: List<String>) = set(draft, of(draft).filter { it.id !in ids })

    fun clear() {
        jobs.values.toList().forEach(Job::cancel)
        jobs.clear()
        drafts.clear()
    }
}
