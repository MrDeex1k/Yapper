package yapper

import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.engine.okhttp.OkHttp
import java.util.concurrent.TimeUnit

internal actual fun createHttpClient(configure: HttpClientConfig<*>.() -> Unit): HttpClient =
    HttpClient(OkHttp) {
        configure()
        // OkHttp answers and sends WebSocket pings itself, so Ktor's own option has no effect here.
        engine { config { pingInterval(20, TimeUnit.SECONDS) } }
    }
