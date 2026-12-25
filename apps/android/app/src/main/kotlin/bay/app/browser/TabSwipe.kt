package bay.app.browser

import android.os.SystemClock
import android.view.View
import androidx.compose.animation.core.animate
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Velocity
import bay.app.welcome.animationsOff
import kotlin.math.abs
import kotlin.math.sign
import kotlinx.coroutines.delay
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserTab
import bay.core.pageTitle
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.CommitPoint
import bay.design.Elevation
import bay.design.FORESIGHT_S
import bay.design.Haptics
import bay.design.Motion
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.fade
import bay.design.overWallpaper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import androidx.compose.ui.platform.AndroidUiDispatcher
import kotlinx.coroutines.launch

/** The tab `step` places after the one showing, on its own side: private and other tabs never lead to each other. */
internal fun tabBeside(tabs: List<BrowserTab>, active: String, step: Int): BrowserTab? {
    val shown = tabs.firstOrNull { it.id == active } ?: return null
    val side = tabs.filter { it.private == shown.private }
    return side.getOrNull(side.indexOf(shown) + step)
}

/** How much of the page's width a swipe crosses to count. */
internal const val SWIPE_COMMIT = 1f / 3

/**
 * Whether a swipe let go `travel` pixels along carries on, at `velocity` pixels a second: it's heading past a third of
 * the width, and the finger isn't on its way back.
 */
internal fun swipeCommits(travel: Float, velocity: Float, width: Float, density: Float): Boolean {
    val side = sign(travel)
    return side != 0f && (travel + velocity * FORESIGHT_S) * side >= width * SWIPE_COMMIT && velocity * side > -SWIPE_BACK_DP * density
}

/** A finger going back this fast, in dp a second, means no. */
private const val SWIPE_BACK_DP = 240f

/** A finger throwing a page on that it caught on its way in, in dp a second, wants the next one too. */
private const val SWIPE_ON_DP = 500f

/** Where the bar says a swipe leads: a tab, or without one a new tab. */
internal class SwipeHeading(val tab: BrowserTab?)

/**
 * Sliding the bar sideways to the tab before or after: the next page comes in over this one, which gives way under it,
 * smaller and dimmer; past a third of the width the bar takes the other page's name, and letting go goes there.
 * Past the last tab a new tab comes in, its search up as it lands. Everything here can be caught again while it moves.
 * One compositor draws the window (BayTabView), so only the page on screen is live: the tab coming in is its picture,
 * left over the live page for a moment once it's shown, until the page has drawn.
 */
class TabSwipe(private val browser: BrowserModel) {
    /** Runs on the UI's frames, which the animations need. */
    private val scope = CoroutineScope(SupervisorJob() + AndroidUiDispatcher.Main)

    /** How far the finger has gone sideways, in pixels: negative to the left. The page coming in moves just as far. */
    var travel by mutableFloatStateOf(0f)
        private set

    /** The tab coming in beside the page, while there is one that way. */
    var incoming by mutableStateOf<BrowserTab?>(null)
        private set

    /** A new tab is coming in, past the last tab. */
    var incomingNew by mutableStateOf(false)
        private set

    /** Where letting go now would lead, once the swipe is far enough: the bar's words follow it. */
    internal var heading by mutableStateOf<SwipeHeading?>(null)
        private set

    /** The tab just swiped or zoomed to, its picture over its page until the page draws (`cover`). */
    var cover by mutableStateOf<BrowserTab?>(null)
        private set
    var coverAlpha by mutableFloatStateOf(0f)
        private set

    /** The page's width, in pixels; set by the screen. */
    var width = 1f

    /** Something is on its way in, so the page showing gives way. */
    val arriving get() = incoming != null || incomingNew

    private val point = CommitPoint()
    private var settling: Job? = null
    private var held = false

    /** A page already on its way in was caught: thrown on, it lands and the one after it comes too. */
    private var caughtLanding = false

    /** The tab `step` places along from the one showing. */
    internal fun beside(step: Int): BrowserTab? = tabBeside(browser.app.tabs, browser.app.activeTabId, step)

    /** How far the page showing has moved: under one coming in less than the finger, and with none that way hardly. */
    fun pageShift(): Float = if (arriving) travel * PAGE_SPEED else travel * STIFF

    /** 0 with the page showing in its place, 1 with the next one over it. */
    fun progress(): Float = if (arriving) (abs(travel) / width).coerceIn(0f, 1f) else 0f

    /** Whether the bar can be swiped now: over a page or the start page, and never past a locked private tab. */
    private val open get() = browser.overlay == Overlay.NONE && !browser.tabChoicesLocked

    /** A finger came down: a page still moving stops under it. False when none was. */
    fun hold(): Boolean {
        val moving = settling?.isActive == true && travel != 0f
        if (moving) {
            settling?.cancel()
            // Caught past the point, it's still going there until the finger takes it back.
            point.moved(far)
            heading = if (far) SwipeHeading(incoming) else null
        }
        held = moving
        caughtLanding = moving && far && incoming != null
        return moving
    }

    fun drag(amount: Float, view: View) {
        if (!open) return
        if (!held) {
            settling?.cancel()
            held = true
        }
        travel += amount
        aim()
        if (point.moved(far)) {
            Haptics.tick(view)
            heading = if (far) SwipeHeading(incoming) else null
        }
    }

    private val far get() = arriving && abs(travel) > width * SWIPE_COMMIT

    /** What comes in for the way the finger went: the tab beside this one, a new one past the last, or nothing. */
    private fun aim() {
        val next = if (travel == 0f) null else beside(if (travel < 0) 1 else -1)
        incoming = next
        incomingNew = next == null && travel < 0 && browser.hasPage
    }

    /** The finger left at `velocity` pixels a second: on to the tab coming in, or back. */
    fun release(velocity: Float, view: View) {
        if (!held) return
        held = false
        val target = incoming
        val side = sign(travel)
        val go = open && arriving && swipeCommits(travel, velocity, width, view.resources.displayMetrics.density)
        val passed = point.passed
        point.reset()
        settling?.cancel()
        // A quick flick commits before the finger got to the point.
        if (go && !passed) Haptics.tick(view)
        heading = if (go) SwipeHeading(target) else null
        val reduced = animationsOff(view.context)
        val onward = caughtLanding && velocity * side >= SWIPE_ON_DP * view.resources.displayMetrics.density
        caughtLanding = false
        settling = scope.launch {
            if (!go) {
                if (!reduced) settle(0f, velocity)
                clear()
                return@launch
            }
            if (reduced && target != null) {
                // The next page fades in where it will be, instead of sliding there.
                cover(target, alpha = 0f)
                fade(0f, 1f) { coverAlpha = it }
            } else if (!reduced) {
                settle(side * width, velocity)
            }
            if (target == null) {
                browser.swipedToNewTab()
            } else {
                cover(target)
                browser.swipedTo(target.id)
            }
            clear()
            val next = if (onward) beside(-side.toInt()) else null
            if (next != null) {
                incoming = next
                heading = SwipeHeading(next)
                if (!reduced) settle(side * width, velocity)
                cover(next)
                browser.swipedTo(next.id)
                clear()
            }
        }
    }

    private suspend fun settle(to: Float, velocity: Float) {
        // A hard throw would carry the spring past its place, and show the next page on the wrong side of this one.
        val from = travel
        animate(from, to, velocity, Motion.open.spec(1f)) { value, _ -> travel = value.coerceIn(minOf(from, to), maxOf(from, to)) }
    }

    /** The new tab that was swiped in goes again, its search closed without a word: the page comes back as it left. */
    fun leaveNew() {
        settling?.cancel()
        travel = -width
        incomingNew = true
        settling = scope.launch {
            settle(0f, 0f)
            clear()
        }
    }

    private fun clear() {
        travel = 0f
        incoming = null
        incomingNew = false
        heading = null
    }

    private var covering: Job? = null

    /**
     * Holds `tab`'s picture over its page until the page has drawn: a moment for a loaded page (it takes the surface back
     * and draws within a few frames), else until it's most of the way loaded, so a tab coming back from its saved state
     * never shows white.
     */
    fun cover(tab: BrowserTab) {
        cover(tab, alpha = 1f)
        covering = scope.launch {
            val start = SystemClock.uptimeMillis()
            delay(COVER_MS)
            // A page that waits for an answer to its question can't draw until it has one.
            while (browser.app.activeTabId == tab.id &&
                (browser.requests.asks(tab.id) || (!drawn() && SystemClock.uptimeMillis() - start < COVER_LIMIT_MS))
            ) {
                delay(50)
            }
            fade(1f, 0f) { coverAlpha = it }
            cover = null
        }
    }

    private fun cover(tab: BrowserTab, alpha: Float) {
        covering?.cancel()
        cover = tab
        coverAlpha = alpha
    }

    /** The page showing has something on screen: it finished loading, or is most of the way there. */
    private fun drawn(): Boolean {
        val state = browser.activeNavigation
        return state.url.isNotEmpty() && (!state.isLoading || state.progress >= 0.5)
    }

    /** A tab shown some other way takes the swipe's pictures away at once. */
    fun reset() {
        settling?.cancel()
        covering?.cancel()
        point.reset()
        held = false
        clear()
        cover = null
        coverAlpha = 0f
    }

    companion object {
        /** The page giving way moves at this much of the finger's speed. */
        private const val PAGE_SPEED = 0.3f

        /** With no tab that way the page gives a little under the finger, and comes back. */
        private const val STIFF = 0.18f

        /** How much smaller and darker the page giving way gets. */
        const val SHRINK = 0.08f
        const val DIM = 0.32f

        /** How long the picture of the tab swiped to stays over it while its page takes the surface and draws. */
        private const val COVER_MS = 140L

        /** The longest the picture waits for a page that's slow to draw. */
        private const val COVER_LIMIT_MS = 4_000L
    }
}

/** The page giving way under one coming in: it follows slower, smaller each moment. */
internal fun Modifier.givesWay(swipe: TabSwipe): Modifier = graphicsLayer {
    translationX = swipe.pageShift()
    val scale = 1f - TabSwipe.SHRINK * swipe.progress()
    scaleX = scale
    scaleY = scale
}

/** How far up the bar goes to open the tab view, or a shorter flick at this many dp a second. */
private val LIFT = 96.dp
private val FLICK_LIFT = 32.dp
private const val FLICK_DP = 500f

/** Whether a drag of the bar `up` pixels let go at `velocity` pixels a second (negative goes up) opens the tab view. */
internal fun liftCommits(up: Float, velocity: Float, density: Float): Boolean =
    velocity < FLICK_DP / 2 * density && (up >= LIFT.value * density || (up > FLICK_LIFT.value * density && velocity < -FLICK_DP * density))

/**
 * Follows a finger on the bar, or on the pages while they still move: sideways it slides the tabs, and `up` opens the
 * tab view. A page on its way somewhere stops under the finger at once. `blocked`: a held button has the finger.
 */
internal fun Modifier.tabDrag(browser: BrowserModel, up: (() -> Unit)?, blocked: () -> Boolean = { false }): Modifier = composed {
    val view = LocalView.current
    pointerInput(browser) {
        val swipe = browser.tabSwipe
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            // Catching a moving page isn't a tap on what's under it.
            val caught = swipe.hold()
            if (caught) down.consume()
            val tracker = VelocityTracker()
            tracker.addPosition(down.uptimeMillis, down.position)
            var axis = if (caught) Axis.SIDE else null
            var moved = Offset.Zero
            var lifted = false
            try {
                while (true) {
                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    if (blocked()) break
                    if (change.changedToUpIgnoreConsumed()) {
                        lifted = true
                        if (axis != null) change.consume()
                        break
                    }
                    // A button under the finger takes the touch down for its press, and leaves the rest of it.
                    if (!change.previousPressed) continue
                    if (change.isConsumed) break
                    tracker.addPosition(change.uptimeMillis, change.position)
                    val amount = change.positionChange()
                    moved += amount
                    if (axis == null && moved.getDistance() > viewConfiguration.touchSlop) {
                        axis = if (abs(moved.x) > abs(moved.y)) Axis.SIDE else if (moved.y < 0) Axis.UP else break
                    }
                    if (axis == null) continue
                    change.consume()
                    if (axis == Axis.SIDE) swipe.drag(amount.x, view)
                }
            } finally {
                // Cut short (the bar went from under the finger, or the system took it), the page goes back.
                val velocity = if (lifted) tracker.calculateVelocity() else Velocity.Zero
                if (axis == Axis.SIDE) swipe.release(velocity.x, view)
                if (axis == Axis.UP && lifted && liftCommits(-moved.y, velocity.y, density)) {
                    Haptics.commit(view)
                    up?.invoke()
                }
            }
        }
    }
}

private enum class Axis { SIDE, UP }

/** A tab's picture where its page would be, or its title on a plain page when it has none yet. */
@Composable
fun TabPicture(browser: BrowserModel, tab: BrowserTab, modifier: Modifier = Modifier) {
    val picture = rememberFileImage(tab.snapshot, BrowserModel.TAB_PICTURE_WIDTH)
    val back = pageColor(browser.pageColors[tab.id]) ?: Theme.colors.background
    Box(modifier.fillMaxSize().statusBarsPadding().background(back).clearAndSetSemantics {}) {
        if (picture != null) {
            Image(picture, null, Modifier.fillMaxSize(), contentScale = ContentScale.FillWidth, alignment = Alignment.TopCenter)
        } else {
            Column(
                Modifier.align(Alignment.Center).padding(Space.xl),
                verticalArrangement = Arrangement.spacedBy(Space.md),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                SiteIcon(browser.app, tab.url, size = 48.dp)
                BayText(pageTitle(tab.title, tab.url), variant = TextVariant.HEADLINE, textAlign = TextAlign.Center, maxLines = 2)
                BayText(displayUrl(tab.url), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 1)
            }
        }
    }
}

/** The tab coming in over the page moving with a swipe. */
@Composable
fun TabSwipeLayer(browser: BrowserModel, strings: Strings) {
    val swipe = browser.tabSwipe
    // Decoded ahead, so the picture is there the moment a drag starts.
    swipe.beside(-1)?.let { rememberFileImage(it.snapshot, BrowserModel.TAB_PICTURE_WIDTH) }
    swipe.beside(1)?.let { rememberFileImage(it.snapshot, BrowserModel.TAB_PICTURE_WIDTH) }
    if (!swipe.arriving) return
    val next = swipe.incoming
    // The page underneath darkens; the engine's own surface can't, so the dark lies over it. A finger here catches the
    // pages as one on the bar does.
    Box(Modifier.fillMaxSize().tabDrag(browser, up = null).drawBehind { drawRect(Color.Black, alpha = TabSwipe.DIM * swipe.progress()) })
    val coming = Modifier.graphicsLayer {
        val moved = swipe.travel
        translationX = if (moved < 0) moved + swipe.width else moved - swipe.width
    }.elevated(Elevation.lifted, RectangleShape)
    if (next != null && next.url.isNotEmpty()) {
        // Behind the status bar too, so the page underneath doesn't show through there.
        Box(coming.fillMaxSize().background(pageColor(browser.pageColors[next.id]) ?: Theme.colors.background)) { TabPicture(browser, next) }
    } else {
        NewTabPicture(browser, strings, coming)
    }
}

/** The new tab coming in past the last tab: the start page's wallpaper, and what it's for. */
@Composable
private fun NewTabPicture(browser: BrowserModel, strings: Strings, modifier: Modifier) {
    Box(modifier.fillMaxSize().clearAndSetSemantics {}) {
        Wallpaper(browser.app)
        bay.design.BayTheme(dark = browser.app.wallpaperDark ?: androidx.compose.foundation.isSystemInDarkTheme()) {
            Column(
                Modifier.align(Alignment.Center).padding(Space.xl),
                verticalArrangement = Arrangement.spacedBy(Space.md),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                BayIconView(BayIcon.ADD, size = 40.dp, color = Theme.colors.overWallpaper)
                BayText(strings.t(if (browser.activeTab?.private == true) "bar.newPrivateTab" else "bar.newTab"), variant = TextVariant.HEADLINE, color = Theme.colors.overWallpaper)
            }
        }
    }
}

/** The tab just swiped or zoomed to, as its picture, over its page until the page draws. */
@Composable
fun TabCoverLayer(browser: BrowserModel, modifier: Modifier = Modifier) {
    val swipe = browser.tabSwipe
    swipe.cover?.let { tab -> TabPicture(browser, tab, modifier.graphicsLayer { alpha = swipe.coverAlpha }) }
}

