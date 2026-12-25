package bay.app

import android.animation.ValueAnimator
import android.os.Build
import android.os.SystemClock
import android.view.Choreographer
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.LabCard
import bay.app.browser.Overlay
import java.io.File
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import bay.app.browser.search
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Use the display's Choreographer and real input events, without a Compose test clock. */
@RunWith(AndroidJUnit4::class)
class MotionTest {
    @Test
    fun lastRowMotion() {
        assumeTrue(BuildConfig.BAY_LAB)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val page = instrumentation.context.assets.open("fixture.html").bufferedReader().use { it.readText() }
        withFixture(page) { origin ->
            seedSession(context, origin)
            ActivityScenario.launch(MainActivity::class.java).use { session ->
                lateinit var activity: MainActivity
                session.onActivity { activity = it }
                val reports = runBlocking {
                    withTimeout(45_000) { withContext(Dispatchers.Main) { Capture(activity).run() } }
                }
                for (report in reports) {
                    val scenario = report.getString("scenario")
                    val json = report.toString()
                    File(context.filesDir, "motion-$scenario.json").writeText(json)
                    // Full traces can exceed logcat's record limit.
                    json.chunked(3000).forEachIndexed { index, chunk ->
                        android.util.Log.i("BayBenchmark", "BAY_MOTION $scenario $index $chunk")
                    }
                }
            }
        }
    }
}

private class Capture(private val activity: MainActivity) {
    private val browser = activity.browser
    private val window = activity.window.decorView
    private val dp = window.resources.displayMetrics.density
    private val target = "tab-card-14"

    private fun View.rootForTest(): ViewRootForTest? = when (this) {
        is ViewRootForTest -> this
        is ViewGroup -> (0 until childCount).firstNotNullOfOrNull { getChildAt(it).rootForTest() }
        else -> null
    }

    private fun nodes(): Map<String, SemanticsNode> {
        val tags = mutableMapOf<String, SemanticsNode>()
        fun visit(node: SemanticsNode) {
            node.config.getOrNull(SemanticsProperties.TestTag)?.let { tags[it] = node }
            node.children.forEach(::visit)
        }
        window.rootForTest()?.semanticsOwner?.unmergedRootSemanticsNode?.let(::visit)
        return tags
    }

    private suspend fun await(tag: String): SemanticsNode = withTimeout(8_000) {
        var node = nodes()[tag]
        while (node == null || node.boundsInWindow.isEmpty) {
            delay(20)
            node = nodes()[tag]
        }
        node
    }

    private suspend fun frame() = suspendCancellableCoroutine<Long> { continuation ->
        Choreographer.getInstance().postFrameCallback { if (continuation.isActive) continuation.resume(it) }
    }

    private fun touch(start: Long, action: Int, point: Offset) {
        val event = MotionEvent.obtain(start, SystemClock.uptimeMillis(), action, point.x, point.y, 0)
        try {
            activity.dispatchTouchEvent(event)
        } finally {
            event.recycle()
        }
    }

    private suspend fun tap(tag: String) {
        val point = await(tag).boundsInWindow.center
        val start = SystemClock.uptimeMillis()
        touch(start, MotionEvent.ACTION_DOWN, point)
        frame()
        touch(start, MotionEvent.ACTION_UP, point)
    }

    // boundsInWindow clips the leading edge as it leaves. Use both transformed
    // corners of the layout node for the true center of the moving preview.
    private fun SemanticsNode.rect(): Rect {
        val coordinates = layoutInfo.coordinates
        return Rect(coordinates.localToWindow(Offset.Zero),
            coordinates.localToWindow(Offset(coordinates.size.width.toFloat(), coordinates.size.height.toFloat())))
    }

    // The first page, grid layout and restored snapshots can all arrive on
    // different frames. A fixed launch delay can put the gesture on a moving slot.
    private suspend fun awaitGrid() {
        val card = await(target)
        val start = frame()
        var prior = start
        var last = card.boundsInWindow
        var stable = 0
        while (stable < 4) {
            val now = frame()
            val current = card.boundsInWindow
            stable = if (browser.opening == null && !current.isEmpty && current == last &&
                now - prior < 65_000_000 && current.height + dp >= card.rect().height
            ) stable + 1 else 0
            check(now - start < 12_000_000_000L) { "Grid still moving or clipped at $current" }
            prior = now
            last = current
        }
    }

    private suspend fun capture(name: String): JSONObject {
        val frames = JSONArray()
        val settle = JSONArray()
        val visible = nodes()
        val bar = visible.getValue("bar-spaces")
        val left = visible.getValue("tab-card-12")
        val right = visible.getValue("tab-card-13")
        var card = visible[target]
        val start = frame()
        var interrupted = false
        suspend fun sample(): Double {
            val ms = (frame() - start) / 1_000_000.0
            val record = JSONObject().put("ms", ms).put("barY", bar.rect().center.y / dp)
                .put("neighbors", JSONArray().apply {
                    for (node in listOf(left, right)) {
                        val center = node.rect().center
                        put(center.x / dp).put(center.y / dp)
                    }
                })
            val current = card?.takeIf { it.layoutInfo.isAttached && it.layoutInfo.isPlaced }
                ?: nodes()[target].also { card = it }
            if (current == null) {
                if (name == "close" && frames.length() > 0) settle.put(record)
                return ms
            }
            val rect = current.rect()
            val opacity = current.config[LabCard.opacity]()
            val clipped = opacity > 0f && current.boundsInWindow.height + dp < rect.height
            frames.put(record.put("x", rect.center.x / dp).put("y", rect.center.y / dp)
                .put("opacity", opacity).put("clipped", clipped))
            if (name == "interrupt" && opacity < 0.95f) {
                // Leave mid-fade. The accepted close must survive disposal.
                interrupted = true
                browser.overlay = Overlay.NONE
            }
            return ms
        }
        sample()
        if (name == "close") {
            val rect = visible.getValue(target).rect()
            val down = SystemClock.uptimeMillis()
            val point = Offset(rect.left + rect.width * 0.15f, rect.top + rect.height * 0.4f)
            touch(down, MotionEvent.ACTION_DOWN, point)
            val begin = sample()
            var progress = 0f
            while (progress < 1f) {
                progress = ((sample() - begin) / 210.0).toFloat().coerceAtMost(1f)
                touch(down, MotionEvent.ACTION_MOVE, point + Offset(rect.width * 0.7f * progress, 0f))
            }
            touch(down, MotionEvent.ACTION_UP, point + Offset(rect.width * 0.7f, 0f))
        } else {
            tap(if (name == "undo") "toast-action" else "tab-close-14")
        }
        var settledAt: Double? = null
        do {
            val elapsed = sample()
            if (settledAt == null && (settle.length() > 0 || name == "undo" && frames.length() > 0 && frames.getJSONObject(frames.length() - 1).getDouble("opacity") >= 0.99)) {
                settledAt = elapsed
            }
        } while (!interrupted && elapsed < 4_000 && (settledAt == null || elapsed - settledAt < 350))
        check(frames.length() > 0) { "No frames for $name" }
        val removed = nodes()[target] == null
        if (name == "close") check(removed && settle.length() > 0) {
            "Close removed=$removed frames=${frames.length()} first=${frames[0]} last=${frames[frames.length() - 1]}"
        }
        if (name == "interrupt") check(interrupted) { "Missed interrupt. Last frame ${frames[frames.length() - 1]}" }
        return report(name, frames).put("direction", if (name == "close") 1 else 0)
            .put("detached", interrupted)
            .put("removed", removed).put("settle", settle)
    }

    private fun report(name: String, frames: JSONArray): JSONObject = JSONObject()
        .put("platform", "android").put("device", Build.MODEL).put("os", Build.VERSION.RELEASE)
        .put("build", BuildConfig.VERSION_NAME + "-" + BuildConfig.VERSION_CODE)
        .put("refreshHz", window.display.refreshRate).put("scenario", name)
        .put("reducedMotion", !ValueAnimator.areAnimatorsEnabled()).put("frames", frames)

    private suspend fun sheet(): JSONObject {
        browser.search(inNewTab = true)
        fun replace(node: SemanticsNode, text: String) {
            check(node.config[SemanticsActions.SetText].action?.invoke(AnnotatedString(text)) == true)
        }
        replace(await("address-input"), "!gh ")
        await("scope-chip")
        replace(await("address-input"), "baylayoutfixture")
        await("suggestion-0")
        check(nodes()["suggestion-1"] == null)
        // As tall as the field it ends.
        val field = await("private-toggle")
        // Wait for the keyboard to come up before measuring the final clearance.
        delay(500)
        val start = frame()
        val frames = JSONArray()
        repeat(8) {
            val ms = (frame() - start) / 1_000_000.0
            val insets = checkNotNull(ViewCompat.getRootWindowInsets(window))
            val bottom = insets.getInsets(WindowInsetsCompat.Type.ime() or WindowInsetsCompat.Type.navigationBars()).bottom
            val gap = (window.height - bottom - field.boundsInWindow.bottom) / dp - 8f
            frames.put(JSONObject().put("ms", ms).put("gap", gap))
        }
        return report("sheet", frames)
    }

    suspend fun run(): List<JSONObject> {
        check(browser.app.activeTabId == "bay-15")
        tap("bar-tabs")
        awaitGrid()
        val close = capture("close")
        val undo = capture("undo")
        awaitGrid()
        val interrupt = capture("interrupt")
        await("bar-tabs")
        withTimeout(3_000) { while (browser.app.tabs.any { it.id == "bay-15" }) frame() }
        return listOf(close, undo, interrupt, sheet())
    }
}
