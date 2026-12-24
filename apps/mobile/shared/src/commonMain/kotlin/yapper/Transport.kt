package yapper

import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.plugins.HttpTimeout
import io.ktor.client.plugins.timeout
import io.ktor.client.plugins.websocket.WebSockets
import io.ktor.client.plugins.websocket.webSocket
import io.ktor.client.request.HttpRequestBuilder
import io.ktor.client.request.header
import io.ktor.client.request.prepareRequest
import io.ktor.client.request.request
import io.ktor.client.request.setBody
import io.ktor.client.statement.HttpResponse
import io.ktor.client.statement.bodyAsChannel
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.URLProtocol
import io.ktor.http.Url
import io.ktor.http.content.OutgoingContent
import io.ktor.http.contentType
import io.ktor.http.encodedPath
import io.ktor.http.isSuccess
import io.ktor.utils.io.ByteWriteChannel
import io.ktor.utils.io.readAvailable
import io.ktor.utils.io.writeFully
import io.ktor.websocket.Frame
import io.ktor.websocket.readText
import kotlinx.io.EOFException
import kotlinx.io.buffered
import kotlinx.io.files.Path
import kotlinx.io.files.SystemFileSystem
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

internal expect fun createHttpClient(configure: HttpClientConfig<*>.() -> Unit): HttpClient

internal val wire = Json { ignoreUnknownKeys = true; explicitNulls = false }

/** The server also ends a transfer that makes no progress for this long. */
private const val TRANSFER_IDLE_MS = 30_000L
private const val TRANSFER_MS = 2 * 60 * 60_000L
private const val CHUNK = 64 * 1024

internal const val SERVER_RESTART = "server_restart"

internal class ServerError(val code: String, val status: Int = 0) : Exception(code) {
    /** The server uses the same reply for a rejected account token and a missing permission. */
    val mayRejectToken get() = status == 401 || status == 403 && code == "access_denied"

    /** Password attempts wait up to 15 minutes, much longer than other limited requests. */
    fun forPassword() = if (status == 429) ServerError("sign_in_limited", status) else this
}

internal val Exception.errorCode get() = (this as? ServerError)?.code ?: "network_error"

internal fun serverOrigin(input: String, allowLoopback: Boolean): String {
    val text = input.trim()
    if (text.isEmpty() || text.any { it.isWhitespace() || it == '\\' }) throw ServerError("invalid_server")
    val url = runCatching { Url(if ("://" in text) text else "https://$text") }
        .getOrElse { throw ServerError("invalid_server") }
    val loopback = url.host in setOf("localhost", "127.0.0.1", "[::1]", "::1")
    if (url.host.isBlank() || url.user != null || url.password != null || url.encodedPath !in setOf("", "/") ||
        !url.parameters.isEmpty() || url.trailingQuery || url.fragment.isNotEmpty() || '#' in text ||
        (url.protocol != URLProtocol.HTTPS && !(allowLoopback && loopback && url.protocol == URLProtocol.HTTP))
    ) throw ServerError("invalid_server")
    val host = url.host.lowercase().let { if (':' in it && !it.startsWith("[")) "[$it]" else it }
    val port = if (url.port == url.protocol.defaultPort) "" else ":${url.port}"
    return "${url.protocol.name}://$host$port"
}

internal interface MobileTransport {
    suspend fun request(
        origin: String,
        path: String,
        payload: JsonElement? = null,
        cookie: String? = null,
        bearer: String? = null,
        methodOverride: HttpMethod? = null,
    ): Reply

    /** Sends the file at [file] and reports how much of it left the device. */
    suspend fun upload(origin: String, path: String, file: String, size: Long, cookie: String, bearer: String?,
                       progress: (Long) -> Unit)

    /** Writes the content to [file]. After a failure, the caller removes what arrived. */
    suspend fun download(origin: String, path: String, file: String, cookie: String, bearer: String?,
                         progress: (Long) -> Unit)

    suspend fun events(origin: String, ticket: String, event: suspend (Event) -> Unit)
    fun close()
}

internal data class Reply(val body: String, val cookies: List<String> = emptyList())

internal class Transport : MobileTransport {
    private val http = createHttpClient {
        followRedirects = false
        install(HttpTimeout) { requestTimeoutMillis = 12_000 }
        install(WebSockets)
    }

    override suspend fun request(
        origin: String,
        path: String,
        payload: JsonElement?,
        cookie: String?,
        bearer: String?,
        methodOverride: HttpMethod?,
    ): Reply {
        val response = http.request(origin + path) {
            method = methodOverride ?: if (payload == null) HttpMethod.Get else HttpMethod.Post
            identify(origin, cookie, bearer)
            if (payload != null) {
                contentType(ContentType.Application.Json)
                setBody(payload.toString())
            }
        }
        val body = response.bodyAsText()
        if (!response.status.isSuccess()) throw refusal(response, body)
        return Reply(body, response.headers.getAll(HttpHeaders.SetCookie).orEmpty())
    }

    private fun HttpRequestBuilder.identify(origin: String, cookie: String?, bearer: String?) {
        header(HttpHeaders.Origin, origin)
        if (cookie != null) header(HttpHeaders.Cookie, cookie)
        if (bearer != null) header(HttpHeaders.Authorization, "Bearer $bearer")
    }

    private fun refusal(response: HttpResponse, body: String): ServerError {
        val code = runCatching { wire.parseToJsonElement(body).jsonObject["code"]?.jsonPrimitive?.content }.getOrNull()
        return ServerError(code ?: "service_unavailable", response.status.value)
    }

    private fun HttpRequestBuilder.transfer() = timeout {
        requestTimeoutMillis = TRANSFER_MS
        socketTimeoutMillis = TRANSFER_IDLE_MS
    }

    override suspend fun upload(origin: String, path: String, file: String, size: Long, cookie: String,
                                bearer: String?, progress: (Long) -> Unit) {
        val response = http.request(origin + path) {
            method = HttpMethod.Put
            identify(origin, cookie, bearer)
            transfer()
            setBody(FileContent(file, size, progress))
        }
        val body = response.bodyAsText()
        if (!response.status.isSuccess()) throw refusal(response, body)
    }

    override suspend fun download(origin: String, path: String, file: String, cookie: String, bearer: String?,
                                  progress: (Long) -> Unit) {
        http.prepareRequest(origin + path) {
            identify(origin, cookie, bearer)
            transfer()
        }.execute { response ->
            if (!response.status.isSuccess()) throw refusal(response, response.bodyAsText())
            val content = response.bodyAsChannel()
            val buffer = ByteArray(CHUNK)
            var received = 0L
            SystemFileSystem.sink(Path(file)).buffered().use { target ->
                while (true) {
                    val count = content.readAvailable(buffer)
                    if (count < 0) break
                    target.write(buffer, 0, count)
                    received += count
                    progress(received)
                }
            }
        }
    }

    override suspend fun events(origin: String, ticket: String, event: suspend (Event) -> Unit) {
        val address = origin.replaceFirst("http", "ws") + "/api/v1/events"
        http.webSocket(address, request = {
            header(HttpHeaders.Origin, origin)
            header(HttpHeaders.SecWebSocketProtocol, "yapper.v1, yapper.ticket.$ticket")
        }) {
            for (frame in incoming) {
                val data = (frame as? Frame.Text)?.readText() ?: continue
                val envelope = runCatching { wire.decodeFromString<Event>(data) }.getOrNull()
                if (envelope?.version == 1) event(envelope)
            }
            when (closeReason.await()?.code?.toInt()) {
                4001 -> throw ServerError("kicked", 403)
                1012 -> throw ServerError(SERVER_RESTART)
            }
        }
    }

    override fun close() = http.close()
}

private class FileContent(private val file: String, private val size: Long, private val progress: (Long) -> Unit) :
    OutgoingContent.WriteChannelContent() {
    override val contentLength = size
    override val contentType = ContentType.Application.OctetStream

    override suspend fun writeTo(channel: ByteWriteChannel) {
        val buffer = ByteArray(CHUNK)
        var sent = 0L
        SystemFileSystem.source(Path(file)).buffered().use { source ->
            while (sent < size) {
                val count = source.readAtMostTo(buffer, 0, minOf(size - sent, CHUNK.toLong()).toInt())
                if (count < 0) throw EOFException("The file is shorter than announced")
                channel.writeFully(buffer, 0, count)
                sent += count
                progress(sent)
            }
        }
    }
}
