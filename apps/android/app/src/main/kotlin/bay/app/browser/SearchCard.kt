package bay.app.browser

import android.content.res.Configuration
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.animate
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imeAnimationTarget
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.unit.offset
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayTheme
import bay.design.FORESIGHT_S
import bay.design.IconSize
import bay.design.Motion
import bay.design.Space
import bay.design.Theme
import bay.design.clearOfSides
import bay.design.fade
import bay.design.outOfReach
import bay.design.pane
import bay.design.readAt
import bay.design.reducedMotion
import bay.design.steadily
import kotlinx.coroutines.launch

/** Search on its way between the bar and the keyboard, which itself carries the card up and down. */
private class SearchMotion(private val reduced: Boolean) {
    /** 0 as the bar's address pill, 1 as the field. With reduced motion it only fades, where it will be. */
    val grown = Animatable(if (reduced) 1f else 0f)

    /** How much of the sheet and what's in it shows, in place of the bar's pill. */
    var shown by mutableFloatStateOf(0f)
        private set

    /** How far a finger has pulled the sheet down, in pixels. */
    val pulled = Animatable(0f)

    suspend fun go(up: Boolean) = steadily {
        val to = if (up) 1f else 0f
        launch { pulled.animateTo(0f, Motion.settle.spec()) }
        if (reduced) {
            fade(shown, to) { shown = it }
        } else {
            launch { grown.animateTo(to, if (up) Motion.open.spec() else Motion.settle.spec()) }
            animate(shown, to, animationSpec = Motion.tint()) { value, _ -> shown = value }
        }
    }
}

/** How much of the screen's foot the keyboard took when it was last up, by whether the phone lay on its side, so the rows don't come and go with it. */
private val usualKeyboard = mutableStateMapOf(false to 300.dp, true to 200.dp)

/** Where the bar's pill starts and ends: past the tabs' button, and past + where the bar has one. */
private val besideButton = BarSize.margin + BarSize.padding + BarSize.button + BarSize.gap
private val besideNothing = BarSize.margin + BarSize.padding

/** How far the pill sits over where the field would without a keyboard. */
private val pillLift = BarSize.bottom + BarSize.padding - SearchSheet.gap

/**
 * Search: the bar's address pill grown into a field that rests on the keyboard, with what it finds stacked upward from
 * it, the best match nearest. The field stays where it is whatever is found; only the sheet's top moves.
 *
 * Typing a site's name offers it ("Search IMDb"); choosing it, or a space after its keyword ("yt "), turns the field
 * into the site's chip, and the rows become the site's own.
 */
@Composable
internal fun SearchCard(browser: BrowserModel, strings: Strings, session: SearchSession, onSettings: () -> Unit) {
    val scope = rememberCoroutineScope()
    val state = remember(session.id) { SearchState(browser, strings, session, scope, onSettings) }
    val showing = browser.overlay == Overlay.SEARCH
    val reduced = reducedMotion()
    val motion = remember { SearchMotion(reduced) }
    val menu = remember { HoldMenu() }
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(state, showing) {
        if (showing) {
            state.focus.requestFocus()
        } else {
            menu.close()
            focus.clearFocus()
            keyboard?.hide()
        }
    }
    LaunchedEffect(showing) { motion.go(showing) }
    Following(state)
    BayTheme(privately = session.privately) {
        BoxWithConstraints(
            Modifier.fillMaxSize()
                .then(if (showing) Modifier.testTag("search-card").pane(strings.t("bar.search")) else Modifier.clearAndSetSemantics {}),
            contentAlignment = Alignment.BottomCenter,
        ) {
            val height = maxHeight
            Box(Modifier.fillMaxSize().outOfReach(menu.open), contentAlignment = Alignment.BottomCenter) {
                Around(strings, motion, showing) { browser.dismissSearch() }
                Sheet(state, strings, motion, menu, showing, height)
            }
            HoldMenuLayer(browser.app, menu, strings)
        }
    }
}

/** What follows the words, the clipboard and the side of Private while search is up. */
@Composable
private fun Following(state: SearchState) {
    val awake = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(state) {
        if (state.session.listening) state.listen()
        launch { state.findPinSites() }
        var before = state.text
        snapshotFlow { state.text }.collect { next ->
            if (next != before) state.changed(before)
            before = next
        }
    }
    LaunchedEffect(state, state.privately) { state.sideChanged() }
    // Another app may have copied something meanwhile. Android answers only the app that has the screen.
    LaunchedEffect(state, awake) { if (awake) state.lookAtClipboard() }
    val typed = state.typed
    SideEffect { state.browser.searchTyped = typed }
}

/** The page, dimmed. A tap on it closes search; a screen reader has a button for that over the strip the sheet never covers. */
@Composable
private fun BoxScope.Around(strings: Strings, motion: SearchMotion, showing: Boolean, dismiss: () -> Unit) {
    val close = if (showing) Modifier.pointerInput(Unit) { detectTapGestures { dismiss() } } else Modifier
    Box(Modifier.matchParentSize().graphicsLayer { alpha = motion.shown }.background(Theme.colors.backdrop).then(close))
    if (!showing) return
    Box(
        Modifier.align(Alignment.TopCenter).fillMaxWidth().windowInsetsPadding(WindowInsets.statusBars).height(SearchSheet.peek)
            .testTag("search-dismiss").readAt(Float.MAX_VALUE)
            .semantics { contentDescription = strings.t("search.close") }
            .clickable(remember { MutableInteractionSource() }, null, role = Role.Button, onClick = dismiss),
    )
}

@Composable
private fun Sheet(state: SearchState, strings: Strings, motion: SearchMotion, menu: HoldMenu, showing: Boolean, height: Dp) {
    val browser = state.browser
    val paint = barPaint(state.privately, Theme.colors.background)
    val scale = LocalDensity.current.fontScale
    val rowHeight = SearchSheet.rowHeight(scale)
    val free = height - WindowInsets.statusBars.asPaddingValues().calculateTopPadding() - keyboard(showing) - SearchSheet.peek - SearchSheet.chrome
    // Beside a landscape keyboard there's room for a row or for the pins, and the row comes first.
    val showsPins = state.resting && !state.privately && state.pins.isNotEmpty() && free >= SearchSheet.pinsHeight(scale) + rowHeight
    val room = if (showsPins) free - SearchSheet.pinsHeight(scale) else free
    val view = if (showing) state.view(SearchSheet.rows(room, rowHeight)) else state.drawn
    SideEffect { state.drawn = view }
    // Once faded, only the pill is left on its way into the bar, and the page and the bar can be touched.
    val faded by remember { derivedStateOf { motion.shown == 0f } }
    val quiet = if (showing) Modifier else Modifier.untouched()
    val dismiss = { browser.dismissSearch() }
    Column(
        Modifier.widthIn(max = BarSize.maxWidth + BarSize.margin * 2).fillMaxWidth()
            .graphicsLayer { translationY = motion.pulled.value - pillLift.toPx() * (1 - motion.grown.value) }
            .clearOfSides()
            .testTag(if (state.privately) "search-card-private" else "search-sheet"),
    ) {
        Box {
            if (showing || !faded) Box(
                Modifier.matchParentSize().graphicsLayer { alpha = motion.shown }
                    .background(paint.surface, RoundedCornerShape(topStart = SearchSheet.cornerRadius, topEnd = SearchSheet.cornerRadius))
                    // A tap between the rows isn't one on the page.
                    .then(if (showing) Modifier.pointerInput(Unit) { detectTapGestures {} } else Modifier),
            )
            Column(Modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))) {
                if (showing || !faded) Column(quiet.graphicsLayer { alpha = motion.shown }.padding(top = SearchSheet.topInset)) {
                    if (showsPins) SearchPins(state, strings, menu, Modifier.height(SearchSheet.pinsHeight(scale)).readAt(AFTER_BEST))
                    SearchLineStack(view.lines, room, rowHeight, state.text, Modifier.padding(horizontal = Space.sm)) { index, line ->
                        SearchLineRow(line, state, strings, menu, paint, view.marked == index, rowHeight)
                    }
                }
                Box(
                    Modifier.padding(vertical = SearchSheet.gap).fromPill(motion.grown, browser.hasPage || browser.tabsUp)
                        .readAt(-1f).pulledDown(motion, enabled = showing, dismiss),
                ) {
                    BarText {
                        if (showing || !faded) SearchField(state, strings, paint, view.completion, dismiss, quiet.graphicsLayer { alpha = motion.shown })
                        // The bar's own pill at first and last, so neither the first frame nor the one that hands back shows a change.
                        if (!browser.tabsUp) SearchPill(browser, strings, state.session, showing, Modifier.graphicsLayer { alpha = 1 - motion.shown })
                    }
                }
            }
        }
    }
}

/** A screen reader starts at the field, before 0, and goes on with the lines by their number: the pinned tabs come right after the best match. */
private const val AFTER_BEST = 0.5f

/** The keyboard's height, or what it was before it went; no less than the navigation buttons it covers. Keys of the device's own take no room. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun keyboard(showing: Boolean): Dp {
    val density = LocalDensity.current
    val foot = with(density) { WindowInsets.navigationBars.getBottom(density).toDp() }
    val up = with(density) { WindowInsets.imeAnimationTarget.getBottom(density).toDp() }
    val config = LocalConfiguration.current
    val side = config.orientation == Configuration.ORIENTATION_LANDSCAPE
    LaunchedEffect(up, foot, showing, side) { if (showing && up > foot) usualKeyboard[side] = up }
    if (config.hardKeyboardHidden == Configuration.HARDKEYBOARDHIDDEN_NO) return maxOf(up, foot)
    return maxOf(usualKeyboard.getValue(side), foot)
}

/** Rows on their way out don't take a tap meant for the page coming back. */
private fun Modifier.untouched(): Modifier = pointerInput(Unit) {
    awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() } }
}

/** Widens the field from the bar's pill, which has a button on one or both sides. */
private fun Modifier.fromPill(grown: Animatable<Float, AnimationVector1D>, trailingButton: Boolean): Modifier = layout { measurable, constraints ->
    val start = lerp(besideButton, Space.lg, grown.value).roundToPx()
    val end = lerp(if (trailingButton) besideButton else besideNothing, Space.lg, grown.value).roundToPx()
    val placed = measurable.measure(constraints.offset(horizontal = -(start + end)))
    layout(placed.width + start + end, placed.height) { placed.placeRelative(start, 0) }
}

/** How far down a slow drag of the field has to go to close search, and a flick with where it was headed. */
private val CLOSE = 80.dp
private val FLUNG = 200.dp

/** Pulled down by the field, the sheet follows the finger, and closes or comes back up. */
private fun Modifier.pulledDown(motion: SearchMotion, enabled: Boolean, dismiss: () -> Unit): Modifier = composed {
    val scope = rememberCoroutineScope()
    if (!enabled) return@composed this
    pointerInput(motion) {
        val tracker = VelocityTracker()
        // The sheet moves with the finger, so its speed is told by how far it went rather than by its place on the sheet.
        var moved = 0f
        fun back() = scope.launch { motion.pulled.animateTo(0f, Motion.settle.spec()) }
        detectVerticalDragGestures(
            onDragStart = {
                tracker.resetTracking()
                moved = 0f
            },
            onDragEnd = {
                val down = motion.pulled.value
                val headed = down + tracker.calculateVelocity().y * FORESIGHT_S
                if (down > CLOSE.toPx() || headed > FLUNG.toPx()) dismiss() else back()
            },
            onDragCancel = { back() },
        ) { change, amount ->
            change.consume()
            moved += amount
            tracker.addPosition(change.uptimeMillis, Offset(0f, moved))
            scope.launch { motion.pulled.snapTo((motion.pulled.value + amount).coerceAtLeast(0f)) }
        }
    }
}

/** The bar's address pill, as the bar draws it. A tap on it as it goes back brings the field up again. */
@Composable
private fun SearchPill(browser: BrowserModel, strings: Strings, session: SearchSession, showing: Boolean, modifier: Modifier) {
    val app = browser.app
    val privately = browser.inPrivate
    // A new tab swiped in has no address yet, though the tab it slid over is still the one showing.
    val url = if (browser.hasPage && !(session.swipedIn && showing)) browser.activeUrl else ""
    BayTheme(privately = privately) {
        val paint = barPaint(privately, Theme.colors.surface)
        Row(
            modifier.fillMaxWidth().height(BarSize.button).background(paint.fill, CircleShape).clearAndSetSemantics {}
                .then(if (showing) Modifier else Modifier.pointerInput(Unit) { detectTapGestures { browser.searchFromBar() } })
                .padding(start = Space.md),
            horizontalArrangement = Arrangement.spacedBy(Space.sm),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PillAddress(app, strings, rememberBarAddress(app, url, privately), url, paint)
            Box(Modifier.size(BarSize.button), contentAlignment = Alignment.Center) { BayIconView(BayIcon.MORE, size = IconSize.control, color = paint.ink) }
        }
    }
}
