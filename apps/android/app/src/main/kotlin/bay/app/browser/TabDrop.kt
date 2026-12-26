package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.PinKind
import bay.design.BayText
import bay.design.Elevation
import bay.design.Haptics
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import kotlin.math.abs
import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.ui.layout.LocalPinnableContainer

internal sealed interface Landing {
    data class Edge(val right: Boolean, val beside: String) : Landing
    data class Card(val id: String) : Landing
    data class Stack(val id: String) : Landing
    data class Pin(val id: String, val essential: Boolean) : Landing
    data class Folder(val id: String) : Landing
    data object Pinned : Landing
    data object Unpin : Landing
}

internal data class Slot(val target: Landing, val after: Boolean = false)

/** A single coordinate system for the cards, pinned rows and the Space strip, including during edge scroll. */
internal class TabDrop(val browser: BrowserModel, val direction: LayoutDirection) {
    val frames = mutableMapOf<Landing, LayoutCoordinates>()
    var source by mutableStateOf<Landing?>(null)
        private set
    var pointer by mutableStateOf(Offset.Zero)
        private set
    var slot by mutableStateOf<Slot?>(null)
        private set

    /** The cards, which scroll while something is carried to their top or foot. */
    var scroll: ScrollableState? = null

    fun point(key: Landing, position: Offset) {
        source = key
        pointer = position
        update()
    }

    fun update() {
        val from = source ?: return
        if (from is Landing.Card) browser.cardDragged(pointer)
        // The temporary edge targets cover part of the grid. They win over cards and pins below.
        val edge = if (from is Landing.Card) frames.entries.firstOrNull { (key, coords) ->
            key is Landing.Edge && coords.isAttached && coords.boundsInWindow().contains(pointer)
        }?.key else null
        if (browser.cardDropSpace != null || edge != null) {
            slot = if (browser.cardDropSpace == null && edge != null) Slot(edge) else null
            return
        }
        slot = frames.firstNotNullOfOrNull { (key, coordinates) ->
            if (key is Landing.Edge || key == from || !coordinates.isAttached) return@firstNotNullOfOrNull null
            val rect = coordinates.boundsInWindow()
            if (rect.isEmpty || !rect.contains(pointer)) return@firstNotNullOfOrNull null
            when {
                key is Landing.Card || key is Landing.Stack -> {
                    if (from is Landing.Pin) Slot(Landing.Unpin)
                    else if (from is Landing.Card && browser.switcherTabs.any { it.id == from.id && it.organizable }) {
                        if (key is Landing.Card && browser.app.tabs.none { it.id == key.id && it.organizable }) return@firstNotNullOfOrNull null
                        val group = browser.app.tabGroups.firstOrNull { group ->
                            when (key) {
                                is Landing.Card -> key.id in group.tabIds
                                is Landing.Stack -> key.id == group.id
                            }
                        }
                        if (group != null && from.id in group.tabIds) null else Slot(key)
                    } else null
                }
                key == Landing.Unpin -> if (from is Landing.Pin) Slot(key) else null
                from is Landing.Card && browser.switcherTabs.none { it.id == from.id && it.organizable } -> null
                key is Landing.Pin -> {
                    val sameUrl = from is Landing.Card && browser.app.pins.firstOrNull { it.id == key.id }?.url ==
                        browser.app.tabs.firstOrNull { it.id == from.id }?.url
                    val after = if (!key.essential) pointer.y > rect.center.y
                        else if (direction == LayoutDirection.Rtl) pointer.x < rect.center.x else pointer.x > rect.center.x
                    if (sameUrl) null else Slot(key, after)
                }
                key == Landing.Pinned -> {
                    // The header sits above loose rows. Show and use the same first slot even
                    // when reordering an existing pin or replacing a duplicate URL.
                    val moving = (from as? Landing.Pin)?.id
                    val url = (from as? Landing.Card)?.let { card -> browser.app.tabs.firstOrNull { it.id == card.id }?.url }
                    val first = browser.app.pins.firstOrNull {
                        it.kind == PinKind.ROW && it.folderId == null && it.id != moving && it.url != url
                    }
                    Slot(if (first == null) key else Landing.Pin(first.id, false))
                }
                else -> Slot(key)
            }
        }
    }

    fun clear() {
        slot = null
        source = null
        browser.cardDragged(null)
    }

    fun commit(): Boolean {
        val from = source
        val where = slot
        val space = browser.cardDropSpace
        clear()
        val app = browser.app
        val tabs = browser.organizer
        val card = (from as? Landing.Card)?.let { key -> browser.switcherTabs.firstOrNull { it.id == key.id } }
        val pin = (from as? Landing.Pin)?.let { key -> app.pins.firstOrNull { it.id == key.id } }
        if (card != null && space != null) {
            browser.moveTab(card, space)
            return false
        }
        val target = where?.target ?: return false
        if (target is Landing.Edge) {
            if (card == null || target.beside != app.activeTabId || frames[target]?.isAttached != true) return false
            return if (target.right) browser.pairTabs(target.beside, card.id) else browser.pairTabs(card.id, target.beside)
        }
        if (target == Landing.Unpin && pin != null) {
            return browser.unpin(pin)
        }
        if (target is Landing.Stack || target is Landing.Card) {
            if (card == null || !card.organizable) return false
            val group = app.tabGroups.firstOrNull {
                if (target is Landing.Stack) it.id == target.id else (target as Landing.Card).id in it.tabIds
            }
            if (group != null) return tabs.add(listOf(card.id), group)
            if (target is Landing.Card && tabs.eligible.any { it.id == target.id }) {
                tabs.present(TabTask(listOf(target.id, card.id), TabTool.EDIT))
            }
            return false
        }
        val beside = if (target is Landing.Pin) app.pins.firstOrNull { it.id == target.id } ?: return false else null
        val folder = (target as? Landing.Folder)?.id ?: beside?.folderId
        val kind = beside?.kind ?: PinKind.ROW
        val moved = when {
            card != null -> tabs.pin(listOf(card.id), kind, folder, beside?.id, where.after, drop = true)
            pin != null -> browser.movePin(pin, kind, folder, beside?.id, where.after)
            else -> false
        }
        if (moved && folder != null) browser.pinFolderToggles[folder] = true
        return moved
    }
}

@Composable
internal fun Modifier.landing(drop: TabDrop, key: Landing): Modifier {
    DisposableEffect(drop, key) { onDispose { drop.frames.remove(key) } }
    val accent = Theme.colors.accent
    val slot = drop.slot
    val current = slot?.target == key
    return onGloballyPositioned { drop.frames[key] = it }.drawWithContent {
        drawContent()
        if (current && key is Landing.Pin) {
            val thickness = 3.dp.toPx()
            val at = if (slot.after) 1f else 0f
            if (key.essential) {
                val side = if (layoutDirection == LayoutDirection.Rtl) 1f - at else at
                val x = thickness / 2 + side * (size.width - thickness)
                drawLine(accent, Offset(x, 0f), Offset(x, size.height), thickness)
            } else {
                val y = thickness / 2 + at * (size.height - thickness)
                drawLine(accent, Offset(0f, y), Offset(size.width, y), thickness)
            }
        } else if (current) {
            drawRoundRect(accent.copy(alpha = 0.25f), cornerRadius = androidx.compose.ui.geometry.CornerRadius(Radius.control.toPx()))
        }
    }
}

/**
 * Keep the source stationary, and composed while it's carried however far the cards scroll: its gesture goes with it.
 * Moving a layer under the pointer would move the gesture's coordinate system.
 */
@Composable
internal fun Modifier.carry(
    drop: TabDrop,
    key: Landing,
    enabled: Boolean = true,
    tap: () -> Unit,
    hold: () -> Unit,
): Modifier {
    val view = LocalView.current
    val latestTap by rememberUpdatedState(tap)
    val latestHold by rememberUpdatedState(hold)
    val list = LocalPinnableContainer.current
    val carried = drop.source == key
    DisposableEffect(carried, list) {
        val kept = if (carried) list?.pin() else null
        onDispose { kept?.release() }
    }
    return landing(drop, key).pointerInput(key, enabled, drop) {
        awaitEachGesture {
            val down = awaitFirstDown()
            var cancelled = false
            val up = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                waitForUpOrCancellation().also { if (it == null) cancelled = true }
            }
            if (up != null) {
                up.consume()
                latestTap()
                return@awaitEachGesture
            }
            if (cancelled || !enabled) return@awaitEachGesture
            val origin = drop.frames[key]?.takeIf { it.isAttached }?.localToWindow(down.position) ?: return@awaitEachGesture
            try {
                val released = drag(down.id) { change ->
                    val coords = drop.frames[key]?.takeIf { it.isAttached } ?: return@drag
                    val point = coords.localToWindow(change.position)
                    change.consume()
                    if (drop.source != null || (point - origin).getDistance() > 8.dp.toPx()) drop.point(key, point)
                }
                if (released) {
                    // Not a tap on what's behind it, too.
                    currentEvent.changes.forEach { it.consume() }
                    if (drop.source == null) {
                        Haptics.hold(view)
                        latestHold()
                    } else if (drop.commit()) Haptics.commit(view)
                }
            } finally {
                drop.clear()
            }
        }
    }.graphicsLayer { alpha = if (carried) 0.4f else 1f }
}

@Composable
internal fun CardCarryOverlay(drop: TabDrop, viewport: Rect, bottomInset: Float, strings: Strings) {
    val source = drop.source ?: return
    val browser = drop.browser
    val app = browser.app
    val density = LocalDensity.current
    val band = with(density) { 64.dp.toPx() }
    val speed = with(density) { 620.dp.toPx() }
    // Re-evaluate a stationary finger after scrolling exposes another row. Leave the frame
    // clock idle over a regular target or at either end of the list.
    LaunchedEffect(source, drop.pointer, viewport, bottomInset) {
        val y = drop.pointer.y
        val top = ((viewport.top + band - y) / band).coerceIn(0f, 1f)
        val bottom = ((y - viewport.bottom + bottomInset + band) / band).coerceIn(0f, 1f)
        val velocity = (bottom - top) * speed
        var previous = withFrameMillis { it }
        drop.update()
        while (abs(velocity) > 0.1f && browser.cardDropSpace == null) {
            val now = withFrameMillis { it }
            val travel = velocity * (now - previous).coerceAtMost(40) / 1000
            previous = now
            drop.update()
            if (abs(drop.scroll?.scrollBy(travel) ?: 0f) < 0.1f) break
        }
    }
    val card = (source as? Landing.Card)?.let { key -> app.tabs.firstOrNull { it.id == key.id } }
    val pin = (source as? Landing.Pin)?.let { key -> app.pins.firstOrNull { it.id == key.id } }
    val url = card?.url ?: pin?.url.orEmpty()
    val title = when {
        drop.slot?.target is Landing.Edge -> strings.t("tabPair.create")
        drop.slot?.target == Landing.Unpin -> strings.t("tabGroup.unpin")
        drop.slot?.target is Landing.Pin || drop.slot?.target is Landing.Folder || drop.slot?.target == Landing.Pinned -> strings.t("tabGroup.drop")
        drop.slot != null -> strings.t("tabGroup.group")
        else -> card?.title.orEmpty().ifEmpty { pin?.title.orEmpty() }.ifEmpty { displayUrl(url) }.ifEmpty { strings.t("tabs.newTab") }
    }
    val shape = RoundedCornerShape(Radius.tile)
    Row(
        Modifier.clearAndSetSemantics {}.graphicsLayer {
            translationX = (drop.pointer.x - viewport.left - size.width / 2f).coerceIn(0f, (viewport.width - size.width).coerceAtLeast(0f))
            translationY = (drop.pointer.y - viewport.top - size.height - 14.dp.toPx()).coerceAtLeast(0f)
        }.widthIn(max = 200.dp).elevated(Elevation.lifted, shape).background(Theme.colors.surface, shape).padding(Space.md),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        if (url.isNotEmpty() && card?.private != true) SiteIcon(app, url, 22.dp)
        BayText(title, variant = TextVariant.CALLOUT, maxLines = 1)
    }
}
