package bay.app.browser

import android.view.View
import androidx.compose.animation.core.animate
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.AndroidUiDispatcher
import androidx.compose.ui.unit.dp
import bay.app.welcome.animationsOff
import bay.core.BrowserTab
import bay.design.CommitPoint
import bay.design.Haptics
import bay.design.Motion
import bay.design.fade
import bay.design.steadily
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** How much of the screen's height the bar is dragged for the page to reach its card. */
private const val LIFT_TRAVEL = 0.34f

/** How far up the bar goes to open the tab view, or a shorter flick at this many dp a second. */
private val LIFT = 96.dp
private val FLICK_LIFT = 32.dp
private const val FLICK_DP = 500f

/** Whether a drag of the bar `up` pixels let go at `velocity` pixels a second (negative goes up) opens the tab view. */
internal fun liftCommits(up: Float, velocity: Float, density: Float): Boolean =
    velocity < FLICK_DP / 2 * density && (up >= LIFT.value * density || (up > FLICK_LIFT.value * density && velocity < -FLICK_DP * density))

/**
 * The page lifted off the screen into its card, and put back: under the finger that drags the bar up, or by itself.
 * It moves on the first frame with the picture Bay has of the page, and takes the fresh one when that comes in.
 */
class PageLift(private val browser: BrowserModel) {
    /** Runs on the UI's frames, which the animations need. */
    private val scope = CoroutineScope(SupervisorJob() + AndroidUiDispatcher.Main)

    /** The tab view is on its way up or down, over the page. */
    var moving by mutableStateOf(false)
        private set

    /** 0 with the page in its place, 1 with it in its card; it says nothing while still. */
    var shown by mutableFloatStateOf(0f)
        private set

    private var tabId by mutableStateOf<String?>(null)

    /** The tab whose page shrinks into its card. Over the start page there is none, nor over a page that is locked. */
    val tab: BrowserTab? get() = tabId?.let { id -> browser.app.allTabs.firstOrNull { it.id == id } }

    private val point = CommitPoint()
    private var settling: Job? = null
    private var held = false

    /** Where it was when the finger took it, and how far that finger had gone by then. */
    private var from = 0f
    private var taken = 0f

    private val density get() = browser.context.resources.displayMetrics.density
    private val travel get() = browser.context.resources.displayMetrics.heightPixels * LIFT_TRAVEL
    private val reduced get() = animationsOff(browser.context)

    private fun begin() {
        settling?.cancel()
        if (moving) return
        shown = 0f
        moving = true
        tabId = browser.activeTab?.id?.takeIf { browser.hasPage && !browser.tabChoicesLocked }
        tabId?.let(browser::capture)
    }

    /** The finger on the bar is `up` pixels over where it came down. */
    fun drag(up: Float, view: View) {
        if (!held) {
            held = true
            begin()
            from = shown
            taken = up
        }
        if (!reduced) shown = (from + (up - taken) / travel).coerceIn(0f, 1f)
        if (point.moved(up >= LIFT.value * density)) Haptics.tick(view)
    }

    /** The finger left at `velocity` pixels a second: on into the tab view, or back. */
    fun release(up: Float, velocity: Float, view: View) {
        if (!held) return
        held = false
        val go = liftCommits(up, velocity, density)
        // A quick flick commits before the finger got to the point.
        if (go && !point.passed) Haptics.tick(view)
        point.reset()
        val speed = -velocity / travel
        if (go) {
            browser.lifted()
            open(speed)
        } else {
            close(speed)
        }
    }

    /** Up into the tab view. `speed`: the finger's, in lifts a second. */
    fun open(speed: Float = 0f) {
        begin()
        browser.privateOver = false
        browser.overlay = Overlay.TABS
        settle(1f, speed)
    }

    /** Back to the page it came from. */
    fun close(speed: Float = 0f) {
        browser.overlay = Overlay.NONE
        settle(0f, speed)
    }

    private fun settle(to: Float, speed: Float) {
        settling?.cancel()
        settling = scope.launch {
            steadily {
                if (reduced) {
                    fade(shown, to) { shown = it }
                } else {
                    animate(shown, to, speed, Motion.settle.spec(STILL)) { value, _ -> shown = value.coerceIn(0f, 1f) }
                }
            }
            reset()
        }
    }

    /** Where it was going, at once: something else has the screen. */
    fun reset() {
        settling?.cancel()
        point.reset()
        held = false
        moving = false
        tabId = null
    }

    private companion object {
        /** A move smaller than this can't be seen on a screen's height. */
        const val STILL = 0.001f
    }
}
