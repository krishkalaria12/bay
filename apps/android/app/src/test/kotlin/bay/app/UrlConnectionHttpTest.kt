package bay.app

import bay.core.HttpRequest
import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class UrlConnectionHttpTest {
    @Test
    fun onlyLinkProbesSkipBodiesWhenFollowingRedirects() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/start") { exchange ->
            exchange.responseHeaders.add("Location", "/end")
            exchange.sendResponseHeaders(302, -1)
            exchange.close()
        }
        server.createContext("/end") { exchange ->
            exchange.sendResponseHeaders(200, 4)
            exchange.responseBody.use { it.write("page".toByteArray()) }
        }
        server.start()
        try {
            val base = "http://127.0.0.1:${server.address.port}"
            val request = HttpRequest("GET", "$base/start", emptyMap(), null, true, 5_000u)
            val probe = UrlConnectionHttp(readBody = false)
            val first = probe.send(request.copy(followRedirects = false))
            assertEquals(302, first.status.toInt())
            assertEquals("/end", first.headers["location"])
            val final = probe.send(request)
            assertEquals(200, final.status.toInt())
            assertEquals("$base/end", final.url)
            assertEquals(0, final.body.size)
            assertEquals("page", UrlConnectionHttp().send(request).body.decodeToString())
        } finally {
            server.stop(0)
        }
    }
}
