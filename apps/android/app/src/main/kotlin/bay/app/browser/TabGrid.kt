package bay.app.browser

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.add
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import bay.app.Strings
import bay.core.PinKind
import bay.core.cardTitles
import bay.core.tabGridColumns
import bay.core.tabGridPlacement
import bay.design.BarSize
import bay.design.BayText
import bay.design.Motion
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.reducedMotion
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize

/** Between two cards. */
internal val TAB_GAP = 10.dp

/** A card is a little taller than wide, like a phone's page shrunk down. */
internal const val CARD_RATIO = 1.32f

/** Where the tab view stood when a folder's preview opened a page from it, to come back to. */
internal class TabPlace(val spaceId: String, val index: Int, val offset: Int)

/**
 * Where each tab's card is on the screen with the tab view at rest. The tab view is a little smaller while it comes and
 * goes, so the places are told from inside it.
 */
internal class CardPlaces {
    /** The tab view itself, which fills the screen. */
    var screen: LayoutCoordinates? = null
    private val places = mutableStateMapOf<String, Rect>()

    operator fun get(id: String): Rect? = places[id]

    /** A card scrolled out of sight still has its place. */
    fun placed(id: String, card: LayoutCoordinates) {
        val at = screen?.takeIf { it.isAttached }?.localPositionOf(card, Offset.Zero) ?: return
        places[id] = Rect(at, card.size.toSize())
    }

    fun remove(id: String) {
        places.remove(id)
    }
}

/**
 * A space's Essentials, pinned pages and cards, built as they scroll into view. Few cards rest at the bottom, with the
 * newest beside the button for a new one; once they fill the screen they scroll, starting at the tab showing. A tap
 * beside them goes back to that tab.
 */
@Composable
internal fun TabGrid(
    browser: BrowserModel, strings: Strings, drop: TabDrop, feeds: FeedList, onPreview: (FolderPreview) -> Unit, modifier: Modifier = Modifier,
) {
    val app = browser.app
    val space = app.activeSpaceId
    val selecting = browser.organizer.selecting
    val tabs = browser.shownCards
    val cells = remember(tabs, app.tabGroups, app.tabPairs, selecting) { tabCells(tabs, app.tabGroups, app.tabPairs, selecting) }
    val titles = remember(tabs) { cardTitles(tabs) }
    val essentials = app.pins.filter { it.kind == PinKind.ESSENTIAL }
    val rows = app.pins.filter { it.kind == PinKind.ROW }
    // A folder name being typed in the Pinned section.
    var naming by remember { mutableStateOf<FolderNaming?>(null) }
    val heads = if (selecting) emptyList() else listOfNotNull(
        TabHead.ESSENTIALS.takeIf { essentials.isNotEmpty() },
        TabHead.PINNED.takeIf { rows.isNotEmpty() || app.folders.isNotEmpty() || naming != null },
        TabHead.FEEDS.takeIf { feeds.shown && !browser.inPrivate },
        TabHead.EMPTY.takeIf { tabs.isEmpty() },
    )
    BoxWithConstraints(modifier) {
        val density = LocalDensity.current
        val inner = maxWidth - Space.gutter * 2
        val columns = remember(inner) { columns(inner) }
        val cardWidth = cardWidth(inner, columns)
        val foot = tabViewFoot(typing = browser.overlay == Overlay.TABS)
        val cardHeight = with(density) { (cardWidth * CARD_RATIO + Space.xs + TextVariant.CAPTION.line(fontScale)).toPx() }
        val room = with(density) { (maxHeight - Space.sm - foot).toPx() }
        val gap = with(density) { Space.lg.toPx() }
        val last = remember(cells) { lastCards(cells) }
        fun blanks(above: Float, height: Float, room: Float): Int {
            if (last == null) return 0
            val cards = (cells.size - last).toUInt()
            return tabGridPlacement(cards, columns.toUInt(), height.toDouble(), gap.toDouble(), above.toDouble(), room.toDouble()).leadingCells.toInt()
        }
        val grid = remember {
            val place = browser.tabPlace?.takeIf { it.spaceId == space }
            val current = cells.indexOfFirst { it.holds(app.activeTabId) }
            when {
                place != null -> LazyGridState(place.index, place.offset)
                current < 0 -> LazyGridState()
                // Just far enough down for the card of the tab showing to be clear of the bar.
                else -> LazyGridState(heads.size + blanks(0f, cardHeight, room) + current, -(room - cardHeight).toInt().coerceAtLeast(0))
            }
        }
        // Until they have been laid out, the cards are taken to be all there is.
        val blankCells by remember(cells, columns, heads.size, cardHeight, room) {
            derivedStateOf {
                val seen = if (last == null) null else grid.cards(heads.size + last)
                if (seen == null) blanks(0f, cardHeight, room) else blanks(seen.above, seen.height, seen.room)
            }
        }
        // Read here and not by the grid as it measures: it comes from the last measure, so that would never end.
        val blank = blankCells
        val filled = remember(cells, last, blank) {
            if (last == null || blank == 0) cells else buildList<TabCell?> {
                addAll(cells.subList(0, last))
                repeat(blank) { add(null) }
                addAll(cells.subList(last, cells.size))
            }
        }
        // Nothing slides into place as the tab view opens.
        var settled by remember { mutableStateOf(false) }
        LaunchedEffect(Unit) {
            browser.tabPlace = null
            repeat(2) { withFrameNanos {} }
            settled = true
        }
        DisposableEffect(drop, grid) {
            drop.scroll = grid
            onDispose { drop.scroll = null }
        }
        // A card that Undo brings back at the end is scrolled to, as it may stand under the bar.
        val end = tabs.size to tabs.lastOrNull()?.id
        var before by remember { mutableStateOf(end) }
        LaunchedEffect(end) {
            val added = tabs.size > before.first && end.second != before.second
            before = end
            if (added) grid.animateScrollToItem(heads.size + blank + cells.lastIndex, -(room - cardHeight).toInt().coerceAtLeast(0))
        }
        LaunchedEffect(feeds.adding) {
            val at = heads.indexOf(TabHead.FEEDS)
            if (feeds.adding && at >= 0) grid.animateScrollToItem(at)
        }
        val placement = if (settled && !reducedMotion()) Motion.settle.spec<IntOffset>() else null
        LazyVerticalGrid(
            GridCells.Fixed(columns),
            Modifier.fillMaxSize().testTag("tab-grid")
                .then(if (selecting) Modifier else Modifier.pointerInput(Unit) { detectTapGestures { browser.leaveTabs() } }),
            state = grid,
            contentPadding = PaddingValues(start = Space.gutter, end = Space.gutter, top = Space.sm, bottom = foot),
            horizontalArrangement = Arrangement.spacedBy(TAB_GAP),
            verticalArrangement = Arrangement.spacedBy(Space.lg, Alignment.Bottom),
        ) {
            heads.forEach { head ->
                item(key = head, span = { GridItemSpan(maxLineSpan) }, contentType = head) {
                    Column(Modifier.animateItem(fadeInSpec = null, fadeOutSpec = null, placementSpec = placement)) {
                        when (head) {
                            TabHead.ESSENTIALS -> Essentials(browser, strings, essentials, drop, inner)
                            TabHead.PINNED -> PinnedSection(browser, strings, rows, drop, naming, { naming = it }) { folder ->
                                onPreview(FolderPreview(
                                    folder.id, folder.name,
                                    onRename = { naming = FolderNaming.Rename(folder.id) },
                                    onDelete = { browser.deleteFolder(folder.id) },
                                    savePosition = { browser.tabPlace = TabPlace(space, grid.firstVisibleItemIndex, grid.firstVisibleItemScrollOffset) },
                                ))
                            }
                            TabHead.FEEDS -> FeedFolders(browser, strings, feeds)
                            TabHead.EMPTY -> if (browser.inPrivate) NoPrivateTabs(strings) else NoTabs(strings)
                        }
                    }
                }
            }
            itemsIndexed(
                filled,
                key = { index, cell -> cell?.key ?: "blank:$index" },
                span = { _, cell -> GridItemSpan(if (cell is TabCell.Heading) maxLineSpan else 1) },
                contentType = { _, cell -> cell?.let { it::class } },
            ) { _, cell ->
                val moves = Modifier.animateItem(fadeInSpec = null, fadeOutSpec = null, placementSpec = placement)
                when (cell) {
                    is TabCell.Heading -> GroupStack(browser, strings, cell.group, drop, moves.fillMaxWidth())
                    is TabCell.Both -> PairCard(browser, strings, cell.pair, cardWidth, cardWidth * CARD_RATIO, moves)
                    is TabCell.Card -> {
                        val returned = remember { settled && cell.index == tabs.lastIndex && before.first < tabs.size && before.second != cell.tab.id }
                        val clear = if (returned) (browser.cardPlaces.screen?.size?.height ?: 0) - with(density) { foot.toPx() } else null
                        TabCard(browser, strings, cell, titles[cell.index], tabs.size, cardWidth, drop, clear, moves)
                    }
                    null -> Spacer(moves)
                }
            }
        }
    }
}

/** What stands over the cards. */
private enum class TabHead { ESSENTIALS, PINNED, FEEDS, EMPTY }

/** The tabs with a card: none for a space whose only tab is an empty one. */
internal val BrowserModel.shownCards get() = switcherTabs.let { tabs -> if (tabs.all { it.url.isEmpty() && !it.private }) emptyList() else tabs }

/** Size the preload from the same card geometry as the grid. Captions and margins
 * only reduce the number of rows that can fit. */
internal suspend fun BrowserModel.preloadCards(space: String, grid: IntSize, density: Density) {
    val inner = with(density) { grid.width.toDp() - Space.gutter * 2 }
    val columns = columns(inner)
    val width = with(density) { cardWidth(inner, columns).roundToPx() }
    if (width <= 0 || grid.height <= 0) return
    val rows = kotlin.math.ceil(grid.height / (width * CARD_RATIO)).toInt()
    app.store.tabCardSnapshots(space, columns.toUInt(), rows.toUInt()).forEach { preloadFileImage(it, width) }
}

private fun columns(inner: Dp) = tabGridColumns(inner.value.toDouble(), TAB_GAP.value.toDouble()).toInt()

private fun cardWidth(inner: Dp, columns: Int) = (inner - TAB_GAP * (columns - 1)) / columns

/** The room kept free under the cards: the bar's, or the keyboard's while something in the tab view is `typing`. */
@Composable
internal fun tabViewFoot(typing: Boolean): Dp {
    val bar = WindowInsets.navigationBars.add(WindowInsets(bottom = BarSize.height + BarSize.bottom))
    return (if (typing) bar.union(WindowInsets.ime) else bar).asPaddingValues().calculateBottomPadding() + Space.lg
}

/** The last cards as they were laid out: what stands over them, how tall they are and the room there is. */
private class SeenCards(val above: Float, val height: Float, val room: Float)

/** Null before anything was laid out. [SeenCards.above] is endless once what starts the list is out of sight. */
private fun LazyGridState.cards(first: Int): SeenCards? {
    val items = layoutInfo.visibleItemsInfo
    val top = items.firstOrNull() ?: return null
    val cards = items.filter { it.index >= first }
    val above = if (top.index > 0 || cards.isEmpty()) Float.POSITIVE_INFINITY else (cards.first().offset.y - top.offset.y).toFloat()
    val room = layoutInfo.viewportSize.height - layoutInfo.beforeContentPadding - layoutInfo.afterContentPadding
    return SeenCards(above, cards.maxOfOrNull { it.size.height }?.toFloat() ?: 0f, room.toFloat())
}

@Composable
private fun NoTabs(strings: Strings) {
    Column(
        Modifier.fillMaxWidth().padding(vertical = Space.xxl).testTag("tabs-empty"),
        verticalArrangement = Arrangement.spacedBy(Space.xs), horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayText(strings.t("tabs.empty"), variant = TextVariant.HEADLINE, textAlign = TextAlign.Center)
        BayText(strings.t("tabs.emptyDetail"), variant = TextVariant.SUBHEAD, textAlign = TextAlign.Center, color = Theme.colors.overWallpaper)
    }
}
