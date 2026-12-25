package bay.design

import androidx.activity.BackEventCompat
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.animate
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** The words a sheet's chrome needs, in the app's language (the design system has no catalog of its own). */
data class SheetWords(val close: String, val back: String)

/** How much of the screen a sheet that holds more than that takes at first; a pull up gives it the rest. */
private const val REST_FRACTION = 0.62f
private val MAX_WIDTH = 560.dp

/** What stays free above a sheet at its full height, under the status bar. */
private val TOP_GAP = 8.dp

/** Under this height a sheet takes the whole screen. */
private val SHORT = 480.dp
private val GRABBER_HEIGHT = 17.dp

/** How far a back gesture held to its end takes the page along; letting go does the rest. */
private const val PEEK = 0.35f

/** How far the same gesture lowers a sheet on its first page, as a part of its height. */
private const val PEEK_DOWN = 0.12f

/**
 * One page of a sheet. Its title stands centred on top; a page behind another ([onBack]) has it at the foot instead,
 * beside the round button that goes back, where the thumb is.
 */
class SheetPage(
    val title: String,
    val testID: String,
    val words: SheetWords,
    /** Goes to the page before this one; null on the sheet's first. */
    val onBack: (() -> Unit)? = null,
    /** How many steps in from the sheet's first page. */
    val level: Int = if (onBack == null) 0 else 1,
    /** Tells one page from another where the test id doesn't. */
    val key: String = "$testID/$level",
    /** The scrolling of the rows when the page keeps it itself (a long list that only draws what shows). */
    val scroll: Modifier? = null,
    /** Takes the title's place on the first page (the page menu's site, say). */
    val header: (@Composable RowScope.() -> Unit)? = null,
    val accessory: (@Composable RowScope.() -> Unit)? = null,
    /** A row of the page's own at the foot, in place of its title: the bar's, for the menu that grows out of it. */
    val foot: (@Composable () -> Unit)? = null,
    val content: @Composable ColumnScope.() -> Unit,
)

/** A sheet of one page. See [BaySheet]. [rest] is given for one that leaves more of what is behind it in sight. */
@Composable
fun PanelSheet(
    visible: Boolean,
    title: String,
    testID: String,
    words: SheetWords,
    onClose: () -> Unit,
    onBack: (() -> Unit)? = null,
    level: Int = if (onBack == null) 0 else 1,
    key: String = "$testID/$level",
    tall: Boolean = false,
    scrollModifier: Modifier? = null,
    header: (@Composable RowScope.() -> Unit)? = null,
    accessory: (@Composable RowScope.() -> Unit)? = null,
    onLift: (() -> Unit)? = null,
    rest: Float = REST_FRACTION,
    content: @Composable ColumnScope.() -> Unit,
) = BaySheet(
    visible, SheetPage(title, testID, words, onBack, level, key, scrollModifier, header, accessory, content = content), onClose, tall, onLift, rest,
)

/**
 * Bay's sheet: along the bottom edge over a dim backdrop, as tall as what it holds up to 62% of the screen, then to the
 * top on a pull. It's dragged from anywhere once its list is at the top. Its pages slide sideways inside it when [wanted]
 * changes to one of another key, and Back, the gesture too, goes a page up before it closes. There's no close button: a
 * tap on the backdrop, a drag down or Back closes it.
 *
 * [tall]: it opens at its full height, for one that holds a picture of a page. [onLift]: what a pull up on it does
 * instead of making it taller. [rest]: how much of the screen it covers at first, at most. [grows]: it grows up out of
 * the bar, its foot standing still where the bar's row is, and is wide enough for that.
 */
@Composable
fun BaySheet(
    visible: Boolean, wanted: SheetPage, onClose: () -> Unit, tall: Boolean = false, onLift: (() -> Unit)? = null, rest: Float = REST_FRACTION, grows: Boolean = false,
) {
    val reduced = reducedMotion()
    val sheet = remember { SheetMotion(reduced = reduced) }
    if (!visible && !sheet.present) return
    val pages = remember { SheetPages(wanted, reduced) }
    // On its way out it keeps the page it had: whoever opened it may be back at the first one already.
    val page = if (visible) wanted else pages.current
    pages.show(page)
    SideEffect { pages.keep(page) }
    LaunchedEffect(page.key) { pages.arrive() }
    LaunchedEffect(visible, sheet.releases) { sheet.follow(visible) }
    PredictiveBackHandler(enabled = visible) { events ->
        val inside = page.onBack != null
        val from = sheet.offset
        try {
            events.collect { event: BackEventCompat -> if (inside) pages.peek(event.progress) else sheet.sink(from, event.progress * PEEK_DOWN) }
            page.onBack?.invoke() ?: onClose()
        } catch (cancelled: CancellationException) {
            if (inside) pages.stay() else sheet.settle()
            throw cancelled
        }
    }
    val close by rememberUpdatedState(onClose)
    val lift by rememberUpdatedState(onLift)
    val density = LocalDensity.current
    val finger = remember(density, onLift != null) { SheetFinger(sheet, density, { close() }, onLift?.let { { lift?.invoke() } }) }
    val pulls = remember(finger) { SheetPull(finger) }
    val states = rememberSaveableStateHolder()
    val colors = Theme.colors
    val nav = WindowInsets.navigationBars
    val ime = WindowInsets.ime
    val status = WindowInsets.statusBars
    // Only a sheet pulled above its first height is laid out again; one sliding in or out just moves.
    val lifted by remember { derivedStateOf { max(0f, -sheet.offset) } }
    // How far it moves down. One that grows out of the bar goes only until its foot is all that's left.
    val sunk = {
        val down = max(0f, sheet.offset)
        if (grows) min(down, max(0f, sheet.height - pages.size(page.key).foot - nav.getBottom(density))) else down
    }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        // TalkBack reads the backdrop as the sheet's other close button, as the system's own sheets do.
        Box(
            Modifier.fillMaxSize().graphicsLayer { alpha = sheet.openness }.background(colors.backdrop)
                .semantics { contentDescription = page.words.close; role = Role.Button }
                .clickable(remember { MutableInteractionSource() }, null, enabled = visible, onClick = onClose),
        )
        val shape = RoundedCornerShape(topStart = Radius.sheet, topEnd = Radius.sheet)
        Layout(
            modifier = Modifier.clearOfSides().widthIn(max = if (grows) BarSize.maxWidth + BarSize.margin * 2 else MAX_WIDTH).fillMaxWidth()
                .graphicsLayer {
                    val down = sunk()
                    translationY = down
                    // What is left of the way once only the foot stands there: it gives way to the bar in its place.
                    val rest = max(0f, sheet.offset) - down
                    val shown = if (grows && rest > 0f) 1f - (rest / max(1f, sheet.height - down)).coerceIn(0f, 1f) else 1f
                    // Measured but not yet at its starting place, below the screen.
                    alpha = if (sheet.present) sheet.opacity * shown else 0f
                }
                .clip(shape).background(colors.surface)
                .nestedScroll(pulls)
                .pointerInput(finger, visible) { if (visible) sheetDrag(finger) }
                .pane(page.title),
            content = {
                pages.shown.forEach { shown ->
                    key(shown.key) {
                        states.SaveableStateProvider(shown.key) {
                            val leaving = shown.key != page.key
                            SheetPageView(shown, pages.size(shown.key), if (leaving) Modifier.clearAndSetSemantics {} else Modifier) { if (grows) sunk() else 0f }
                        }
                    }
                }
                Box(
                    Modifier.fillMaxWidth().heightIn(min = GRABBER_HEIGHT).padding(top = Space.sm, bottom = Space.xs)
                        .pointerInput(sheet) { detectTapGestures { sheet.toggleFull() } },
                    contentAlignment = Alignment.Center,
                ) { Box(Modifier.size(36.dp, 5.dp).background(colors.foreground.copy(alpha = 0.2f), CircleShape)) }
            },
        ) { measurables, constraints ->
            // Above the navigation bar, and above the keyboard while a field in the sheet has it.
            val keyboard = ime.getBottom(this) > nav.getBottom(this)
            val foot = max(ime.getBottom(this), nav.getBottom(this))
            val full = constraints.maxHeight - status.getTop(this) - TOP_GAP.roundToPx() - foot
            // On a phone in landscape a part of the height would leave a row or two.
            val short = constraints.maxHeight < SHORT.roundToPx()
            val first = if (tall || keyboard || short) full else min(full, (constraints.maxHeight * rest).roundToInt() - foot)
            val opens = onLift != null
            val limit = if (opens) first else min(full, first + lifted.roundToInt())
            val placed = measurables.dropLast(1).map { it.measure(Constraints.fixedWidth(constraints.maxWidth).copy(minHeight = 0, maxHeight = max(0, limit))) }
            val grabber = measurables.last().measure(Constraints.fixedWidth(constraints.maxWidth).copy(minHeight = 0))
            val turn = pages.turn
            val shown = pages.shown
            val front = shown.indexOfFirst { it.key == pages.front }.coerceAtLeast(0)
            val behind = if (placed.size > 1) 1 - front else front
            val height = lerp(placed[behind].height.toFloat(), placed[front].height.toFloat(), turn).roundToInt()
            // Without what a pull up added: how far down it has to go to be gone.
            sheet.height = (min(height, first) + foot).toFloat()
            sheet.stands(first, full) { if (opens) 0 else pages.size(page.key).whole }
            layout(constraints.maxWidth, constraints.constrainHeight(height + foot + if (opens) lifted.roundToInt() else 0)) {
                placed.forEachIndexed { index, view ->
                    view.placeWithLayer(0, height - view.height) {
                        val away = if (index == front) (1f - pages.turn) * pages.way else -pages.turn * pages.way
                        if (reduced) alpha = if (index == front) pages.turn else 1f - pages.turn else translationX = away * size.width
                    }
                }
                grabber.place(0, 0)
            }
        }
    }
}

/**
 * The pages of one open sheet: the one showing, the one that leaves as it slides in, and those further up, kept so a
 * back gesture can show what it goes back to.
 */
private class SheetPages(first: SheetPage, private val reduced: Boolean) {
    private val kept = mutableMapOf<Int, SheetPage>()
    private val sizes = mutableMapOf<String, PageSize>()
    var current = first
        private set

    /** What's drawn: the page and, while they change places, the other one. */
    var shown by mutableStateOf(listOf(first))
        private set

    /** The page coming in, which is not yet the sheet's own while a back gesture only shows it. */
    var front by mutableStateOf(first.key)
        private set

    /** How far [front] is in, 0 to 1, and from which side: 1 right, -1 left. */
    var turn by mutableFloatStateOf(1f)
        private set
    var way by mutableFloatStateOf(1f)
        private set

    fun size(key: String) = sizes.getOrPut(key) { PageSize() }

    /** Called as the sheet draws: [page] is what it should show now. */
    fun show(page: SheetPage) {
        if (page.key == current.key) {
            if (shown.none { it === page }) shown = shown.map { if (it.key == page.key) page else it }
        } else {
            val before = current
            // The gesture already has it part of the way in.
            if (front != page.key) {
                turn = 0f
                way = if (page.level < before.level) -1f else 1f
                front = page.key
            }
            shown = listOf(before, page)
        }
        current = page
    }

    fun keep(page: SheetPage) {
        kept[page.level] = page
        kept.keys.removeAll { it > page.level }
    }

    suspend fun arrive() {
        if (turn < 1f || shown.size > 1) {
            go(1f)
            shown = listOf(current)
        }
    }

    fun peek(progress: Float) {
        val parent = kept[current.level - 1] ?: return
        if (front != parent.key) {
            shown = listOf(current, parent)
            front = parent.key
            way = -1f
        }
        turn = progress * PEEK
    }

    /** The gesture was let go of without going back. */
    suspend fun stay() {
        if (front == current.key) return
        withContext(NonCancellable) {
            go(0f)
            front = current.key
            turn = 1f
            shown = listOf(current)
        }
    }

    private suspend fun go(target: Float) {
        if (reduced) fade(turn, target) { turn = it } else animate(turn, target, animationSpec = Motion.snap.spec(0.001f)) { value, _ -> turn = value }
    }
}

/** What a page would take with all its rows showing: its own parts and the rows. */
private class PageSize {
    var chrome = 0
    var rows = 0
    var foot = 0
    val whole get() = chrome + rows
}

/**
 * A page's parts: its title or header, the rows, which scroll when they're taller than what's left, and its foot, which
 * stands still over the rows while the sheet moves down by [sunk].
 */
@Composable
private fun SheetPageView(page: SheetPage, size: PageSize, modifier: Modifier, sunk: () -> Float) {
    val surface = Theme.colors.surface
    Layout(
        modifier = modifier.testTag(page.testID),
        content = {
            Box(Modifier.fillMaxWidth()) { if (page.onBack == null && page.foot == null) SheetTop(page) }
            Column(
                (page.scroll ?: Modifier.verticalScroll(rememberScrollState()))
                    .layout { measurable, constraints ->
                        val rows = measurable.measure(constraints)
                        size.rows = rows.height
                        layout(rows.width, rows.height) { rows.place(0, 0) }
                    }
                    .fillMaxWidth().padding(horizontal = Space.gutter).padding(bottom = if (page.onBack == null && page.foot == null) Space.gutter + Space.md else Space.sm),
                content = page.content,
            )
            // Where the thumb is, and so where a screen reader starts.
            Box(Modifier.fillMaxWidth().background(surface).readAt(-1f)) { page.foot?.invoke() ?: page.onBack?.let { SheetFoot(page, it) } }
        },
    ) { (top, rows, foot), constraints ->
        val loose = constraints.copy(minHeight = 0)
        val above = top.measure(loose)
        val below = foot.measure(loose)
        val grabber = GRABBER_HEIGHT.roundToPx()
        size.chrome = grabber + above.height + below.height
        size.foot = below.height
        val list = rows.measure(loose.copy(maxHeight = max(0, constraints.maxHeight - size.chrome)))
        layout(constraints.maxWidth, size.chrome + list.height) {
            above.place(0, grabber)
            list.place(0, grabber + above.height)
            below.placeWithLayer(0, grabber + above.height + list.height) { translationY = -sunk() }
        }
    }
}

@Composable
private fun SheetTop(page: SheetPage) {
    val sides = Modifier.fillMaxWidth().padding(start = Space.gutter, end = Space.gutter, top = Space.xs, bottom = Space.md)
    if (page.header != null) {
        Row(sides, horizontalArrangement = Arrangement.spacedBy(Space.md), verticalAlignment = Alignment.Top) {
            page.header.invoke(this)
            page.accessory?.invoke(this)
        }
    } else {
        Box(sides.heightIn(min = 36.dp)) {
            SheetTitle(page.title, 52.dp)
            page.accessory?.let { Row(Modifier.align(Alignment.CenterEnd), horizontalArrangement = Arrangement.spacedBy(Space.sm), content = it) }
        }
    }
}

@Composable
private fun SheetFoot(page: SheetPage, onBack: () -> Unit) {
    val colors = Theme.colors
    Box(
        Modifier.fillMaxWidth().padding(horizontal = Space.gutter, vertical = BarSize.bottom).heightIn(min = BarSize.height),
        contentAlignment = Alignment.CenterStart,
    ) {
        SheetTitle(page.title, BarSize.button + Space.sm)
        Box(
            Modifier.size(BarSize.button).testTag("${page.testID}-back")
                .pressFeedback(onClick = onBack)
                .clearAndSetSemantics { contentDescription = page.words.back; role = Role.Button }.background(colors.fill, CircleShape),
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.BACK, size = IconSize.control) }
        page.accessory?.let { Row(Modifier.align(Alignment.CenterEnd), horizontalArrangement = Arrangement.spacedBy(Space.sm), content = it) }
    }
}

@Composable
private fun BoxScope.SheetTitle(title: String, sides: Dp) {
    BayText(
        title, Modifier.align(Alignment.Center).padding(horizontal = sides).semantics { heading() },
        variant = TextVariant.HEADLINE, weight = FontWeight.SemiBold, maxLines = 1,
    )
}

/** Hands the sheet what its list doesn't use: a pull up until it's at its full height, a pull down from the list's top. */
private class SheetPull(private val finger: SheetFinger) : NestedScrollConnection {
    override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset =
        if (source == NestedScrollSource.UserInput && available.y < 0f) Offset(0f, finger.pull(available.y)) else Offset.Zero

    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset =
        if (source == NestedScrollSource.UserInput && available.y > 0f) Offset(0f, finger.pull(available.y)) else Offset.Zero

    override suspend fun onPreFling(available: Velocity): Velocity {
        if (!finger.holding) return Velocity.Zero
        finger.release(available.y)
        return available
    }
}
