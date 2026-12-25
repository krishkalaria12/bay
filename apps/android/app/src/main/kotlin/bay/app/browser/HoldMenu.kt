package bay.app.browser

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.layout.boundsInParent
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Space
import bay.design.Theme
import bay.design.elevated
import bay.design.pressFeedback
import bay.design.reducedMotion

/** One line of a held button's menu. */
internal class HoldItem(val id: String, val label: String, val icon: BayIcon, val pick: () -> Unit)

/** Where a held button's menu stands: over the button's start, or against the bar's end. */
internal enum class HoldSide { START, END }

/**
 * The menu a held button of the bar opens above it. The finger that held can slide to a line and let go there, in one
 * movement; let go anywhere else, the menu stays to be tapped.
 */
internal class HoldMenu {
    var items by mutableStateOf(emptyList<HoldItem>())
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

    fun show(items: List<HoldItem>, side: HoldSide, anchor: Rect) {
        if (items.isEmpty()) return
        this.items = items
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
        items.firstOrNull { it.id == hovered }?.let(::pick)
    }

    fun pick(item: HoldItem) {
        close()
        item.pick()
    }
}

/** The line at a point, counting only its height: a finger a little beside the menu still means the line next to it. */
internal fun holdRow(rows: Map<String, Rect>, point: Offset): String? =
    rows.entries.firstOrNull { (_, row) -> point.y >= row.top && point.y < row.bottom && point.x > row.left - BESIDE && point.x < row.right + BESIDE }?.key

/** How far beside a line a sliding finger still counts, in pixels. */
private const val BESIDE = 60f

/**
 * Opens [menu] when this button is held, and follows the finger over it until it lifts. Goes after the button's own
 * press, so the lift that ends a hold isn't a tap too. A screen reader, which can't hold and slide, gets every line as
 * an action.
 */
internal fun Modifier.holdMenu(menu: HoldMenu, side: HoldSide, anchor: () -> Rect, items: () -> List<HoldItem>): Modifier = composed {
    val view = LocalView.current
    val latest by rememberUpdatedState(items)
    val under by rememberUpdatedState(anchor)
    val here = remember { arrayOf(Offset.Zero) }
    onGloballyPositioned { here[0] = it.positionInWindow() }.pointerInput(menu) {
        detectDragGesturesAfterLongPress(
            onDragStart = {
                menu.show(latest(), side, under())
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
    CustomAccessibilityAction(item.label) {
        item.pick()
        true
    }
}

private val WIDTH = 232.dp
private val ROW = 50.dp
private val CORNER = 22.dp

/** How small the menu starts, growing out of the bar. */
private const val SMALL = 0.92f

/** The held button's menu over a dim screen, just above the bar. */
@Composable
internal fun HoldMenuLayer(menu: HoldMenu, strings: Strings) {
    val shown by animateFloatAsState(if (menu.open) 1f else 0f, if (menu.open) Motion.snap.spec() else Motion.exit(), label = "hold")
    BackHandler(enabled = menu.open, onBack = menu::close)
    if (shown == 0f && !menu.open) return
    val colors = Theme.colors
    val reduced = reducedMotion()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val shape = RoundedCornerShape(CORNER)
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
                    val x = (if (right) menu.anchor.right.toInt() - card.width else menu.anchor.left.toInt()).coerceIn(edge, maxOf(edge, constraints.maxWidth - card.width - edge))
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
            menu.items.forEach { item ->
                val lit = menu.hovered == item.id
                Row(
                    Modifier.fillMaxWidth().heightIn(min = ROW).testTag(item.id)
                        .onGloballyPositioned { menu.rows[item.id] = it.boundsInParent() }
                        .background(if (lit) colors.fill else Color.Transparent)
                        .semantics(mergeDescendants = true) { role = Role.Button }
                        .pressFeedback { menu.pick(item) }
                        .padding(horizontal = Space.lg, vertical = Space.sm),
                    horizontalArrangement = Arrangement.spacedBy(Space.md),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    BayIconView(item.icon, size = IconSize.control, color = colors.muted)
                    BayText(item.label, Modifier.weight(1f), maxLines = 2)
                }
            }
        }
    }
}
