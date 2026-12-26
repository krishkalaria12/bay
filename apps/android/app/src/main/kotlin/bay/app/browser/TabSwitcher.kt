package bay.app.browser

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserSpace
import bay.core.SpaceColor
import bay.design.BarSize
import bay.design.BayText
import bay.design.Haptics
import bay.design.Motion
import bay.design.Paint
import bay.design.Space
import bay.design.SpaceTint
import bay.design.TextVariant
import bay.design.clearOfSides
import bay.design.style
import kotlin.math.abs
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** A space's colour: its glyph, its dot in the bar and the wash at the top of its page. */
fun spaceColor(color: SpaceColor): Color = when (color) {
    SpaceColor.GRAY -> SpaceTint.gray
    SpaceColor.BLUE -> SpaceTint.blue
    SpaceColor.GREEN -> SpaceTint.green
    SpaceColor.ORANGE -> SpaceTint.orange
    SpaceColor.RED -> SpaceTint.red
    SpaceColor.VIOLET -> SpaceTint.violet
}

/** A space's name as the user sees it: the first space shows in the current language while it keeps its first name. */
fun spaceName(space: BrowserSpace, strings: Strings): String =
    if (space.id == "personal" && space.name == "Personal") strings.t("space.personal") else space.name

/**
 * A space's mark: its emoji, or its first letter on its colour in a rounded square. The mark is drawn to the square's
 * size rather than the phone's font size, which would push a large emoji out of it (an ellipsis in its place).
 */
@Composable
fun SpaceGlyph(space: BrowserSpace, name: String, size: Dp) {
    val icon = space.icon
    val density = LocalDensity.current
    if (icon != null) {
        Box(Modifier.size(size).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
            val glyph = with(density) { (size * 0.73f).toSp() }
            BasicText(icon, style = TextVariant.TITLE.style().copy(fontSize = glyph, lineHeight = glyph), maxLines = 1, softWrap = false)
        }
    } else {
        Box(
            Modifier.size(size).background(spaceColor(space.color), RoundedCornerShape(size * 0.3f)).clearAndSetSemantics {},
            contentAlignment = Alignment.Center,
        ) {
            val letter = with(density) { (size * 0.57f).toSp() }
            BasicText(
                name.trim().take(1).uppercase().ifEmpty { "•" },
                style = TextVariant.HEADLINE.style(FontWeight.Bold, Paint.onColor).copy(fontSize = letter, lineHeight = letter),
                maxLines = 1, softWrap = false,
            )
        }
    }
}

/** The tab view of the side showing. Picking cards ends with it, and Back ends picking first. */
@Composable
internal fun TabSwitcher(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, onPreview: (FolderPreview) -> Unit) {
    val organizer = browser.organizer
    androidx.activity.compose.BackHandler(enabled = organizer.selecting && organizer.task == null) { organizer.cancel() }
    // Each side fades in over the background, which changes with it.
    val arrived = remember(browser.inPrivate) { Animatable(0f) }
    LaunchedEffect(arrived) { arrived.animateTo(1f, Motion.tint()) }
    Box(Modifier.fillMaxSize().graphicsLayer { alpha = if (browser.lift.moving) 1f else arrived.value }) {
        if (browser.inPrivate) PrivateTabs(browser, strings, onSettings) else SpaceTabs(browser, strings, onSettings, onPreview)
    }
}

/**
 * The tab view as a space's page: its name over a wash of its colour, and under it the pinned sites and its tabs as a
 * grid of cards. A sideways swipe moves to the next space; the bar below switches spaces too.
 */
@Composable
private fun SpaceTabs(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, onPreview: (FolderPreview) -> Unit) {
    val app = browser.app
    val view = LocalView.current
    val space = app.spaces.firstOrNull { it.id == app.activeSpaceId } ?: app.spaces.firstOrNull()
    val color = spaceColor(space?.color ?: SpaceColor.GRAY)
    val organizer = browser.organizer
    val selecting = organizer.selecting
    val direction = LocalLayoutDirection.current
    val drop = remember(app.activeSpaceId, direction) { TabDrop(browser, direction) }
    val feeds = remember(app.activeSpaceId) { FeedList(app, app.activeSpaceId) }
    DisposableEffect(drop) {
        onDispose {
            drop.clear()
            organizer.cancel()
        }
    }
    // How far the space has been pulled sideways, following the finger; the next space comes in from that side.
    val shift = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    var width by remember { mutableFloatStateOf(1f) }
    val index = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
    val incoming = when {
        shift.value < 0 -> app.spaces.getOrNull(index + 1)
        shift.value > 0 -> app.spaces.getOrNull(index - 1)
        else -> null
    }
    // Let go towards the next space: the space left is held as a picture of itself, sliding out as the new one slides
    // in beside it (`leaving`, which way it goes; `leftColor`, its wash). The new space is chosen as soon as the finger
    // lifts, so it comes in with its own cards rather than appearing all at once after the old one has gone.
    val outgoing = androidx.compose.ui.graphics.rememberGraphicsLayer()
    var leaving by remember { mutableStateOf<Int?>(null) }
    // The space left, as a bitmap: a recorded layer still draws its cards' own layers live, which show the new space.
    var held by remember { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var leftColor by remember { mutableStateOf(color) }
    // The cards' width in pixels, so the next space's pictures can be read ahead of it at the size they're drawn.
    var cardPixels by remember { mutableIntStateOf(0) }
    val density = LocalDensity.current
    val progress = (abs(shift.value) / width).coerceIn(0f, 1f)
    val wash = when {
        leaving != null -> androidx.compose.ui.graphics.lerp(leftColor, color, progress)
        incoming != null -> androidx.compose.ui.graphics.lerp(color, spaceColor(incoming.color), progress)
        else -> color
    }
    // While a space is pulled in, its tabs' pictures are read ahead, so its cards never come in blank.
    val pulling = incoming?.id
    LaunchedEffect(pulling, cardPixels) {
        if (pulling == null || cardPixels == 0) return@LaunchedEffect
        val pinned = app.store.pinTabs(pulling).values.toHashSet()
        app.store.spaceTabs(pulling).filter { it.id !in pinned }.forEach { preloadFileImage(it.snapshot, cardPixels) }
    }
    Box(
        Modifier.fillMaxSize().testTag("tab-switcher").onGloballyPositioned { browser.cardPlaces.screen = it }.onSizeChanged { width = it.width.toFloat().coerceAtLeast(1f) }
            .pointerInput(app.spaces.size, app.activeSpaceId, selecting) {
            if (selecting) return@pointerInput
            detectHorizontalDragGestures(
                onDragEnd = {
                    val at = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
                    val step = if (shift.value < 0) 1 else -1
                    val next = app.spaces.getOrNull(at + step)
                    scope.launch {
                        if (next != null && abs(shift.value) > width * 0.25f) {
                            Haptics.commit(view)
                            // The old space, held as it was, slides out as the new one comes in beside it.
                            leftColor = color
                            held = runCatching { outgoing.toImageBitmap() }.getOrNull()
                            leaving = step
                            browser.selectSpace(next.id)
                            shift.animateTo(-step * width, tween(220))
                            leaving = null
                            held = null
                            shift.snapTo(0f)
                        } else {
                            shift.animateTo(0f, Motion.settle.spec())
                        }
                    }
                },
                onDragCancel = { scope.launch { shift.animateTo(0f) } },
                onHorizontalDrag = { change, amount ->
                    change.consume()
                    val target = shift.value + amount
                    val ahead = if (target < 0) app.spaces.getOrNull(index + 1) else app.spaces.getOrNull(index - 1)
                    // A stretch at the first and last space: it gives a little and comes back.
                    scope.launch { shift.snapTo(if (ahead != null) target else shift.value + amount * 0.3f) }
                },
            )
        },
    ) {
        Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0f to wash.copy(alpha = 0.34f), 0.55f to wash.copy(alpha = 0.08f), 1f to Color.Transparent)))
        // The space coming in: its name at the top, a page's width beyond the edge it's pulled from.
        if (incoming != null && leaving == null) {
            val name = spaceName(incoming, strings)
            Row(
                Modifier.statusBarsPadding().clearOfSides().padding(horizontal = Space.gutter).padding(top = Space.sm).heightIn(min = BarSize.target)
                    .graphicsLayer { translationX = shift.value + if (shift.value < 0) width else -width }
                    .clearAndSetSemantics {},
                horizontalArrangement = Arrangement.spacedBy(Space.sm),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SpaceGlyph(incoming, name, 30.dp)
                BayText(name, variant = TextVariant.TITLE, maxLines = 1)
            }
        }
        var window by remember { mutableStateOf(Rect.Zero) }
        Box(
            Modifier.fillMaxSize().statusBarsPadding().onGloballyPositioned { window = it.boundsInWindow() }
                .drawWithContent {
                    val step = leaving
                    if (step == null) {
                        // Kept as it's drawn, ready to be held as the space left.
                        outgoing.record { this@drawWithContent.drawContent() }
                        translate(left = shift.value) { drawLayer(outgoing) }
                    } else {
                        held?.let { picture -> translate(left = shift.value) { drawImage(picture) } }
                        translate(left = shift.value + step * size.width) { this@drawWithContent.drawContent() }
                    }
                },
        ) {
            Column(Modifier.clearOfSides()) {
                TabHeader(browser, strings, drop, feeds, onSettings)
                key(app.activeSpaceId) {
                    TabGrid(browser, strings, drop, feeds, onPreview, Modifier.weight(1f).fillMaxWidth().onSizeChanged { cardPixels = tabCardWidth(it.width, density) })
                }
            }
            PairDropEdges(drop, strings)
            CardCarryOverlay(drop, window, with(density) { tabViewFoot(typing = false).toPx() }, strings)
        }
    }
}
