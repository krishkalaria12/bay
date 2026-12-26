package bay.app.browser

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserSpace
import bay.design.BarSize
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.baySurface
import bay.design.pressFeedback
import kotlin.math.abs

/** The width a space's name may take in a row that slides. */
private val NAME_ROOM = 132.dp

/** How far the row is swiped for the space beside, how near its end a finger slides it, and by how much a frame. */
private val SWIPE_ROW = 40.dp
private val EDGE = 28.dp
private val EDGE_STEP = 6.dp

/** What slides the row: -1 near its start, 1 near its end, for a finger over it. */
internal fun rowEdge(row: Rect, at: Offset?, edge: Float, rtl: Boolean): Int {
    if (at == null || row.isEmpty || at.y < row.top - edge || at.y > row.bottom + edge) return 0
    val side = when {
        at.x > row.right - edge && at.x < row.right + edge -> 1
        at.x < row.left + edge && at.x > row.left - edge -> -1
        else -> return 0
    }
    return if (rtl) -side else side
}

/**
 * The spaces, each with its icon: one or two with their names, from three on only the one showing. Tap one to go there,
 * swipe the row for the one beside, or hold it and slide to any. With more than fit, the row keeps the one showing in
 * view and a part of the next one past it, so that there is more is seen.
 */
@Composable
internal fun SpacesRow(browser: BrowserModel, strings: Strings) {
    val app = browser.app
    val view = LocalView.current
    val colors = Theme.colors
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val scroll = rememberScrollState()
    var row by remember { mutableStateOf(Rect.Zero) }
    // A held finger's place in the window, and the space whose name the row keeps meanwhile: a name coming and going
    // under the finger would move every space beside it.
    var finger by remember { mutableStateOf<Offset?>(null) }
    var kept by remember { mutableStateOf<String?>(null) }
    val named = kept ?: app.activeSpaceId

    fun reach() {
        val at = finger ?: return
        val over = browser.spaceDropFrames.entries.firstOrNull { (_, frame) -> at.x >= frame.left && at.x < frame.right }?.key ?: return
        if (over == app.activeSpaceId) return
        Haptics.select(view)
        browser.selectSpace(over)
    }
    RowEdges(browser, scroll, row, finger, rtl) { reach() }
    Box {
        if (finger != null) browser.activeSpace?.let { space ->
            BayText(
                spaceName(space, strings),
                Modifier.align(Alignment.TopCenter).offset(y = (-44).dp).baySurface(RoundedCornerShape(Radius.control))
                    .padding(horizontal = Space.md, vertical = Space.xs).testTag("bar-space-scrub-label"),
                variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, maxLines = 1,
            )
        }
        val several = app.spaces.size > 2
        Row(
            Modifier.height(BarSize.height).clip(CircleShape).background(colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape)
                .padding(horizontal = Space.xs).testTag("bar-spaces").onGloballyPositioned { row = it.boundsInWindow() }
                .pointerInput(rtl) {
                    var travelled = 0f
                    detectHorizontalDragGestures(
                        onDragStart = { travelled = 0f },
                        onHorizontalDrag = { change, amount ->
                            change.consume()
                            val before = travelled
                            travelled += amount
                            val far = SWIPE_ROW.toPx()
                            if (abs(before) >= far || abs(travelled) < far) return@detectHorizontalDragGestures
                            app.store.adjacentSpace(forward = (travelled < 0) != rtl)?.let {
                                Haptics.select(view)
                                browser.selectSpace(it.id)
                            }
                        },
                    )
                }
                .pointerInput(Unit) {
                    detectDragGesturesAfterLongPress(
                        onDragStart = {
                            if (app.spaces.size < 2) return@detectDragGesturesAfterLongPress
                            kept = app.activeSpaceId
                            finger = row.topLeft + it
                            Haptics.hold(view)
                            reach()
                        },
                        onDrag = { change, _ ->
                            if (finger != null) {
                                finger = row.topLeft + change.position
                                reach()
                            }
                        },
                        onDragEnd = { finger = null; kept = null },
                        onDragCancel = { finger = null; kept = null },
                    )
                }
                // The finger's own drag goes to the next space; the row slides by itself.
                .then(if (several) Modifier.horizontalScroll(scroll, enabled = false) else Modifier),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            app.spaces.forEach { space ->
                key(space.id) {
                    SpaceCell(
                        browser, strings, space, name = !several || space.id == named, held = finger != null,
                        if (several) Modifier else Modifier.weight(1f, fill = false),
                    )
                }
            }
        }
    }
}

/** Slides the row for a finger, or a card carried by one, that rests at its end. */
@Composable
private fun RowEdges(browser: BrowserModel, scroll: ScrollState, row: Rect, finger: Offset?, rtl: Boolean, moved: () -> Unit) {
    val density = LocalDensity.current
    val edge = rowEdge(row, finger ?: browser.cardDragPoint, with(density) { EDGE.toPx() }, rtl)
    LaunchedEffect(edge) {
        if (edge == 0) return@LaunchedEffect
        val step = with(density) { EDGE_STEP.toPx() } * edge
        while (scroll.scrollBy(step) != 0f) {
            withFrameNanos {}
            // Another space is under the finger now, though it hasn't moved.
            moved()
            browser.cardDragPoint?.let(browser::cardDragged)
        }
    }
}

@Composable
private fun SpaceCell(browser: BrowserModel, strings: Strings, space: BrowserSpace, name: Boolean, held: Boolean, modifier: Modifier) {
    val label = spaceName(space, strings)
    val active = space.id == browser.app.activeSpaceId
    val tint = spaceColor(space.color)
    // A tab card dragged over it lights it in its colour: let go, and the tab moves here.
    val dropping = browser.cardDropSpace == space.id
    val grow by animateFloatAsState(if (dropping) 1.12f else 1f, Motion.snap.spec(), label = "drop")
    DisposableEffect(space.id) { onDispose { browser.spaceDropFrames.remove(space.id) } }
    val view = remember { BringIntoViewRequester() }
    var size by remember { mutableStateOf(IntSize.Zero) }
    val peek = with(LocalDensity.current) { (BarSize.target / 2).toPx() }
    LaunchedEffect(active, size, held) {
        if (active && !held) view.bringIntoView(Rect(-peek, 0f, size.width + peek, size.height.toFloat()))
    }
    Row(
        modifier.fillMaxHeight().widthIn(min = BarSize.target).testTag("bar-space-${space.id}")
            .bringIntoViewRequester(view)
            .onGloballyPositioned { browser.spaceDropFrames[space.id] = it.boundsInWindow() }.onSizeChanged { size = it }
            .graphicsLayer { scaleX = grow; scaleY = grow }
            .pressFeedback { browser.selectSpace(space.id) }
            .clearAndSetSemantics {
                contentDescription = if (active) strings.t("spaces.current", mapOf("space" to label)) else strings.t("tabs.switchSpace", mapOf("name" to label))
                role = Role.Button
                selected = active
            }
            .padding(vertical = Space.xs)
            .background(
                when {
                    dropping -> tint.copy(alpha = 0.35f)
                    active && browser.app.spaces.size > 1 -> Theme.colors.fill
                    else -> Color.Transparent
                },
                CircleShape,
            )
            .animateContentSize(Motion.snap.spec())
            .padding(horizontal = Space.md),
        horizontalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically,
    ) {
        SpaceGlyph(space, label, IconSize.control)
        if (name) {
            BayText(
                label, Modifier.widthIn(max = NAME_ROOM), variant = TextVariant.CALLOUT,
                weight = if (active) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1,
            )
        }
    }
}
