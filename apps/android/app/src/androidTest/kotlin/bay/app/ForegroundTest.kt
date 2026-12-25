package bay.app

import android.os.Build
import android.os.Debug
import android.view.Choreographer
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.statusBars
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.BrowserModel
import bay.app.browser.PagesHost
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import bay.app.browser.activate
import bay.app.browser.navigate
import bay.app.browser.refreshMounted
import bay.app.browser.switchSpace
import bay.app.browser.view

@RunWith(AndroidJUnit4::class)
class ForegroundTest {
    @Test
    fun matchedSessions() {
        assumeTrue(BuildConfig.BAY_LAB)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val page = instrumentation.context.assets.open("fixture.html").bufferedReader().use { it.readText() }
        withFixture(page) { origin ->
            val modes = listOf("minimal", "full")
            for (run in 1..2) {
                for (mode in if (run == 1) modes else modes.reversed()) {
                    seedSession(context, origin, 2)
                    ActivityScenario.launch(MainActivity::class.java).use { session ->
                        lateinit var activity: MainActivity
                        session.onActivity { activity = it }
                        val rows = runBlocking {
                            withTimeout(90_000) { withContext(Dispatchers.Main) { measure(activity, origin, mode, run) } }
                        }
                        File(context.filesDir, "frames-$mode-$run.json").writeText(rows.toString())
                        // Long frame sequences exceed logcat's single-record limit, especially on slower devices.
                        for (i in 0 until rows.length()) {
                            rows.getJSONObject(i).toString().chunked(3000).forEachIndexed { index, chunk ->
                                android.util.Log.i("BayBenchmark", "BAY_BENCH_CHUNK $mode-$run-$i $index $chunk")
                            }
                        }
                    }
                }
            }
        }
    }

    private suspend fun BrowserModel.waitForPage(path: String, scrolled: Boolean = false) {
        val y = if (scrolled) 1536 else 0
        val script = "return location.pathname === '/$path' && !!document.getElementById('entry-250') && scrollY >= $y"
        repeat(300) {
            val tab = activeTab
            if (tab != null && mounted.firstOrNull() == tab.id &&
                runCatching { view(tab).evaluate(script) }.getOrNull() == "true"
            ) return
            delay(50)
        }
        error("Did not see the expected page /$path in ${app.activeTabId} (mounted $mounted, url ${activeNavigation.url})")
    }

    private suspend fun measure(activity: MainActivity, origin: String, mode: String, run: Int): JSONArray {
        val browser = activity.browser
        val app = browser.app
        check(app.tabs.map { it.id } == listOf("bay-1", "bay-2") && app.activeTabId == "bay-2")
        if (mode == "minimal") {
            activity.setContent {
                val top = WindowInsets.statusBars.getTop(LocalDensity.current)
                PagesHost(browser, true, Modifier.fillMaxSize(), topInset = top, header = Color.White)
            }
        }
        browser.refreshMounted()
        browser.waitForPage("2")
        val rows = JSONArray()
        for (phase in listOf("cold", "warm")) {
            for (scenario in listOf("load", "scroll", "tabs", "spaces")) {
                val clock = FrameClock()
                val choreographer = Choreographer.getInstance()
                choreographer.postFrameCallback(clock)
                try {
                    delay(50)
                    val path = when (scenario) {
                        "load" -> {
                            browser.navigate("bay-2", "$origin/$phase")
                            phase
                        }
                        "scroll" -> {
                            browser.view(checkNotNull(browser.activeTab)).evaluate("""
                                let n=0; function frame(){ scrollTo(0, n++ * 32); if(n<=48) requestAnimationFrame(frame) }
                                requestAnimationFrame(frame)
                            """.trimIndent())
                            phase
                        }
                        "tabs" -> { browser.activate("bay-1"); "1" }
                        else -> { browser.switchSpace("work"); "3" }
                    }
                    delay(1050)
                    browser.waitForPage(path, scrolled = scenario == "scroll")
                    // Keep the original slow frames, extending the sample only when a device falls below ten.
                    withTimeout(5_000) { while (clock.frames.length() < 10) delay(16) }
                } finally {
                    choreographer.removeFrameCallback(clock)
                }
                check(clock.frames.length() >= 10)
                rows.put(JSONObject()
                    .put("platform", "android").put("device", Build.MODEL).put("os", Build.VERSION.RELEASE)
                    .put("build", BuildConfig.VERSION_NAME).put("refreshHz", activity.window.decorView.display.refreshRate)
                    .put("scenario", scenario).put("mode", mode).put("phase", phase).put("run", run)
                    .put("framesMs", clock.frames).put("memoryKind", "PSS").put("memoryBytes", Debug.getPss() * 1024))
            }
            browser.switchSpace("personal")
            browser.activate("bay-2")
            browser.waitForPage(phase)
        }
        return rows
    }

    private class FrameClock : Choreographer.FrameCallback {
        val frames = JSONArray()
        private var previous = 0L
        override fun doFrame(time: Long) {
            // A busy emulator can deliver more than one callback for the same vsync.
            // Only a new display timestamp completes an interval. Keep every slow frame.
            check(time >= previous) { "Frame clock moved backwards" }
            if (time != previous) {
                if (previous > 0) frames.put((time - previous) / 1e6)
                previous = time
            }
            Choreographer.getInstance().postFrameCallback(this)
        }
    }
}
