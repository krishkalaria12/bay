package bay.app

import bay.core.HttpException
import bay.core.HttpRequest
import com.sun.net.httpserver.HttpExchange
import com.sun.net.httpserver.HttpServer
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class UrlConnectionHttpTest {
    @Test
    fun followsRedirectDespiteTruncatedBody() = runBlocking {
        // A partial chunk makes a body read fail even on JVMs that tolerate a short Content-Length.
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            server.soTimeout = 5_000
            launch(Dispatchers.IO) {
                fun respond(response: String) {
                    server.accept().use { socket ->
                        socket.soTimeout = 5_000
                        val input = socket.getInputStream().bufferedReader()
                        while (!input.readLine().isNullOrEmpty()) { /* consume request headers */ }
                        socket.getOutputStream().write(response.toByteArray())
                    }
                }
                val redirect = "HTTP/1.1 302 Found\r\nLocation: /end\r\nConnection: close\r\n" +
                    "Transfer-Encoding: chunked\r\n\r\n8\r\npart"
                respond(redirect)
                respond(redirect)
                respond("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npage")
            }
            val base = "http://127.0.0.1:${server.localPort}"
            val request = request("$base/start")
            val client = UrlConnectionHttp()
            val failure = runCatching { client.send(request.copy(followRedirects = false)) }.exceptionOrNull()
            assertEquals(HttpException.Offline::class.java, failure?.javaClass)
            val final = client.send(request)
            assertEquals("$base/end", final.url)
            assertEquals("page", final.body.decodeToString())
        }
    }

    @Test
    fun keepsRedirectBodiesWhenNotFollowing() = withServer { base ->
        val client = UrlConnectionHttp()
        val first = client.send(request("$base/start").copy(followRedirects = false))
        assertEquals(302, first.status.toInt())
        assertEquals("moved", first.body.decodeToString())
        val missing = client.send(request("$base/missing"))
        assertEquals(302, missing.status.toInt())
        assertEquals("no location", missing.body.decodeToString())
        val limit = client.send(request("$base/hop/0"))
        assertEquals(302, limit.status.toInt())
        assertEquals("$base/hop/20", limit.url)
        assertEquals("hop 20", limit.body.decodeToString())
    }

    @Test
    fun onlyLinkProbesSkipFinalBodies() = withServer { base ->
        val request = request("$base/start")
        val probe = UrlConnectionHttp(readBody = false)
        val first = probe.send(request.copy(followRedirects = false))
        assertEquals(302, first.status.toInt())
        assertEquals("/end", first.headers["location"])
        assertEquals(0, first.body.size)
        val final = probe.send(request)
        assertEquals(200, final.status.toInt())
        assertEquals("$base/end", final.url)
        assertEquals(0, final.body.size)
        assertEquals("page", UrlConnectionHttp().send(request).body.decodeToString())
    }

    @Test
    fun keepsErrorBodyAfterRedirect() = withServer { base ->
        val response = UrlConnectionHttp().send(request("$base/fail"))
        assertEquals(404, response.status.toInt())
        assertEquals("missing", response.body.decodeToString())
    }

    @Test
    fun redirectsRewriteOrReplayPost() = withServer { base ->
        val client = UrlConnectionHttp()
        for (status in listOf(301, 302, 303, 307, 308)) {
            val post = request("$base/post/$status").copy(method = "POST", body = "data".toByteArray())
            val expected = if (status == 307 || status == 308) "POST:data" else "GET:"
            assertEquals("redirect $status", expected, client.send(post).body.decodeToString())
        }
    }

    private fun request(url: String) = HttpRequest("GET", url, emptyMap(), null, true, 5_000u)

    private fun withServer(test: suspend (String) -> Unit) = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/start") { it.reply(302, "moved", "/end") }
        server.createContext("/missing") { it.reply(302, "no location") }
        server.createContext("/hop/") {
            val hop = it.requestURI.path.substringAfterLast('/').toInt()
            it.reply(302, "hop $hop", "/hop/${hop + 1}")
        }
        server.createContext("/end") { it.reply(200, "page") }
        server.createContext("/fail") { it.reply(302, "moved", "/error") }
        server.createContext("/error") { it.reply(404, "missing") }
        server.createContext("/post/") {
            it.requestBody.close()
            it.reply(it.requestURI.path.substringAfterLast('/').toInt(), "moved", "/echo")
        }
        server.createContext("/echo") {
            it.reply(200, "${it.requestMethod}:${it.requestBody.readBytes().decodeToString()}")
        }
        server.start()
        try {
            test("http://127.0.0.1:${server.address.port}")
        } finally {
            server.stop(0)
        }
    }

    private fun HttpExchange.reply(status: Int, body: String, location: String? = null) {
        if (location != null) responseHeaders.add("Location", location)
        val bytes = body.toByteArray()
        sendResponseHeaders(status, bytes.size.toLong())
        responseBody.use { it.write(bytes) }
    }
}
