package bay.app.browser

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.AbsoluteAlignment
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import bay.app.Strings
import bay.core.CardTitle
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.CommitPoint
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.PrivateColor
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.pressFeedback
import kotlin.math.abs
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

// Read the live layer alpha without scheduling recomposition on each frame.
// Only the lab APK references this key. The recorder lives in androidTest.
internal object LabCard {
    val opacity = androidx.compose.ui.semantics.SemanticsPropertyKey<() -> Float>("LabCardOpacity")
}

/** How much of its width a card is swiped to go. */
private const val SWIPE_AWAY = 0.4f

/**
 * Signed exit position in pixels, or zero for a cancelled drag. Never turn back after a long swipe. A card thrown back from
 * where it was `farthest` is being put back, though it slides a little past its place.
 */
internal fun tabSwipeTarget(distance: Float, width: Float, velocity: Float, flingThreshold: Float, farthest: Float = distance): Float {
    val flick = abs(velocity) > flingThreshold && velocity * distance > 0f && velocity * farthest > 0f
    if (abs(distance) <= width * SWIPE_AWAY && !flick) return 0f
    val travel = maxOf(width * 1.6f, abs(distance) + width * 0.35f)
    return if (distance > 0f) travel else -travel
}

/**
 * A tab's card: its picture (or icon, or the wallpaper for a new tab), a close button, and its page's title below, with
 * the site when another card has the same title. Swiped left it goes to the archive; swiped right it closes for good, as
 * the close button does, and the space it leaves says which. Up and down scroll the tabs. A card Undo brings back waits
 * until the grid has it clear of the bar, `revealAbove`.
 */
@Composable
internal fun TabCard(
    browser: BrowserModel, strings: Strings, cell: TabCell.Card, words: CardTitle, count: Int, width: Dp,
    drop: TabDrop, revealAbove: Float?, modifier: Modifier,
) {
    val app = browser.app
    val tab = cell.tab
    val index = cell.index
    val group = cell.group
    val active = tab.id == app.activeTabId
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    // How far the card has been swiped sideways, following the finger.
    val swipe = remember { Animatable(0f) }
    // Where the card sits on screen, so the page can grow out of it.
    var frame by remember { mutableStateOf(Rect.Zero) }
    val organizer = browser.organizer
    val selecting = organizer.selecting
    val marked = if (selecting) tab.id in organizer.picked.orEmpty() else active
    val tint = if (selecting || group == null) Theme.colors.accent else spaceColor(group.color)
    val height = width * CARD_RATIO
    // Undo can return a row that has already collapsed. Wait until the expanding grid and the
    // scroll viewport both fit the preview before revealing it above the controls.
    val entry = if (revealAbove == null) null else remember { Animatable(0f) }
    if (entry != null && revealAbove != null) {
        val pixels = with(LocalDensity.current) { height.roundToPx() }
        LaunchedEffect(revealAbove, pixels) {
            // A compact landscape viewport may never fit a whole card. Never leave it hidden.
            withTimeoutOrNull(650) {
                snapshotFlow { frame.height >= pixels - 1 && frame.bottom <= revealAbove + 1 }.first { it }
            }
            entry.animateTo(1f, tween(160, easing = LinearOutSlowInEasing))
        }
    }
    val percent = remember(tab, browser.readingRevision) { browser.readingPercent(tab) }
    val title = words.title.ifEmpty { strings.t("tabs.newTab") }
    val spoken = words.spoken.ifEmpty { title }
    val shape = RoundedCornerShape(Radius.tile)
    val exit = remember { Animatable(0f) }
    var dismissing by remember { mutableStateOf(false) }
    var exitTravel by remember { mutableFloatStateOf(0f) }

    fun choose() {
        if (dismissing) return
        if (!selecting) browser.pick(tab, frame)
        else if (tab.organizable) organizer.toggle(listOf(tab.id))
        else if (tab.private) browser.showToast(strings.t("tabGroup.private"))
    }

    fun dismiss(archive: Boolean, target: Float = 0f, velocity: Float = 0f) {
        if (dismissing) return
        dismissing = true
        exitTravel = if (target == 0f) 0f else target - swipe.value
        val duration = when {
            target == 0f -> 140
            target * velocity <= 0f -> 180
            else -> (1000f * abs(exitTravel / velocity)).toInt().coerceIn(100, 180)
        }
        scope.launch {
            try {
                exit.animateTo(1f, tween(duration, easing = LinearOutSlowInEasing))
            } finally {
                // Leaving the switcher during the exit mustn't cancel an accepted close.
                if (app.allTabs.any { it.id == tab.id }) {
                    if (archive) browser.archive(tab.id) else browser.discard(tab.id)
                }
            }
        }
    }
    DisposableEffect(tab.id) { onDispose { browser.cardPlaces.remove(tab.id) } }
    val away = dismissing || swipe.value != 0f
    // How far a slow swipe has to go.
    val point = remember { CommitPoint() }
    Box(modifier.width(width).zIndex(if (away) 1f else 0f)) {
        if (swipe.value != 0f) {
            SwipeLabel(strings, archive = swipe.value < 0f, Modifier.size(width, height)) {
                (abs(swipe.value) / (size.width * SWIPE_AWAY)).coerceAtMost(1f) * (1f - exit.value)
            }
        }
        Column(
            Modifier.width(width)
                // Before the layer that moves the card, so the finger is followed in screen terms, not the moving card's.
                // Started on a card, a sideways drag is the card's, not the space's (TabSwitcher's own drag): thrown far
                // enough, or flicked, it goes off that side, left to the archive and right closed; short of that it comes back.
                .pointerInput(tab.id, selecting) {
                    if (selecting) return@pointerInput
                    val tracker = androidx.compose.ui.input.pointer.util.VelocityTracker()
                    var distance = 0f
                    var farthest = 0f
                    detectHorizontalDragGestures(
                        onDragStart = {
                            tracker.resetTracking()
                            point.reset()
                            distance = swipe.value
                            farthest = distance
                        },
                        onDragEnd = {
                            if (dismissing) return@detectHorizontalDragGestures
                            val speed = tracker.calculateVelocity().x
                            val target = tabSwipeTarget(distance, size.width.toFloat(), speed, 1_200.dp.toPx(), farthest)
                            if (target != 0f) {
                                // A quick flick commits before the finger got to the point.
                                if (!point.passed) Haptics.tick(view)
                                dismiss(archive = target < 0f, target = target, velocity = speed)
                            } else {
                                scope.launch { swipe.animateTo(0f, Motion.settle.spec()) }
                            }
                        },
                        onDragCancel = { if (!dismissing) scope.launch { swipe.animateTo(0f, Motion.settle.spec()) } },
                        onHorizontalDrag = { change, amount ->
                            change.consume()
                            if (!dismissing) {
                                tracker.addPosition(change.uptimeMillis, change.position)
                                distance += amount
                                if (abs(distance) > abs(farthest)) farthest = distance
                                if (point.moved(abs(distance) > size.width * SWIPE_AWAY)) Haptics.tick(view)
                                scope.launch { swipe.snapTo(distance) }
                            }
                        },
                    )
                }
                .graphicsLayer {
                    translationX = swipe.value + exitTravel * exit.value
                    scaleX = if (exitTravel == 0f) 1f - 0.1f * exit.value else 1f
                    scaleY = scaleX
                    // While the page shrinks into this card, or grows out of it, the page is the card.
                    val morphing = browser.lift.tab?.id == tab.id || browser.zoom?.tab?.id == tab.id
                    val shown = when {
                        morphing -> 0f
                        selecting && !tab.organizable -> 0.4f
                        else -> 1f - exit.value
                    }
                    alpha = (entry?.value ?: 1f) * shown
                },
            verticalArrangement = Arrangement.spacedBy(Space.xs),
        ) {
            Box {
                Box(
                    Modifier.size(width, height)
                        .testTag("tab-card-$index")
                        .clearAndSetSemantics {
                            if (bay.app.BuildConfig.BAY_LAB) this[LabCard.opacity] = { (entry?.value ?: 1f) * (1f - exit.value) }
                            contentDescription = when {
                                selecting -> spoken
                                active -> strings.t("tabs.current", mapOf("title" to spoken))
                                else -> strings.t("tabs.openLabel", mapOf("title" to spoken))
                            }
                            val position = strings.t(if (tab.private) "tabs.privatePosition" else "tabs.position", mapOf("index" to "${index + 1}", "count" to "$count"))
                            stateDescription = if (percent > 0) position + ", " + strings.t("reading.percent", mapOf("percent" to "$percent")) else position
                            role = if (selecting) Role.Checkbox else Role.Button
                            if (selecting && !tab.organizable) {
                                disabled()
                                return@clearAndSetSemantics
                            }
                            selected = marked
                            if (selecting) toggleableState = ToggleableState(marked)
                            onClick { choose(); true }
                            if (selecting) return@clearAndSetSemantics
                            // TalkBack can't swipe or carry a card, so each card offers the archive and the other spaces.
                            customActions = listOfNotNull(
                                if (tab.organizable) CustomAccessibilityAction(strings.t("tabGroup.select")) { organizer.begin(listOf(tab.id)); true } else null,
                                if (tab.url.isNotEmpty()) CustomAccessibilityAction(strings.t("tabGroup.menu")) { browser.showPinMenu(tab); true } else null,
                                CustomAccessibilityAction(strings.t("tabs.archiveLabel", mapOf("title" to title))) { dismiss(archive = true); true },
                            ) + app.spaces.filter { it.id != tab.spaceId }.map { space ->
                                CustomAccessibilityAction(strings.t("tabs.moveToSpace", mapOf("name" to spaceName(space, strings)))) {
                                    browser.moveTab(tab, space.id)
                                    true
                                }
                            }
                        }
                        .onGloballyPositioned {
                            frame = it.boundsInRoot()
                            browser.cardPlaces.placed(tab.id, it)
                        }
                        // A lambda, not ::choose: two references to a local function are equal whatever they captured, so
                        // `carry` kept the first one, and a tap while selecting opened the tab.
                        .carry(drop, Landing.Card(tab.id), enabled = !selecting && !dismissing, tap = { choose() }, hold = { browser.showPinMenu(tab) })
                        .clip(shape)
                        .background(if (tab.private) PrivateColor.surface else Theme.colors.surface, shape)
                        .border(if (marked) 2.5.dp else 1.dp, if (marked) tint else Theme.colors.hairline, shape),
                    contentAlignment = Alignment.Center,
                ) {
                    val bitmap = rememberLatestFileImage(tab.snapshot.takeUnless { tab.private }, with(LocalDensity.current) { width.roundToPx() })
                    when {
                        bitmap != null -> Image(bitmap, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                        // The picture is on its way: the card's own surface until it lands.
                        tab.snapshot != null -> Unit
                        tab.url.isNotEmpty() -> SiteIcon(app, tab.url, 32.dp)
                        else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                            // A new tab shows the start page, so its card shows the wallpaper.
                            if (!tab.private) Wallpaper(app)
                            BayIconView(BayIcon.ADD, Modifier.padding(bottom = Space.md), size = IconSize.small, color = Theme.colors.muted)
                        }
                    }
                    if (percent > 0) {
                        Box(Modifier.align(Alignment.BottomStart).padding(Space.md).fillMaxWidth(percent / 100f)
                            .height(3.dp).background(Theme.colors.accent, CircleShape))
                    }
                }
                if (selecting && tab.organizable) {
                    SelectionCheck(marked, Modifier.align(Alignment.TopEnd).padding(Space.sm))
                } else if (!selecting) CloseButton("tab-close-$index", strings.t("tabs.closeLabel", mapOf("title" to spoken)), Modifier.align(Alignment.TopEnd)) {
                    dismiss(archive = false)
                }
                // The card says it's private already; the badge shows it.
                if (tab.private) {
                    Box(
                        Modifier.align(Alignment.TopStart).padding(6.dp).size(22.dp).testTag("tab-private-$index").clearAndSetSemantics {}
                            .background(PrivateColor.surface, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) { BayIconView(BayIcon.PRIVATE, size = 12.dp, color = PrivateColor.ink) }
                }
            }
            Row(Modifier.clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically) {
                if (group != null) Box(Modifier.size(8.dp).background(spaceColor(group.color), CircleShape))
                if (tab.url.isNotEmpty()) SiteIcon(app, tab.url, IconSize.inline)
                Column(Modifier.weight(1f)) {
                    BayText(title, variant = TextVariant.CAPTION, color = Theme.colors.overWallpaper, maxLines = 1)
                    words.site?.let { BayText(it, variant = TextVariant.CAPTION, color = Theme.colors.overWallpaper, maxLines = 1) }
                }
            }
        }
    }
}

/** What letting go would do, in the space the card leaves at its end (the archive) or its start (closed). */
@Composable
private fun SwipeLabel(strings: Strings, archive: Boolean, modifier: Modifier, shown: GraphicsLayerScope.() -> Float) {
    Box(modifier.clearAndSetSemantics {}.graphicsLayer { alpha = shown() }, contentAlignment = if (archive) AbsoluteAlignment.CenterRight else AbsoluteAlignment.CenterLeft) {
        Column(Modifier.padding(horizontal = Space.xs), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.xs)) {
            BayIconView(if (archive) BayIcon.ARCHIVE else BayIcon.CLOSE, size = IconSize.control, color = Theme.colors.overWallpaper)
            BayText(strings.t(if (archive) "bar.archive" else "tabSheet.close"), variant = TextVariant.CAPTION, weight = FontWeight.Medium, color = Theme.colors.overWallpaper, maxLines = 1)
        }
    }
}

/** A small circle at the card's corner, in a target as big as a finger. */
@Composable
private fun CloseButton(id: String, label: String, modifier: Modifier, onClick: () -> Unit) {
    Box(
        modifier.size(BarSize.target).testTag(id).pressFeedback(onClick = onClick)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button }.padding(6.dp),
        contentAlignment = Alignment.TopEnd,
    ) {
        Box(Modifier.size(24.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) {
            BayIconView(BayIcon.CLOSE, size = 12.dp, color = Color.White)
        }
    }
}

/** The tick of a card or a group being picked; a dash when only some of a group is. */
@Composable
internal fun SelectionCheck(checked: Boolean, modifier: Modifier = Modifier, partial: Boolean = false) {
    val colors = Theme.colors
    val filled = checked || partial
    Box(
        modifier.size(25.dp).background(if (filled) colors.accentFill else colors.surface, CircleShape)
            .border(1.dp, if (filled) colors.accentFill else colors.muted, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        if (filled) BayIconView(if (partial) BayIcon.MINUS else BayIcon.CHECK, size = IconSize.inline, color = colors.accentForeground)
    }
}
