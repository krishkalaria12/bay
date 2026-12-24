package bay.app.browser

import androidx.compose.animation.animateBounds
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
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
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.zIndex
import bay.app.Strings
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.PinKind
import bay.core.SpaceColor
import bay.core.TabGroup
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.pressFeedback
import bay.design.style
import kotlin.math.abs
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** A space's colour: its glyph, its dot in the bar and the wash at the top of its page. */
fun spaceColor(color: SpaceColor): Color = when (color) {
    SpaceColor.GRAY -> Color(0xFF9CA3AF)
    SpaceColor.BLUE -> Color(0xFF3B82F6)
    SpaceColor.GREEN -> Color(0xFF22C55E)
    SpaceColor.ORANGE -> Color(0xFFF97316)
    SpaceColor.RED -> Color(0xFFEF4444)
    SpaceColor.VIOLET -> Color(0xFF8B5CF6)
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
                style = TextVariant.HEADLINE.style(FontWeight.Bold, Color.White).copy(fontSize = letter, lineHeight = letter),
                maxLines = 1, softWrap = false,
            )
        }
    }
}

private const val COLUMNS = 2
private const val ESSENTIAL_COLUMNS = 3
private val GAP = 10.dp

// Read the live layer alpha without scheduling recomposition on each frame.
// Only the lab APK references this key. The recorder lives in androidTest.
internal object LabCard {
    val opacity = androidx.compose.ui.semantics.SemanticsPropertyKey<() -> Float>("LabCardOpacity")
}

/** A card is a little taller than wide, like a phone's page shrunk down. */
private const val CARD_RATIO = 1.32f

/**
 * The tab view as a space's page: its name over a wash of its colour, the pinned sites, and its tabs as a grid of
 * cards. A sideways swipe moves to the next space; the bar below switches spaces too.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun TabSwitcher(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, onPreview: (FolderPreview) -> Unit) {
    val app = browser.app
    val view = LocalView.current
    val space = app.spaces.firstOrNull { it.id == app.activeSpaceId } ?: app.spaces.firstOrNull()
    val color = spaceColor(space?.color ?: SpaceColor.GRAY)
    val tabs = browser.switcherTabs
    val essentials = app.pins.filter { it.kind == PinKind.ESSENTIAL }
    val rows = app.pins.filter { it.kind == PinKind.ROW }
    val organizer = browser.organizer
    val selecting = organizer.selecting
    val direction = LocalLayoutDirection.current
    val drop = remember(app.activeSpaceId, direction) { TabDrop(browser, direction) }
    val grouped = remember(app.tabGroups) { app.tabGroups.flatMap { group -> group.tabIds.map { it to group } }.toMap() }
    val selectable = tabs.filter { it.organizable }.map { it.id }
    // Stacks keep their own cards and selection mode exposes both members for individual edits.
    val pairs = remember(app.tabPairs, grouped, selectable, selecting) {
        if (selecting) emptyMap() else app.tabPairs.filter { pair ->
            pair.leftId in selectable && pair.rightId in selectable && pair.leftId !in grouped && pair.rightId !in grouped
        }.flatMap { listOf(it.leftId to it, it.rightId to it) }.toMap()
    }
    val draggingRegular = (drop.source as? Landing.Card)?.let { source -> source.id in selectable } == true
    DisposableEffect(drop) {
        onDispose {
            drop.clear()
            organizer.cancel()
        }
    }
    androidx.activity.compose.BackHandler(enabled = selecting && organizer.task == null) { organizer.cancel() }
    // A folder name being typed in the Pinned section.
    var naming by remember { mutableStateOf<FolderNaming?>(null) }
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
    var cardPixels by remember { mutableStateOf(0) }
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
        app.store.spaceTabs(pulling).filter { !it.private && it.id !in pinned }.forEach { preloadFileImage(it.snapshot, cardPixels) }
    }
    Box(
        Modifier.fillMaxSize().testTag("tab-switcher").onSizeChanged { width = it.width.toFloat().coerceAtLeast(1f) }
            .pointerInput(app.spaces.size, app.activeSpaceId, selecting) {
            if (selecting) return@pointerInput
            detectHorizontalDragGestures(
                onDragEnd = {
                    val at = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
                    val step = if (shift.value < 0) 1 else -1
                    val next = app.spaces.getOrNull(at + step)
                    scope.launch {
                        if (next != null && abs(shift.value) > width * 0.25f) {
                            Haptics.tick(view)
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
                            shift.animateTo(0f, spring(dampingRatio = 0.7f, stiffness = 600f))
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
                Modifier.statusBarsPadding().padding(horizontal = Space.gutter).padding(top = Space.sm).heightIn(min = 44.dp)
                    .graphicsLayer { translationX = shift.value + if (shift.value < 0) width else -width }
                    .clearAndSetSemantics {},
                horizontalArrangement = Arrangement.spacedBy(Space.sm),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SpaceGlyph(incoming, name, 30.dp)
                BayText(name, variant = TextVariant.TITLE, maxLines = 1)
            }
        }
        BoxWithConstraints(
            Modifier.fillMaxSize().statusBarsPadding()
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
            val inner = maxWidth - Space.gutter * 2
            // Half a point narrower than an exact fit, so rounding never wraps the last card onto a row of its own.
            val cardWidth = (inner - GAP * (COLUMNS - 1)) / COLUMNS - 0.5.dp
            cardPixels = with(LocalDensity.current) { cardWidth.roundToPx() }
            val essentialWidth = (inner - GAP * (ESSENTIAL_COLUMNS - 1)) / ESSENTIAL_COLUMNS - 0.5.dp
            // Opens on the tab showing: scrolled, as it comes up, just far enough for that tab's card to sit clear of the
            // bar, so the page has its card to shrink into.
            val returning = remember(app.activeSpaceId) { browser.pinPreviewReturn?.takeIf { it.first == app.activeSpaceId } }
            val scroll = rememberScrollState(returning?.second ?: 0)
            // Places from an earlier opening are stale: the cards report theirs again as they're laid out.
            DisposableEffect(Unit) { onDispose { browser.cardFrames.clear() } }
            var viewport by remember { mutableStateOf(Rect.Zero) }
            var window by remember { mutableStateOf(Rect.Zero) }
            val clearOfBar = with(LocalDensity.current) { (52.dp + Space.xxl).toPx() } + WindowInsets.navigationBars.getBottom(LocalDensity.current)
            var lastGrid by remember(app.activeSpaceId) { mutableStateOf<Pair<Int, String?>?>(null) }
            LaunchedEffect(app.activeSpaceId, tabs.size) {
                val before = lastGrid
                val last = tabs.lastOrNull()?.id
                lastGrid = tabs.size to last
                if (before == null && returning != null) {
                    browser.pinPreviewReturn = null
                    return@LaunchedEffect
                }
                // Preserve the viewport when a middle card returns. A last row may be under the bar.
                if (before != null && (tabs.size <= before.first || last == before.second)) return@LaunchedEffect
                val reveal = if (before == null) app.activeTabId else last ?: return@LaunchedEffect
                if (tabs.none { it.id == reveal } || grouped[reveal]?.collapsed == true) return@LaunchedEffect
                val card = snapshotFlow { browser.cardFrames[reveal]?.takeIf { viewport.height > 0f } }.filterNotNull().first()
                val past = card.bottom - (viewport.bottom - clearOfBar)
                if (past <= 0f) return@LaunchedEffect
                val target = scroll.value + past.toInt()
                if (before == null) scroll.scrollTo(target) else scroll.animateScrollTo(target, tween(200))
            }
            Column(
                Modifier.fillMaxSize().onGloballyPositioned { viewport = it.boundsInRoot(); window = it.boundsInWindow() }
                    .verticalScroll(scroll).navigationBarsPadding().padding(horizontal = Space.gutter).padding(top = Space.sm, bottom = 52.dp + Space.xxl),
                verticalArrangement = Arrangement.spacedBy(Space.lg),
            ) {
                if (selecting) {
                    val all = organizer.picked.orEmpty().containsAll(selectable)
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                        bay.design.PillButton(strings.t(if (all) "tabGroup.none" else "tabGroup.all"), Modifier.testTag("tab-selection-all"), compact = true) {
                            organizer.begin(if (all) emptyList() else selectable)
                        }
                        BayText(strings.t("tabGroup.selected", mapOf("count" to "${organizer.selection.size}")), weight = FontWeight.SemiBold)
                    }
                } else if (space != null) {
                    val name = spaceName(space, strings)
                    Row(Modifier.heightIn(min = 44.dp), horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically) {
                        Row(
                            Modifier.weight(1f).testTag("tab-switcher-icon").semantics { contentDescription = strings.t("space.edit.title", mapOf("name" to name)) }.pressFeedback { browser.panel = Panel.SPACE_EDIT },
                            horizontalArrangement = Arrangement.spacedBy(Space.sm),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SpaceGlyph(space, name, 30.dp)
                            BayText(name, Modifier.testTag("tab-switcher-space").semantics { heading() }, variant = TextVariant.TITLE, maxLines = 1)
                        }
                        Box(
                            Modifier.size(40.dp).testTag("space-overview-open").pressFeedback { browser.showSpaceOverview() }
                                .clearAndSetSemantics { contentDescription = strings.t("spaces.overview"); role = Role.Button }
                                .background(Theme.colors.fill, CircleShape),
                            contentAlignment = Alignment.Center,
                        ) { BayIconView(BayIcon.UNFOLD, size = IconSize.small, color = Theme.colors.muted) }
                        if (browser.recentChoices.isNotEmpty() || app.store.canJumpTab(false) || app.store.canJumpTab(true)) {
                            RecentMenu(browser, strings)
                        }
                        if (browser.activeTab?.private != true) ReadingMenu(browser, strings)
                        Box(
                            Modifier.size(40.dp).testTag("tab-switcher-settings").pressFeedback(onClick = onSettings)
                                .clearAndSetSemantics { contentDescription = strings.t("bar.settings"); role = Role.Button }
                                .background(Theme.colors.fill, CircleShape),
                            contentAlignment = Alignment.Center,
                        ) { BayIconView(BayIcon.SETTINGS, size = IconSize.small, color = Theme.colors.muted) }
                    }
                }
                if (!selecting && essentials.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(GAP), verticalArrangement = Arrangement.spacedBy(GAP), maxItemsInEachRow = ESSENTIAL_COLUMNS) {
                        essentials.forEachIndexed { index, pin -> key(pin.id) {
                            val active = app.pinTabs[pin.id] == app.activeTabId
                            val badge = app.pinBadges[pin.id]
                            val name = (badge?.title ?: pin.title).ifEmpty { displayUrl(pin.url) }
                            var menu by remember(pin.id) { mutableStateOf(false) }
                            Box(
                                Modifier.size(essentialWidth, 64.dp)
                                    .testTag("tab-essential-$index")
                                    .clearAndSetSemantics {
                                        contentDescription = badge.spoken(name, strings)
                                        role = Role.Button
                                        onClick { browser.openPin(pin); true }
                                        selected = active
                                        customActions = listOfNotNull(
                                            CustomAccessibilityAction(strings.t("tabGroup.menu")) { menu = true; true },
                                            if (browser.awayFromHome(pin)) CustomAccessibilityAction(strings.t("tabGroup.home")) { browser.returnPinHome(pin); true } else null,
                                            CustomAccessibilityAction(badge.toggleLabel(strings)) { browser.toggleBadge(pin); true },
                                            CustomAccessibilityAction(strings.t("pin.unpin")) { browser.unpin(pin); true },
                                        )
                                    }
                                    .carry(drop, Landing.Pin(pin.id, true), tap = { browser.openPin(pin) }, hold = { menu = true })
                                    .background(Theme.colors.fill, RoundedCornerShape(Radius.tile))
                                    .border(2.dp, if (active) Theme.colors.accent else Color.Transparent, RoundedCornerShape(Radius.tile)),
                                contentAlignment = Alignment.Center,
                            ) {
                                SiteIcon(app, pin.url, 30.dp)
                                PinUnread(badge, Modifier.align(Alignment.TopEnd).padding(5.dp))
                                if (menu) {
                                    HoldMenu(onDismiss = { menu = false }) {
                                        PinHomeChoice(browser, pin, strings) { menu = false }
                                        PinPositionChoices(browser, pin, strings) { menu = false }
                                        MenuChoice(badge.toggleLabel(strings)) { menu = false; browser.toggleBadge(pin) }
                                        MenuChoice(strings.t("pin.unpin"), destructive = true) { menu = false; browser.unpin(pin) }
                                    }
                                }
                            }
                        } }
                    }
                }
                if (!selecting && (rows.isNotEmpty() || app.folders.isNotEmpty() || naming != null)) {
                    PinnedSection(browser, strings, rows, drop, naming, { naming = it }) { folder ->
                        onPreview(FolderPreview(
                            folder.id, folder.name,
                            onRename = { naming = FolderNaming.Rename(folder.id) },
                            onDelete = { browser.deleteFolder(folder.id) },
                            savePosition = { browser.pinPreviewReturn = app.activeSpaceId to scroll.value },
                        ))
                    }
                }
                if (!selecting && browser.activeTab?.private == false) FeedFolders(browser, strings)
                if (drop.source is Landing.Pin || (draggingRegular && rows.isEmpty() && app.folders.isEmpty())) {
                    val unpin = drop.source is Landing.Pin
                    Box(
                        Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag(if (unpin) "tab-pin-unpin" else "tab-pin-drop")
                            .landing(drop, if (unpin) Landing.Unpin else Landing.Pinned)
                            .background(Theme.colors.fill, RoundedCornerShape(Radius.control)),
                        contentAlignment = Alignment.Center,
                    ) { BayText(strings.t(if (unpin) "tabGroup.unpin" else "tabGroup.drop"), variant = TextVariant.CALLOUT) }
                } else if (!selecting && (tabs.isNotEmpty() || (essentials.isEmpty() && rows.isEmpty()))) {
                    Row(horizontalArrangement = Arrangement.spacedBy(Space.md), verticalAlignment = Alignment.CenterVertically) {
                        BayText(
                            if (tabs.size == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to "${tabs.size}")),
                            Modifier.testTag("tab-switcher-count"),
                            variant = TextVariant.FOOTNOTE,
                            weight = FontWeight.Medium,
                            color = Theme.colors.overWallpaper,
                        )
                        Box(Modifier.weight(1f).height(1.dp).background(Theme.colors.foreground.copy(alpha = 0.1f)))
                        if (selectable.isNotEmpty()) {
                            BayText(
                                strings.t("tabGroup.select"),
                                Modifier.testTag("tab-select").pressFeedback { organizer.begin() }.padding(vertical = Space.md),
                                variant = TextVariant.CALLOUT, weight = FontWeight.SemiBold, color = Theme.colors.overWallpaper,
                            )
                        }
                        if (tabs.size > 1) {
                            BayText(
                                strings.t("tabs.clear"),
                                Modifier.testTag("tab-switcher-archive-all")
                                    .clearAndSetSemantics { contentDescription = strings.t("tabs.archiveAllCount", mapOf("count" to "${tabs.size}")); role = Role.Button }
                                    .pressFeedback {
                                        Haptics.tick(view)
                                        browser.archiveAll()
                                    }.padding(vertical = Space.md),
                                variant = TextVariant.FOOTNOTE,
                                weight = FontWeight.Medium,
                                color = Theme.colors.overWallpaper,
                            )
                        }
                    }
                }
                // Animate within the grid so a scroll never looks like a change of slots. Ease the
                // last row away too, or a scrolled-to-bottom switcher jumps by a whole row.
                LookaheadScope {
                    FlowRow(
                        Modifier.animateContentSize(tween(200)),
                        horizontalArrangement = Arrangement.spacedBy(GAP),
                        verticalArrangement = Arrangement.spacedBy(Space.lg),
                        maxItemsInEachRow = COLUMNS,
                    ) {
                        tabs.forEachIndexed { index, tab ->
                            val pair = pairs[tab.id]
                            if (pair != null) {
                                if (tab.id == pair.leftId) key("pair", pair.leftId) {
                                    PairCard(browser, strings, pair, cardWidth, cardWidth * CARD_RATIO,
                                        Modifier.animateBounds(this@LookaheadScope, boundsTransform = { _, _ -> tween(200) }))
                                }
                                return@forEachIndexed
                            }
                            val group = grouped[tab.id]
                            if (group != null && group.tabIds.first() == tab.id) {
                                key("group", group.id) {
                                    GroupStack(browser, strings, group, drop, Modifier.width(inner).animateBounds(this@LookaheadScope, boundsTransform = { _, _ -> tween(200) }))
                                }
                            }
                            if (group?.collapsed != true) key(tab.id) {
                                val returningLast = remember(tab.id) {
                                    index == tabs.lastIndex && lastGrid?.let { it.first < tabs.size && it.second != tab.id } == true
                                }
                                TabCard(
                                    browser, strings, tab, index, tabs.size, cardWidth, tab.id == app.activeTabId,
                                    drop, group, if (returningLast) viewport.bottom - clearOfBar else null,
                                    Modifier.animateBounds(this@LookaheadScope, boundsTransform = { _, _ -> tween(200) }),
                                )
                            }
                        }
                    }
                }
            }
            PairDropEdges(drop, strings)
            CardCarryOverlay(drop, scroll, window, clearOfBar, strings)
        }
    }
}

/** Signed exit position in pixels, or zero for a cancelled drag. Never turn back after a long swipe. */
internal fun tabSwipeTarget(distance: Float, width: Float, velocity: Float, flingThreshold: Float): Float {
    val flick = abs(velocity) > flingThreshold && velocity * distance > 0f
    if (abs(distance) <= width * 0.4f && !flick) return 0f
    val travel = maxOf(width * 1.6f, abs(distance) + width * 0.35f)
    return if (distance > 0f) travel else -travel
}

@Composable
private fun RecentMenu(browser: BrowserModel, strings: Strings) {
    var open by remember(browser.app.activeTabId) { mutableStateOf(false) }
    Box {
        Box(
            Modifier.size(40.dp).testTag("recent-tabs").pressFeedback { open = true }
                .clearAndSetSemantics { contentDescription = strings.t("tabs.recent"); role = Role.Button }
                .background(Theme.colors.fill, CircleShape),
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.HISTORY, size = IconSize.small, color = Theme.colors.muted) }
        if (open && !browser.tabChoicesLocked) HoldMenu(onDismiss = { open = false }) {
            Column(Modifier.heightIn(max = 440.dp).verticalScroll(rememberScrollState())) {
                listOf(false, true).forEach { forward ->
                    bay.design.ActionRow(
                        strings.t(if (forward) "tabs.trailForward" else "tabs.trailBack"),
                        if (forward) "tab-trail-forward" else "tab-trail-back",
                        icon = if (forward) BayIcon.FORWARD else BayIcon.BACK,
                        enabled = browser.app.store.canJumpTab(forward),
                    ) {
                        open = false
                        browser.jumpTab(forward)
                    }
                }
                BayText(strings.t("tabs.recent"), Modifier.padding(horizontal = Space.lg, vertical = Space.sm),
                    variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
                browser.recentChoices.take(12).forEach { tab ->
                    bay.design.ActionRow(
                        tab.title.ifEmpty { displayUrl(tab.url) }, "recent-tab-${tab.id}",
                        leading = { SiteIcon(browser.app, tab.url, 24.dp) },
                    ) {
                        open = false
                        browser.pickRecent(tab.id)
                    }
                }
            }
        }
    }
}

@Composable
private fun ReadingMenu(browser: BrowserModel, strings: Strings) {
    var open by remember { mutableStateOf(false) }
    Box {
        Box(
            Modifier.size(40.dp).testTag("reading-options").pressFeedback { open = true }
                .clearAndSetSemantics { contentDescription = strings.t("reading.options"); role = Role.Button }
                .background(Theme.colors.fill, CircleShape),
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.READER, size = IconSize.small, color = Theme.colors.muted) }
        if (open) HoldMenu(onDismiss = { open = false }) {
            val unfinished = browser.app.tabs.filter { browser.readingPercent(it, unfinishedOnly = true) > 0 }
            if (unfinished.isNotEmpty()) {
                BayText(strings.t("reading.continue"), Modifier.padding(horizontal = Space.lg, vertical = Space.sm),
                    variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
                unfinished.sortedByDescending { it.lastVisit }.take(3).forEach { tab ->
                    bay.design.ActionRow(
                        tab.title.ifEmpty { displayUrl(tab.url) }, "reading-continue-${tab.id}",
                        detail = strings.t("reading.percent", mapOf("percent" to "${browser.readingPercent(tab)}")),
                    ) {
                        open = false
                        browser.continueReading(tab)
                    }
                }
            }
            val enabled = browser.app.reading.enabled()
            bay.design.ActionRow(strings.t("reading.progress"), "reading-progress", toggle = enabled) {
                open = false
                browser.setReadingEnabled(!enabled)
            }
        }
    }
}

/**
 * A tab's card: its picture (or icon, or the wallpaper for a new tab), a close button, and its site below. Swiped left
 * it goes to the archive; swiped right it closes for good, as the close button does. Up and down scroll the tabs.
 */
@Composable
private fun TabCard(
    browser: BrowserModel, strings: Strings, tab: BrowserTab, index: Int, count: Int, width: Dp, active: Boolean,
    drop: TabDrop, group: TabGroup?, revealAbove: Float?, modifier: Modifier,
) {
    val app = browser.app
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
    val title = tab.title.ifEmpty { if (tab.url.isEmpty()) strings.t("tabs.newTab") else displayUrl(tab.url) }
    val site = if (tab.url.isEmpty()) title else displayUrl(tab.url).removePrefix("www.").substringBefore('/')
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
        Haptics.tick(view)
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
    DisposableEffect(tab.id) { onDispose { browser.cardFrames.remove(tab.id) } }
    Column(
        modifier.width(width).zIndex(if (dismissing || swipe.value != 0f) 1f else 0f)
            // Before the layer that moves the card, so the finger is followed in screen terms, not the moving card's.
            // Started on a card, a sideways drag is the card's, not the space's (TabSwitcher's own drag): thrown far
            // enough, or flicked, it goes off that side, left to the archive and right closed; short of that it comes back.
            .pointerInput(tab.id, selecting) {
                if (selecting) return@pointerInput
                val tracker = androidx.compose.ui.input.pointer.util.VelocityTracker()
                var distance = 0f
                detectHorizontalDragGestures(
                    onDragStart = {
                        tracker.resetTracking()
                        distance = swipe.value
                    },
                    onDragEnd = {
                        if (dismissing) return@detectHorizontalDragGestures
                        val speed = tracker.calculateVelocity().x
                        val target = tabSwipeTarget(distance, size.width.toFloat(), speed, 1_200.dp.toPx())
                        if (target != 0f) {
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
                val morphing = browser.opening?.id == tab.id || browser.zoom?.tab?.id == tab.id
                alpha = (entry?.value ?: 1f) * (if (morphing) 0f else if (selecting && !tab.organizable) 0.4f else 1f - exit.value)
            },
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        Box {
            Box(
                Modifier.size(width, height)
                    .testTag("tab-card-$index")
                    .clearAndSetSemantics {
                        if (bay.app.BuildConfig.BAY_LAB) this[LabCard.opacity] = { (entry?.value ?: 1f) * (1f - exit.value) }
                        contentDescription = if (selecting) title else strings.t("tabs.openLabel", mapOf("title" to title))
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
                        // Unclipped: a card scrolled out of sight still has its place, which boundsInRoot cuts to nothing.
                        browser.cardFrames[tab.id] = Rect(it.positionInRoot(), it.size.toSize())
                    }
                    // A lambda, not ::choose: two references to a local function are equal whatever they captured, so
                    // `carry` kept the first one, and a tap while selecting opened the tab.
                    .carry(drop, Landing.Card(tab.id), enabled = !selecting && !dismissing, tap = { choose() }, hold = { browser.showPinMenu(tab) })
                    .clip(shape)
                    .background(if (tab.private) Color(0xFF171717) else Theme.colors.surface, shape)
                    .border(if (marked) 2.5.dp else 1.dp, if (marked) tint else Theme.colors.hairline, shape),
                contentAlignment = Alignment.Center,
            ) {
                val bitmap = rememberFileImage(tab.snapshot.takeUnless { tab.private }, with(LocalDensity.current) { width.roundToPx() })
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
            } else if (!selecting) Box(
                Modifier.align(Alignment.TopEnd).padding(6.dp).size(22.dp)
                    .testTag("tab-close-$index")
                    .clearAndSetSemantics { contentDescription = strings.t("tabs.closeLabel", mapOf("title" to title)); role = Role.Button }
                    .pressFeedback { dismiss(archive = false) }
                    .background(Color.Black.copy(alpha = 0.45f), CircleShape),
                contentAlignment = Alignment.Center,
            ) { BayIconView(BayIcon.CLOSE, size = 12.dp, color = Color.White) }
            // The card says it's private already; the badge shows it.
            if (tab.private) {
                Box(
                    Modifier.align(Alignment.TopStart).padding(6.dp).size(22.dp).testTag("tab-private-$index").clearAndSetSemantics {}
                        .background(Color(0xFF171717), CircleShape),
                    contentAlignment = Alignment.Center,
                ) { BayIconView(BayIcon.PRIVATE, size = 12.dp, color = Color(0xFFF4F4F5)) }
            }
        }
        Row(Modifier.clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            if (group != null) Box(Modifier.size(8.dp).background(spaceColor(group.color), CircleShape))
            if (tab.url.isNotEmpty()) SiteIcon(app, tab.url, 14.dp)
            BayText(site, Modifier.weight(1f), variant = TextVariant.CAPTION, tone = TextTone.MUTED, maxLines = 1)
        }
    }
}

@Composable
private fun SelectionCheck(checked: Boolean, modifier: Modifier = Modifier, partial: Boolean = false) {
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

/** Draw only cached previews. A folded group doesn't mount its members or change the active tab. */
@Composable
private fun GroupStack(browser: BrowserModel, strings: Strings, group: TabGroup, drop: TabDrop, modifier: Modifier) {
    val organizer = browser.organizer
    val app = browser.app
    val tint = spaceColor(group.color)
    val colors = Theme.colors
    val shape = RoundedCornerShape(Radius.tile)
    val picked = organizer.picked.orEmpty()
    val count = group.tabIds.size
    val marked = group.tabIds.count { it in picked }
    val allSelected = marked == count
    val partial = marked > 0 && !allSelected
    val label = strings.t(if (group.collapsed) "tabGroup.expand" else "tabGroup.collapse", mapOf("name" to group.title))
    val total = if (count == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to "$count"))
    val menu = strings.t("tabGroup.actions", mapOf("name" to group.title))
    Row(
        modifier.landing(drop, Landing.Stack(group.id)).background(colors.surface, shape)
            .background(tint.copy(alpha = 0.10f), shape)
            .border(if (app.activeTabId in group.tabIds || allSelected) 2.dp else 1.dp, tint.copy(alpha = 0.65f), shape)
            .padding(horizontal = Space.sm, vertical = Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = 52.dp).testTag("tab-group-${group.id}")
                .clearAndSetSemantics {
                    contentDescription = "$label, $total"
                    role = Role.Button
                    onClick { organizer.fold(group); true }
                }.pressFeedback { organizer.fold(group) },
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (group.collapsed) {
                val preview = group.tabIds.take(3).mapNotNull { id -> app.tabs.firstOrNull { it.id == id && !it.private } }
                Box(Modifier.size(66.dp, 72.dp), contentAlignment = Alignment.CenterStart) {
                    preview.indices.reversed().forEach { index ->
                        val tab = preview[index]
                        val thumb = rememberFileImage(tab.snapshot, with(LocalDensity.current) { 46.dp.roundToPx() })
                        val card = RoundedCornerShape(Radius.control)
                        Box(
                            Modifier.size(46.dp, 58.dp).graphicsLayer {
                                rotationZ = index * 5f
                                translationX = index * 8.dp.toPx()
                            }.clip(card).background(colors.surface).border(1.dp, tint, card),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (thumb == null) SiteIcon(app, tab.url, 20.dp)
                            else Image(thumb, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                        }
                    }
                }
            } else Box(Modifier.size(12.dp).background(tint, CircleShape))
            Column(Modifier.weight(1f)) {
                BayText(group.title, variant = TextVariant.CALLOUT, weight = FontWeight.SemiBold, maxLines = 1)
                BayText(total, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            }
            BayIconView(if (group.collapsed) BayIcon.CHEVRON else BayIcon.DOWN, size = IconSize.small, color = colors.muted)
        }
        if (organizer.selecting) {
            Box(
                Modifier.size(48.dp).testTag("tab-group-select-${group.id}").pressFeedback { organizer.toggle(group.tabIds) }
                    .clearAndSetSemantics {
                        contentDescription = strings.t(if (allSelected) "tabGroup.none" else "tabGroup.all") + ", " + group.title
                        role = Role.Checkbox
                        toggleableState = if (partial) ToggleableState.Indeterminate else ToggleableState(allSelected)
                        stateDescription = strings.t("tabGroup.selected", mapOf("count" to "$marked"))
                    },
                contentAlignment = Alignment.Center,
            ) { SelectionCheck(allSelected, partial = partial) }
        } else {
            Box(
                Modifier.size(48.dp).testTag("tab-group-menu-${group.id}")
                    .pressFeedback { organizer.commands(group.tabIds, group.id) }
                    .clearAndSetSemantics { contentDescription = menu; role = Role.Button },
                contentAlignment = Alignment.Center,
            ) { BayIconView(BayIcon.MORE, size = IconSize.control) }
        }
    }
}
