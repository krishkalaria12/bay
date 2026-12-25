package bay.app.browser

import androidx.compose.ui.draw.shadow
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import kotlin.math.floor
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserTab
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme

/** Holding Tabs: whether the row of spaces is up, what's under the finger, and where things are. */
internal class SpaceSlide {
    var sliding by mutableStateOf(false)
    var target by mutableStateOf<SlideTarget?>(null)
    /** The row's place in the window, and the Tabs button's, to turn the finger's drag into a place in the row. */
    var row = androidx.compose.ui.geometry.Rect.Zero
    var button = Offset.Zero
    var moved = 0f
    var origin = ""
    var previews = emptyList<BrowserTab>()
    val targets = mutableMapOf<SlideTarget, Rect>()

    fun dismiss() {
        sliding = false
        target = null
        previews = emptyList()
        targets.clear()
    }
}

/** What a held Tabs button's finger is over in the row of spaces. */
internal sealed interface SlideTarget {
    data class Space(val index: Int) : SlideTarget
    data object Add : SlideTarget
    data class Recent(val id: String) : SlideTarget
    data class Trail(val forward: Boolean) : SlideTarget
}

private val SLIDE_CELL = 52.dp

/** An opaque surface with the bar buttons' edge, so the page never shows through the spaces. */
@Composable
private fun Modifier.slideSurface(shape: androidx.compose.ui.graphics.Shape): Modifier {
    val colors = Theme.colors
    return shadow(12.dp, shape, clip = false).clip(shape).background(colors.background, shape).border(1.dp, colors.hairline, shape)
}

/**
 * The column of spaces above a held Tabs button: each space's glyph in a cell of its own, the nearest space at the
 * bottom, the one under the finger larger with its name over the column, the space showing on a soft circle, and a
 * new space on top.
 */
@Composable
private fun SpaceSlideColumn(browser: BrowserModel, strings: Strings, slide: SpaceSlide, modifier: Modifier) {
    val spaces = browser.app.spaces
    val targetName = when (val target = slide.target) {
        is SlideTarget.Space -> spaces.getOrNull(target.index)?.let { spaceName(it, strings) }
        SlideTarget.Add -> strings.t("tabsMenu.newSpace")
        is SlideTarget.Recent, is SlideTarget.Trail, null -> null
    }
    Column(modifier, horizontalAlignment = Alignment.Start, verticalArrangement = Arrangement.spacedBy(Space.xs)) {
    // What's under the finger, named over the column: outside its rounded surface, which would cut it off.
    if (targetName != null) {
        BayText(
            targetName, Modifier.slideSurface(CircleShape).padding(horizontal = Space.sm, vertical = 2.dp),
            variant = TextVariant.FOOTNOTE, weight = androidx.compose.ui.text.font.FontWeight.SemiBold, maxLines = 1,
        )
    }
    Column(
        Modifier.width(SLIDE_CELL).slideSurface(RoundedCornerShape(SLIDE_CELL / 2)).padding(vertical = Space.sm)
            .onGloballyPositioned { slide.row = it.boundsInWindow() }
            .clearAndSetSemantics {}.testTag("space-slide-row"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(SLIDE_CELL), contentAlignment = Alignment.Center) {
            val adding = slide.target == SlideTarget.Add
            if (adding) Box(Modifier.size(44.dp).background(Theme.colors.fill, CircleShape))
            BayIconView(BayIcon.ADD, size = if (adding) IconSize.control else IconSize.row, color = if (adding) Theme.colors.foreground else Theme.colors.muted)
        }
        spaces.withIndex().reversed().forEach { (index, space) ->
            val hovered = slide.target == SlideTarget.Space(index)
            val name = spaceName(space, strings)
            Box(Modifier.size(SLIDE_CELL), contentAlignment = Alignment.Center) {
                // The space showing sits on a soft circle; the one under the finger on a wash of its own colour.
                if (hovered) Box(Modifier.size(44.dp).background(spaceColor(space.color).copy(alpha = 0.22f), CircleShape))
                else if (space.id == browser.app.activeSpaceId) Box(Modifier.size(40.dp).background(Theme.colors.fill, CircleShape))
                SpaceGlyph(space, name, if (hovered) 30.dp else 24.dp)
            }
        }
    }
    }
}

/** The cell under a point in the window, counting up from the column's bottom; nothing far to either side of it. */
private fun SpaceSlide.targetAt(point: Offset, count: Int, cell: Float, inset: Float): SlideTarget? {
    targets.entries.firstOrNull { it.value.contains(point) }?.let { return it.key }
    if (row.height <= 0f || point.x < row.left - inset || point.x > row.right + inset) return null
    val index = kotlin.math.floor((row.bottom - inset - point.y) / cell).toInt()
    return when {
        index == count -> SlideTarget.Add
        index in 0 until count -> SlideTarget.Space(index)
        else -> null
    }
}

/**
 * Tabs, with the open tabs' count. Holding it brings the column of spaces, the one showing on a soft grey circle: slide
 * to one and lift to switch, or to + for a new one. Lifting without sliding puts it away. TalkBack, which can't hold and
 * slide, gets each other space, a new one, and the tabs used before and after this one as actions.
 */
@Composable
internal fun TabsButton(browser: BrowserModel, strings: Strings, slide: SpaceSlide) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    val density = LocalDensity.current
    // As the tab view counts them: a pinned site's open tab shows in Pinned, not among the tabs.
    val count = browser.switcherTabs.size
    val spaced = app.spaces.size > 1
    val space = browser.activeSpace
    val tabsLabel = if (count > 1) strings.t("bar.tabsOpen", mapOf("count" to "$count")) else strings.t("bar.tabs")
    val label = if (spaced && space != null) strings.t("bar.inSpace", mapOf("label" to tabsLabel, "space" to spaceName(space, strings))) else tabsLabel
    // When a hold last let go, so the click its lift also makes doesn't open the tab view.
    var holdEnded by remember { mutableStateOf(0L) }
    val cell = with(density) { SLIDE_CELL.toPx() }
    val inset = with(density) { Space.sm.toPx() }
    val hold = Modifier.pointerInput(app.spaces.size, app.activeTabId, browser.locked) {
        detectDragGesturesAfterLongPress(
            onDragStart = {
                slide.moved = 0f
                slide.origin = app.activeTabId
                slide.previews = browser.recentChoices.take(3)
                slide.sliding = true
                Haptics.hold(view)
            },
            onDrag = { change, amount ->
                slide.moved += amount.getDistance()
                val next = if (slide.moved > 12.dp.toPx()) slide.targetAt(slide.button + change.position, app.spaces.size, cell, inset) else null
                if (next != slide.target) {
                    slide.target = next
                    if (next != null) Haptics.select(view)
                }
            },
            onDragEnd = {
                // The row goes first: switching space can take this button away before the gesture ends.
                val target = slide.target.takeIf { slide.sliding && !browser.tabChoicesLocked && slide.origin == app.activeTabId }
                slide.dismiss()
                holdEnded = android.os.SystemClock.uptimeMillis()
                when (target) {
                    is SlideTarget.Space -> app.spaces.getOrNull(target.index)?.let { browser.switchSpace(it.id) }
                    SlideTarget.Add -> browser.newSpace()
                    is SlideTarget.Recent -> browser.pickRecent(target.id)
                    is SlideTarget.Trail -> browser.jumpTab(target.forward)
                    null -> Unit
                }
            },
            onDragCancel = {
                slide.dismiss()
                holdEnded = android.os.SystemClock.uptimeMillis()
            },
        )
    }
    // A gesture cut short by the button leaving (the bar changing under it) never ends; the row goes with the button.
    androidx.compose.runtime.DisposableEffect(app.spaces.size, app.activeTabId, browser.locked) {
        onDispose { slide.dismiss() }
    }
    Box(
        Modifier.onGloballyPositioned { slide.button = it.positionInWindow() }.then(hold)
            .semantics {
                customActions = app.spaces.filter { it.id != app.activeSpaceId }.map { other ->
                    androidx.compose.ui.semantics.CustomAccessibilityAction(strings.t("tabs.switchSpace", mapOf("name" to spaceName(other, strings)))) {
                        browser.switchSpace(other.id)
                        true
                    }
                } + androidx.compose.ui.semantics.CustomAccessibilityAction(strings.t("tabsMenu.newSpace")) {
                    browser.newSpace()
                    true
                } + listOf(false, true).filter { app.store.canJumpTab(it) }.map { forward ->
                    androidx.compose.ui.semantics.CustomAccessibilityAction(strings.t(if (forward) "tabs.trailForward" else "tabs.trailBack")) {
                        browser.jumpTab(forward)
                        true
                    }
                }
            },
    ) {
        BarButton(
            "bar-tabs", label,
            {
                // A hold's lift comes as a click too.
                if (!slide.sliding && android.os.SystemClock.uptimeMillis() - holdEnded > 400) browser.tapTabs()
            },
            bare = true,
        ) { TabStack(browser, count) }
        // The spaces stand in a column above the button while it's held, the nearest first. It's placed without taking
        // room in the bar.
        if (slide.sliding && !browser.tabChoicesLocked) {
            if (slide.previews.isNotEmpty() || app.store.canJumpTab(false) || app.store.canJumpTab(true)) {
                RecentSlide(browser, strings, slide, Modifier.align(Alignment.BottomCenter).layout { measurable, _ ->
                    val panel = measurable.measure(androidx.compose.ui.unit.Constraints())
                    layout(0, 0) {
                        panel.placeRelative((SLIDE_CELL / 2 + Space.sm).roundToPx(), -panel.height - (BarSize.height + Space.md).roundToPx())
                    }
                })
            }
            SpaceSlideColumn(
                browser, strings, slide,
                Modifier.align(Alignment.BottomCenter).layout { measurable, _ ->
                    val column = measurable.measure(androidx.compose.ui.unit.Constraints())
                    // The cells stand over the button; a long name grows to the side the screen has room on.
                    val cell = SLIDE_CELL.roundToPx()
                    val x = if (layoutDirection == LayoutDirection.Rtl) cell / 2 - column.width else -cell / 2
                    layout(0, 0) { column.place(x, -column.height - (BarSize.height + Space.md).roundToPx()) }
                },
            )
        }
    }
}

/** Draw the frozen slots beside the Space selector. Only the original Tabs gesture can commit. */
@Composable
private fun RecentSlide(browser: BrowserModel, strings: Strings, slide: SpaceSlide, modifier: Modifier) {
    val colors = Theme.colors
    val slots = slide.previews
    val tabs = browser.app.tabs
    val selected = slots.firstOrNull { tab -> slide.target == SlideTarget.Recent(tab.id) && tabs.any { it.id == tab.id } }
    val shape = RoundedCornerShape(Radius.control)
    Column(
        modifier.width(222.dp).slideSurface(RoundedCornerShape(Radius.card)).padding(Space.sm)
            .clearAndSetSemantics {}.testTag("recent-slide"),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        if (slots.isNotEmpty()) {
            BayText(
                selected?.let { it.title.ifEmpty { hostOf(it.url) } } ?: strings.t("tabs.recent"),
                variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, maxLines = 1,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
                slots.forEach { tab ->
                    val live = tabs.any { it.id == tab.id && it.private == tab.private }
                    val key = SlideTarget.Recent(tab.id)
                    // Reserve the closed card's slot so its neighbour cannot move under the finger.
                    val surface = if (live) Modifier.clip(shape).background(colors.fill)
                        .border(if (slide.target == key) 3.dp else 0.dp, if (slide.target == key) colors.accent else Color.Transparent, shape)
                        .onGloballyPositioned { slide.targets[key] = it.boundsInWindow() } else Modifier
                    Box(Modifier.weight(1f).height(84.dp).then(surface), contentAlignment = Alignment.Center) {
                        if (live) {
                            val bitmap = rememberFileImage(tab.snapshot, with(LocalDensity.current) { 128.dp.roundToPx() })
                            if (bitmap != null) Image(bitmap, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                            else SiteIcon(browser.app, tab.url, 24.dp)
                        }
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
            listOf(false, true).forEach { forward ->
                val key = SlideTarget.Trail(forward)
                val enabled = browser.app.store.canJumpTab(forward)
                Row(
                    Modifier.weight(1f).sizeIn(minHeight = 44.dp).alpha(if (enabled) 1f else 0.4f)
                        .background(if (slide.target == key) colors.accent.copy(alpha = 0.32f) else colors.fill, shape)
                        .onGloballyPositioned { if (enabled) slide.targets[key] = it.boundsInWindow() else slide.targets.remove(key) }
                        .padding(horizontal = Space.xs),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    BayIconView(if (forward) BayIcon.FORWARD else BayIcon.BACK, size = IconSize.small, color = colors.foreground)
                    BayText(strings.t(if (forward) "tabs.trailForward" else "tabs.trailBack"), variant = TextVariant.CAPTION, maxLines = 2)
                }
            }
        }
    }
}

/**
 * The Tabs button's face, as Arc Search draws it: the tabs used last before the one showing, as two small fanned cards
 * of their pictures, with the open tabs' count on a badge at their corner from two tabs on. The button's label says the
 * count, so TalkBack skips it.
 */
@Composable
private fun TabStack(browser: BrowserModel, count: Int) {
    val colors = Theme.colors
    val cards = browser.recentTabs
    Box(Modifier.size(26.dp, 30.dp).testTag("tab-count").clearAndSetSemantics {}) {
        cards.reversed().forEachIndexed { index, tab ->
            val front = index == cards.size - 1
            TabStackCard(
                browser.app, tab, 19.dp, 26.dp,
                Modifier.offset(x = if (front && cards.size > 1) 7.dp else 3.5.dp, y = if (front) 1.dp else 3.dp)
                    .graphicsLayer { rotationZ = if (cards.size == 1) 0f else if (front) 6f else -9f },
            )
        }
        if (count > 1) {
            Box(
                // On one line however many there are: the badge grows past the cards rather than wrapping inside them.
                Modifier.align(Alignment.TopEnd).offset(x = 12.dp, y = (-8).dp)
                    .wrapContentSize(Alignment.TopEnd, unbounded = true)
                    .sizeIn(minWidth = 16.dp, minHeight = 16.dp)
                    .border(1.5.dp, colors.surface, CircleShape)
                    .background(colors.foreground, CircleShape).padding(horizontal = 4.dp),
                contentAlignment = Alignment.Center,
            ) {
                BayText(if (count > 99) "99+" else "$count", variant = TextVariant.MICRO, weight = FontWeight.Bold, color = colors.background, maxLines = 1)
            }
        }
    }
}

/** One of the Tabs button's small cards: the tab's picture from its top, else its site's icon on the card. */
@Composable
private fun TabStackCard(app: bay.app.AppModel, tab: bay.core.BrowserTab, width: Dp, height: Dp, modifier: Modifier) {
    val colors = Theme.colors
    val shape = RoundedCornerShape(4.dp)
    val picture = rememberFileImage(tab.snapshot, with(LocalDensity.current) { (width * 3).roundToPx() })
    Box(
        modifier.size(width, height).shadow(2.dp, shape).background(colors.surface, shape)
            .border(1.dp, colors.foreground.copy(alpha = 0.18f), shape).clip(shape),
        contentAlignment = Alignment.Center,
    ) {
        when {
            picture != null -> Image(picture, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = androidx.compose.ui.layout.ContentScale.Crop)
            tab.url.isNotEmpty() -> SiteIcon(app, tab.url, width * 0.55f)
        }
    }
}
