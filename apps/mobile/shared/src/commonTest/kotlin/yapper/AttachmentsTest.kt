package yapper

import io.ktor.http.HttpMethod
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.io.buffered
import kotlinx.io.files.Path
import kotlinx.io.files.SystemFileSystem
import kotlinx.io.readByteArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

@OptIn(ExperimentalCoroutinesApi::class)
class AttachmentsTest {
    private class FileServer : MobileTransport {
        val payloads = mutableListOf<Pair<String, JsonElement>>()
        var uploading = 0
        var holdUpload: CompletableDeferred<Unit>? = null
        var uploadError: Exception? = null
        var loseReply = false
        val content = mutableMapOf<String, ByteArray>()
        var downloads = 0
        private var reserved = 0
        fun sent(suffix: String) = payloads.filter { it.first.endsWith(suffix) }.map { it.second.jsonObject }

        override suspend fun request(origin: String, path: String, payload: JsonElement?, cookie: String?,
                                     bearer: String?, methodOverride: HttpMethod?): Reply {
            if (payload != null) payloads += path to payload
            return when {
                path == "/api/v1/state" -> Reply("""{"name":"Yapper","configured":true,"openAdmission":true}""")
                path == "/api/v1/me" -> Reply("""{"participant":{"id":"user-1","nickname":"Friend","role":"owner"},
                    "channels":[{"id":"general","name":"general","kind":"text"},{"id":"other","name":"other","kind":"text"}]}""")
                path == "/api/v1/events/ticket" -> Reply("""{"ticket":"dummy"}""")
                "/timeline?" in path -> Reply("""{"messages":[],"before":0,"revision":0}""")
                "/changes?" in path -> Reply("""{"changes":[]}""")
                path == "/api/v1/attachments" -> {
                    val file = payload!!.jsonObject
                    Reply("""{"id":"file-${++reserved}","name":${file["name"]},"size":${file["size"]}}""")
                }
                path.endsWith("/messages") -> {
                    if (loseReply) error("Response lost after commit")
                    Reply("{}")
                }
                path == "/api/v1/attachment-storage" ->
                    Reply("""{"limitBytes":5368709120,"usedBytes":1610612736}""")
                else -> Reply("{}")
            }
        }

        override suspend fun upload(origin: String, path: String, file: String, size: Long, cookie: String,
                                    bearer: String?, progress: (Long) -> Unit) {
            uploading++
            try {
                progress(size / 2)
                holdUpload?.await()
                uploadError?.let { throw it }
                content[path] = SystemFileSystem.source(Path(file)).buffered().use { it.readByteArray() }
            } finally { uploading-- }
        }

        override suspend fun download(origin: String, path: String, file: String, cookie: String, bearer: String?,
                                      progress: (Long) -> Unit) {
            downloads++
            SystemFileSystem.sink(Path(file)).buffered().use { it.write(content.getValue(path)) }
        }

        override suspend fun events(origin: String, ticket: String, event: suspend (Event) -> Unit) {
            event(Event(1, "ready"))
            awaitCancellation()
        }
        override fun close() = Unit
    }

    private fun check(work: TestScope.(FileServer, MobileClient) -> Unit) = runTest {
        val server = FileServer()
        val store = MemoryStore().apply { saveSecret("guest:https://voice.example", "guest-secret") }
        val client = MobileClient(store, false, server, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect("https://voice.example")
            runCurrent()
            work(server, client)
        } finally { client.dispose() }
    }

    private fun MobileClient.pick(vararg contents: String): List<String> {
        val keys = addFiles(contents.mapIndexed { index, text -> PickedFile("file$index.txt", text.length.toLong()) })
        keys.zip(contents).forEach { (key, text) -> provideFile(key, write(text)) }
        return keys
    }

    private fun MobileClient.write(text: String) = newLocalFile().also { path ->
        SystemFileSystem.sink(Path(path)).buffered().use { it.write(text.encodeToByteArray()) }
    }

    @Test
    fun aMessageCarriesItsFilesAndARetryKeepsItsIdentity() = check { server, client ->
        client.pick("one", "two")
        assertFalse(canSend("Hello", client.state.files), "still uploading")
        runCurrent()
        assertEquals(listOf<String?>("file-1", "file-2"), client.state.files.map { it.id })
        assertTrue(canSend("", client.state.files))
        server.loseReply = true
        client.send("") { error("The reply was lost") }
        runCurrent()
        assertEquals(2, client.state.files.size)
        server.loseReply = false
        var completed = false
        client.send("") { completed = it }
        runCurrent()
        assertTrue(completed)
        assertEquals(emptyList(), client.state.files)
        val (first, second) = server.sent("/messages")
        assertEquals(first, second)
        assertEquals(listOf("file-1", "file-2"), first.getValue("attachments").jsonArray.map { it.jsonPrimitive.content })

        // The same text with other files is another message.
        client.pick("three")
        runCurrent()
        client.send("") { }
        runCurrent()
        assertNotEquals(first["requestId"], server.sent("/messages").last()["requestId"])
    }

    @Test
    fun onlyTwoFilesAreOnTheirWayAtOnceAndTheFifthIsLeftOut() = check { server, client ->
        server.holdUpload = CompletableDeferred()
        assertEquals(4, client.pick("1", "2", "3", "4", "5").size)
        assertEquals("tooManyFiles", client.state.error)
        runCurrent()
        assertEquals(2, server.uploading)
        server.holdUpload!!.complete(Unit)
        runCurrent()
        assertTrue(client.state.files.all { it.id != null })
    }

    @Test
    fun aFailedUploadCanBeRetriedWithANewReservation() = check { server, client ->
        server.uploadError = IllegalStateException("Connection lost")
        val (key) = client.pick("content")
        runCurrent()
        assertEquals("network_error", client.state.files.single().error)
        assertTrue(client.state.files.single().canRetry)
        assertEquals(1, server.sent("/file-1/delete").size)
        server.uploadError = null
        client.retryFile(key)
        runCurrent()
        assertEquals("file-2", client.state.files.single().id)
        assertEquals("content", server.content.getValue("/api/v1/attachments/file-2/content").decodeToString())
    }

    @Test
    fun filesThatCannotBeSentSayWhy() = check { server, client ->
        val (large, missing) = client.addFiles(
            listOf(PickedFile("film.mov", MAX_FILE_BYTES + 1), PickedFile("gone.txt", 0)),
        )
        assertEquals("attachment_too_large", client.state.files.first().error)
        client.provideFile(missing, client.newLocalFile())
        assertEquals("fileUnreadable", client.state.files.last().error)
        assertFalse(client.state.files.any { it.canRetry })
        server.uploadError = ServerError("invalid_image", 400)
        client.removeFile(large)
        client.pick("broken")
        runCurrent()
        assertEquals("invalid_image", client.state.files.last().error)
        assertFalse(client.state.files.last().canRetry)
    }

    @Test
    fun aRemovedFileStopsAndAnotherChannelKeepsItsOwn() = check { server, client ->
        server.holdUpload = CompletableDeferred()
        val (first, second) = client.pick("one", "two")
        runCurrent()
        assertEquals(1, client.state.files.first().sentBytes)
        client.removeFile(first)
        runCurrent()
        assertEquals(1, server.uploading)
        assertEquals(1, server.sent("/file-1/delete").size)
        val channels = client.state.membership!!.channels
        client.select(channels.last())
        assertEquals(emptyList(), client.state.files)
        server.holdUpload!!.complete(Unit)
        runCurrent()
        client.select(channels.first())
        assertEquals("file-2", client.state.files.single().id)
        client.removeFile(second)
        runCurrent()
        assertEquals(1, server.sent("/file-2/delete").size)
        client.provideFile(second, client.write("late"))
        assertEquals(emptyList(), client.state.files)
    }

    @Test
    fun downloadsKeepTheNameAndImagesAreReadOnce() = check { server, client ->
        server.content["/api/v1/attachments/a/content"] = "content".encodeToByteArray()
        var path: String? = null
        client.download(Attachment("a", "Umowa 1.pdf", 7)) { path = it }
        assertEquals(setOf("a"), client.state.downloads.keys)
        runCurrent()
        assertEquals("Umowa 1.pdf", Path(path!!).name)
        assertEquals(emptyMap(), client.state.downloads)
        client.removeDownload(path!!)
        assertFalse(SystemFileSystem.exists(Path(path!!).parent!!))

        // A shorter file than announced is a failure.
        client.download(Attachment("a", "../..", 8)) { path = it }
        runCurrent()
        assertNull(path)
        assertEquals("network_error", client.state.error)
    }

    @Test
    fun imagesStayOnlyForTheSession() = runTest {
        val server = FileServer()
        server.content["/api/v1/attachments/a/content"] = "content".encodeToByteArray()
        val store = MemoryStore().apply { saveSecret("guest:https://voice.example", "guest-secret") }
        val client = MobileClient(store, false, server, StandardTestDispatcher(testScheduler)) { testScheduler.currentTime }
        try {
            client.connect("https://voice.example")
            runCurrent()
            val image = Attachment("a", "a.png", 7, AttachmentImage("image/png", 1, 1))
            val path = client.image(image)!!
            assertEquals(path, client.image(image))
            assertEquals(1, server.downloads)
            client.switchServer()
            runCurrent()
            assertFalse(SystemFileSystem.exists(Path(path)))
        } finally { client.dispose() }
    }

    @Test
    fun theOwnerSetsTheSpaceForFiles() = check { server, client ->
        assertTrue("fileStorage" in staffSections("owner"))
        assertFalse("fileStorage" in staffSections("moderator"))
        var page: StaffPage? = null
        client.staffPage("fileStorage", "", "pl") { page = it }
        runCurrent()
        val item = page!!.items.single()
        assertEquals("Zajęte: 1,5 GB / 5 GB", item.title)
        val option = item.actions.single()
        assertEquals("5", option.fields.single().value)
        val errors = mutableListOf<String?>()
        client.applyStaff(option, listOf("lots")) { errors += it.error }
        client.applyStaff(option, listOf("0,5")) { errors += it.error }
        runCurrent()
        assertEquals(listOf("fileStorageInvalid", null), errors)
        assertEquals("536870912", server.sent("/attachment-storage").single().getValue("limitBytes").jsonPrimitive.content)
    }

    @Test
    fun sizesReadTheSameInAllClients() {
        assertEquals("0 B", fileSize(0, "en"))
        assertEquals("1 KB", fileSize(1024, "en"))
        assertEquals("1.5 KB", fileSize(1536, "en"))
        assertEquals("1,5 KB", fileSize(1536, "pl"))
        assertEquals("100 MB", fileSize(MAX_FILE_BYTES, "en"))
        assertNull(storageLimit("-1"))
        assertNull(storageLimit("NaN"))
        assertEquals(0, storageLimit("0"))
    }

    @Test
    fun onlyAMessageWithFilesCanLoseItsText() {
        val message = Message("m", "a", "A", "Hello", 1, 1, bodyRevision = 0)
        assertFalse(canSaveEdit(message, " "))
        assertTrue(canSaveEdit(message.copy(attachments = listOf(Attachment("a", "a.txt", 1))), " "))
    }
}
