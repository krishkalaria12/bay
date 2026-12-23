package bay.app

import android.content.Context
import android.net.Uri
import bay.engine.Engine
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject

/** Replace only the disposable lab store, before the Activity opens it. */
fun seedSession(context: Context, origin: String, count: Int = 15) {
    check(BuildConfig.BAY_LAB && context.packageName == "in.krishkalaria.bay.mobile.native.lab")
    require(Uri.parse(origin).host == "127.0.0.1" && count > 0)
    val tabs = JSONArray()
    for (i in 1..count + 1) {
        Engine.discardTabState(context, "bay-$i")
        val space = if (i <= count) "personal" else "work"
        tabs.put(JSONObject().put("id", "bay-$i").put("spaceId", space).put("title", "Entry $i")
            .put("url", "$origin/$i").put("createdAt", i).put("lastVisit", i))
    }
    val store = JSONObject()
        .put("version", 2)
        .put("spaces", JSONArray("""[{"id":"personal","name":"Personal"},{"id":"work","name":"Work"}]"""))
        .put("tabs", tabs).put("activeSpaceId", "personal").put("activeTabId", "bay-$count")
        .put("activeTabIds", JSONObject().put("personal", "bay-$count").put("work", "bay-${count + 1}"))
        .put("preferences", JSONObject().put("welcomed", true).put("openSearchOnLaunch", false))
    File(context.filesDir, "browser.json").writeText(store.toString())
}

fun withFixture(page: String, block: (String) -> Unit) {
    val body = page.toByteArray()
    ServerSocket(0, 16, InetAddress.getByName("127.0.0.1")).use { server ->
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val client = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    // Speculative connections can close before sending an HTTP request.
                    runCatching {
                        client.use {
                            it.soTimeout = 5000
                            val input = it.getInputStream().bufferedReader()
                            while (!input.readLine().isNullOrEmpty()) Unit
                            val headers = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n" +
                                "Cache-Control: no-store\r\nConnection: close\r\nContent-Length: ${body.size}\r\n\r\n"
                            it.getOutputStream().apply { write(headers.toByteArray()); write(body) }
                        }
                    }
                }
            }
        }
        block("http://127.0.0.1:${server.localPort}")
    }
}
