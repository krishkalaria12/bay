package bay.app.browser

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInParent
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.besideScreen
import bay.design.elevated
import bay.design.pressFeedback
import bay.design.reducedMotion

/**
 * One choice in a held button's menu. A space has its own mark in place of the icon, and is ticked when it's `current`;
 * a tab stands among the pictures over the lines. A screen reader's action is named `spoken`.
 */
internal class HoldItem(
    val id: String, val label: String, val icon: BayIcon, val spoken: String = label, val space: BrowserSpace? = null,
    val tab: BrowserTab? = null, val current: Boolean = false, val pick: () -> Unit,
)

/** Where a held button's menu stands: over the button's start, or against the bar's end. */
internal enum class HoldSide { START, END }

/**
 * The menu a held button of the bar opens above it. The finger that held can slide to a line and let go there, in one
 * movement; let go anywhere else, the menu stays to be tapped.
 */
internal class HoldMenu {
    var items by mutableStateOf(emptyList<HoldItem>())
        private set

    /** What stands side by side over the lines: tabs, and small buttons under them. */
    var tiles by mutableStateOf(emptyList<HoldItem>())
        private set
    var open by mutableStateOf(false)
        private set
    var hovered by mutableStateOf<String?>(null)
        private set
    var side = HoldSide.START
        private set

    /** What it stands over, in the window. */
    var anchor = Rect.Zero
        private set

    /** Where the lines' column is in the window, and each line in it. The column grows in; these don't, so a slide is exact. */
    var origin = Offset.Zero
    val rows = HashMap<String, Rect>()

    private var travelled = 0f

    fun show(items: List<HoldItem>, side: HoldSide, anchor: Rect, tiles: List<HoldItem> = emptyList()) {
        if (items.isEmpty()) return
        this.items = items
        this.tiles = tiles
        this.side = side
        this.anchor = anchor
        rows.clear()
        hovered = null
        travelled = 0f
        open = true
    }

    fun close() {
        open = false
        hovered = null
    }

    /** The finger moved to `point` in the window; true when it came onto another line. A held finger's tremble isn't a slide. */
    fun slide(point: Offset, amount: Float, slop: Float): Boolean {
        travelled += amount
        if (travelled < slop) return false
        val over = holdRow(rows, point - origin)
        if (over == hovered) return false
        hovered = over
        return over != null
    }

    /** The finger let go: the line under it is picked, and none leaves the menu up. */
    fun lift() {
        (items + tiles).firstOrNull { it.id == hovered }?.let(::pick)
    }

    fun pick(item: HoldItem) {
        close()
        item.pick()
    }
}

/** The line at a point, counting only its height: a finger a little beside the menu still means the line next to it. */
internal fun holdRow(rows: Map<String, Rect>, point: Offset): String? =
    (rows.entries.firstOrNull { (_, row) -> row.contains(point) } ?: rows.entries.firstOrNull { (_, row) -> point.y >= row.top && point.y < row.bottom && point.x > row.left - BESIDE && point.x < row.right + BESIDE })?.key

/** How far beside a line a sliding finger still counts, in pixels. */
private const val BESIDE = 60f

/**
 * Opens [menu] when this button is held, and follows the finger over it until it lifts. Goes after the button's own
 * press, so the lift that ends a hold isn't a tap too. A screen reader, which can't hold and slide, gets every line as
 * an action.
 */
internal fun Modifier.holdMenu(
    menu: HoldMenu, side: HoldSide, anchor: () -> Rect, items: () -> List<HoldItem>, tiles: () -> List<HoldItem> = { emptyList() },
): Modifier = composed {
    val view = LocalView.current
    val latest by rememberUpdatedState(items)
    val beside by rememberUpdatedState(tiles)
    val under by rememberUpdatedState(anchor)
    val here = remember { arrayOf(Offset.Zero) }
    onGloballyPositioned { here[0] = it.positionInWindow() }.pointerInput(menu) {
        detectDragGesturesAfterLongPress(
            onDragStart = {
                menu.show(latest(), side, under(), beside())
                if (menu.open) Haptics.hold(view)
            },
            onDrag = { change, amount ->
                if (menu.open && menu.slide(here[0] + change.position, amount.getDistance(), viewConfiguration.touchSlop)) Haptics.select(view)
            },
            onDragEnd = { if (menu.open) menu.lift() },
            onDragCancel = menu::close,
        )
    }
}

/** A held menu's lines as a screen reader's actions. */
internal fun List<HoldItem>.asActions(): List<CustomAccessibilityAction> = map { item ->
    CustomAccessibilityAction(item.spoken) {
        item.pick()
        true
    }
}

private val WIDTH = 232.dp
private val ROW = 50.dp

/** The least a line gives up its height to, when many spaces have to be reached in one slide. */
private val SMALL_ROW = 32.dp
private val TILE = 84.dp
private val CORNER = 22.dp

/** How small the menu starts, growing out of the bar. */
private const val SMALL = 0.92f

/** The held button's menu over a dim screen, just above the bar. */
@Composable
internal fun HoldMenuLayer(app: AppModel, menu: HoldMenu, strings: Strings) {
    val shown by animateFloatAsState(if (menu.open) 1f else 0f, if (menu.open) Motion.snap.spec() else Motion.exit(), label = "hold")
    BackHandler(enabled = menu.open, onBack = menu::close)
    if (shown == 0f && !menu.open) return
    val colors = Theme.colors
    val reduced = reducedMotion()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val shape = RoundedCornerShape(CORNER)
    // Every line has to be on screen to be slid to: they give up height for that, and the pictures over them go first.
    val density = LocalDensity.current
    val room = with(density) { menu.anchor.top.toDp() } - WindowInsets.statusBars.asPaddingValues().calculateTopPadding() - Space.md - Space.sm
    val pictures = menu.tiles.filter { it.tab != null }
    val steps = menu.tiles.filter { it.tab == null }
    val over = (if (pictures.isEmpty()) 0.dp else TILE + Space.sm) + (if (steps.isEmpty()) 0.dp else ROW) + Space.sm
    val tiled = menu.tiles.isNotEmpty() && room >= over + SMALL_ROW * menu.items.size
    val line = ((if (tiled) room - over else room) / menu.items.size.coerceAtLeast(1)).coerceIn(SMALL_ROW, ROW)
    val beside = WindowInsets.besideScreen
    // The side of the screen the menu lines up with; Arabic's bar starts at the right.
    val right = (menu.side == HoldSide.END) != rtl
    Box(Modifier.fillMaxSize()) {
        Box(
            Modifier.fillMaxSize().graphicsLayer { alpha = shown }.background(colors.backdrop)
                .then(
                    if (menu.open) Modifier.testTag("hold-menu-close").semantics {
                        contentDescription = strings.t("tabSheet.close")
                        role = Role.Button
                        onClick { menu.close(); true }
                    }.pointerInput(Unit) { detectTapGestures { menu.close() } } else Modifier,
                ),
        )
        Column(
            Modifier.layout { measurable, constraints ->
                val card = measurable.measure(Constraints(maxWidth = WIDTH.roundToPx(), minWidth = WIDTH.roundToPx(), maxHeight = constraints.maxHeight))
                layout(constraints.maxWidth, constraints.maxHeight) {
                    val edge = Space.sm.roundToPx()
                    val least = beside.getLeft(this, layoutDirection) + edge
                    val x = (if (right) menu.anchor.right.toInt() - card.width else menu.anchor.left.toInt()).coerceIn(least, maxOf(least, constraints.maxWidth - beside.getRight(this, layoutDirection) - card.width - edge))
                    card.place(x, (menu.anchor.top.toInt() - card.height - Space.md.roundToPx()).coerceAtLeast(edge))
                }
            }
                .onGloballyPositioned { menu.origin = it.positionInWindow() }
                .graphicsLayer {
                    alpha = shown
                    val scale = if (reduced) 1f else SMALL + (1 - SMALL) * shown
                    scaleX = scale
                    scaleY = scale
                    transformOrigin = TransformOrigin(if (right) 1f else 0f, 1f)
                }
                .elevated(Elevation.lifted, shape).clip(shape).background(colors.surface, shape).border(0.5.dp, colors.hairline, shape)
                .testTag("hold-menu"),
        ) {
            if (tiled) {
                if (pictures.isNotEmpty()) TileRow { pictures.forEach { TabTile(app, menu, it) } }
                if (steps.isNotEmpty()) TileRow { steps.forEach { StepTile(menu, it) } }
            }
            menu.items.forEach { item -> Line(menu, item, line) }
        }
    }
}

@Composable
private fun TileRow(content: @Composable RowScope.() -> Unit) = Row(
    Modifier.fillMaxWidth().padding(horizontal = Space.sm).padding(top = Space.sm),
    horizontalArrangement = Arrangement.spacedBy(Space.xs), content = content,
)

/** One of the tabs used last: its picture, or its site's icon when it keeps none. */
@Composable
private fun RowScope.TabTile(app: AppModel, menu: HoldMenu, item: HoldItem) {
    val tab = item.tab ?: return
    val shape = RoundedCornerShape(Radius.control)
    Box(
        tile(menu, item).height(TILE).clip(shape).background(Theme.colors.fill, shape)
            .then(if (menu.hovered == item.id) Modifier.border(3.dp, Theme.colors.accent, shape) else Modifier),
        contentAlignment = Alignment.Center,
    ) {
        val picture = rememberFileImage(tab.snapshot, with(LocalDensity.current) { TILE.roundToPx() })
        if (picture != null) Image(picture, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
        else SiteIcon(app, tab.url, IconSize.control)
    }
}

@Composable
private fun RowScope.StepTile(menu: HoldMenu, item: HoldItem) {
    val shape = RoundedCornerShape(Radius.control)
    Row(
        tile(menu, item).heightIn(min = ROW - Space.sm)
            .background(if (menu.hovered == item.id) Theme.colors.accent.copy(alpha = 0.32f) else Theme.colors.fill, shape).padding(horizontal = Space.sm),
        horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(item.icon, size = IconSize.small)
        BayText(item.label, variant = TextVariant.CAPTION, maxLines = 2)
    }
}

/** What every tile is: named, tapped, and found by the finger that slides. Its row stands right in the menu's column. */
private fun RowScope.tile(menu: HoldMenu, item: HoldItem): Modifier =
    Modifier.weight(1f).testTag(item.id)
        .onGloballyPositioned { here -> here.parentLayoutCoordinates?.let { menu.rows[item.id] = here.boundsInParent().translate(it.positionInParent()) } }
        .pressFeedback { menu.pick(item) }
        .clearAndSetSemantics {
            contentDescription = item.spoken
            role = Role.Button
            onClick { menu.pick(item); true }
        }

@Composable
private fun Line(menu: HoldMenu, item: HoldItem, height: Dp) {
    val colors = Theme.colors
    val lit = menu.hovered == item.id
    Row(
        Modifier.fillMaxWidth().heightIn(min = height).testTag(item.id)
            .onGloballyPositioned { menu.rows[item.id] = it.boundsInParent() }
            .background(if (lit) colors.fill else Color.Transparent)
            .semantics(mergeDescendants = true) { role = Role.Button; if (item.current) selected = true }
            .pressFeedback { menu.pick(item) }
            .padding(horizontal = Space.lg, vertical = if (height < ROW) 0.dp else Space.sm),
        horizontalArrangement = Arrangement.spacedBy(Space.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (item.space != null) SpaceGlyph(item.space, item.label, IconSize.control)
        else BayIconView(item.icon, size = IconSize.control, color = colors.muted)
        BayText(item.label, Modifier.weight(1f), maxLines = if (item.space != null || height < ROW) 1 else 2)
        if (item.current) BayIconView(BayIcon.CHECK, size = IconSize.small, color = colors.accent)
    }
}
