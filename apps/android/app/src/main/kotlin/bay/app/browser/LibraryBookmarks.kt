package bay.app.browser

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import bay.app.Strings
import bay.core.Action
import bay.core.BookmarkDrop
import bay.core.BookmarkTreeRow
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.PillButton
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.reducedMotion
import kotlin.math.abs
import kotlinx.coroutines.launch

/** How far a held row has to move before it's being carried, rather than picked. */
private val CARRY_SLOP = 8.dp

private val ROW_SHAPE = RoundedCornerShape(Radius.control)

/** Where a carried row would land: inside the folder under it, or on one side of the row under it. */
private enum class BookmarkLanding { BEFORE, INSIDE, AFTER }

/** The row a finger carries to a new place. [top] is where it's drawn in the list, whatever place it has there. */
private class CarriedRow(private val scroll: LazyListState) {
    var id by mutableStateOf<String?>(null)
        private set
    var over by mutableStateOf<Pair<String, BookmarkLanding>?>(null)
        private set
    private var top by mutableFloatStateOf(0f)

    private fun place(id: String?): LazyListItemInfo? = scroll.layoutInfo.visibleItemsInfo.firstOrNull { it.key == id }

    fun offset(id: String): Float = if (id == this.id) place(id)?.let { top - it.offset } ?: 0f else 0f

    fun lift(id: String) {
        top = place(id)?.offset?.toFloat() ?: return
        this.id = id
    }

    /** Moves it; true when it's over another place than before. */
    fun move(by: Float, rows: List<BookmarkTreeRow>): Boolean {
        val carried = place(id) ?: return false
        top += by
        val middle = top + carried.size / 2f
        val under = scroll.layoutInfo.visibleItemsInfo.firstOrNull { it.key != id && middle >= it.offset && middle < it.offset + it.size }
        val row = rows.firstOrNull { it.id == under?.key }
        val next = if (under == null || row == null) null else {
            val part = (middle - under.offset) / under.size
            row.id to when {
                row.folder && part > 1 / 3f && part < 2 / 3f -> BookmarkLanding.INSIDE
                part < 0.5f -> BookmarkLanding.BEFORE
                else -> BookmarkLanding.AFTER
            }
        }
        if (next == over) return false
        over = next
        return next != null
    }

    /** Let go: from where it is, it settles into the place it has in the list now. */
    suspend fun settle(reduced: Boolean) {
        over = null
        val id = id ?: return
        // The list has laid out its new order.
        repeat(2) { withFrameNanos {} }
        val from = top
        if (!reduced) animate(0f, 1f, 0f, Motion.settle.spec()) { part, _ -> place(id)?.let { top = from + (it.offset - from) * part } }
        if (this.id == id) this.id = null
    }
}

/**
 * The space's bookmarks, its folders opening where they sit. Holding a row picks it; held and moved it's carried to
 * another place, or into a folder. A search looks through every folder.
 */
@Composable
internal fun BookmarkList(browser: BrowserModel, strings: Strings, list: LibraryList) {
    val app = browser.app
    val library = browser.library
    val space = app.activeSpaceId
    val open = library.folders(space)
    val searching = library.query.isNotBlank()
    val rows = remember(app.revision, space, open, library.query) { browser.bookmarksShown() }
    val current by rememberUpdatedState(rows)
    val carried = remember(list, space) { CarriedRow(list.scroll) }
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    val reduced = reducedMotion()
    LazyColumn(
        Modifier.fillMaxSize().testTag("bookmarks-screen"), list.scroll,
        PaddingValues(start = Space.sm, end = Space.sm, top = Space.xs, bottom = Space.lg), verticalArrangement = Arrangement.spacedBy(Space.xxs),
    ) {
        if (rows.isEmpty()) item("empty") {
            if (searching) NoMatches(strings.t("bookmarks.noMatches", mapOf("query" to library.query.trim())), "bookmarks-no-matches")
            else NoBookmarks(browser, strings)
        }
        items(rows, { it.id }) { row ->
            val moving = carried.id == row.id
            val place = if (moving) Modifier.zIndex(1f).graphicsLayer { translationY = carried.offset(row.id) }
            else Modifier.animateItem(fadeInSpec = Motion.tint(), placementSpec = Motion.settle.spec(), fadeOutSpec = Motion.exit())
            val open = {
                when {
                    library.selecting -> library.toggle(row.id)
                    !row.folder -> {
                        browser.closeDrawer()
                        browser.open(OpenTarget.Url(row.url), false)
                    }
                    searching -> {
                        library.search("")
                        browser.unfold(row.id)
                    }
                    else -> library.toggleFolder(space, row.id)
                }
            }
            BookmarkRow(
                browser, strings, row, place, carried = moving, landing = carried.over?.takeIf { it.first == row.id }?.second, onOpen = open,
                touch = Modifier.pointerInput(row.id, library.selecting, searching) {
                    bookmarkTouch(
                        holds = !library.selecting, carries = !searching, onTap = open,
                        onHold = { Haptics.tick(view) }, onPick = { library.toggle(row.id) }, onLift = { carried.lift(row.id) },
                        onMove = { if (carried.move(it, current)) Haptics.tick(view) },
                    ) {
                        if (carried.over?.let { (target, landing) -> browser.place(row.id, target, landing) } == true) Haptics.commit(view)
                        scope.launch { carried.settle(reduced) }
                    }
                },
            )
        }
    }
}

/** One finger on a bookmark's row: a tap; held and let go where it was, which picks it; held and moved, which carries it. */
private suspend fun PointerInputScope.bookmarkTouch(
    holds: Boolean, carries: Boolean, onTap: () -> Unit, onHold: () -> Unit, onPick: () -> Unit, onLift: () -> Unit, onMove: (Float) -> Unit, onDrop: () -> Unit,
) = awaitEachGesture {
    val down = awaitFirstDown()
    var left = false
    val up = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) { waitForUpOrCancellation().also { left = it == null } }
    when {
        up != null -> {
            up.consume()
            onTap()
        }
        left || !holds -> return@awaitEachGesture
        else -> {
            onHold()
            var travelled = 0f
            var lifted = false
            val ended = drag(down.id) { change ->
                val by = change.positionChange().y
                travelled += by
                change.consume()
                if (carries && !lifted && abs(travelled) > CARRY_SLOP.toPx()) {
                    lifted = true
                    onLift()
                }
                if (lifted) onMove(by)
            }
            if (lifted) onDrop() else if (ended) onPick()
        }
    }
}

/** Puts a carried row where it was let go; false when it can't be there (a folder inside itself). */
private fun BrowserModel.place(id: String, target: String, landing: BookmarkLanding): Boolean {
    val space = app.activeSpaceId
    val place = if (landing == BookmarkLanding.INSIDE) BookmarkDrop(target, null) else app.store.bookmarkDrop(space, id, target, landing == BookmarkLanding.AFTER) ?: return false
    return app.dispatch(Action.MoveBookmark(space, id, place.parentId, place.index))
}

/** A folder with its count, turning to show it's open, or a link with its site's icon. The page showing sits on a light wash. */
@Composable
private fun BookmarkRow(
    browser: BrowserModel, strings: Strings, row: BookmarkTreeRow, modifier: Modifier, carried: Boolean, landing: BookmarkLanding?, touch: Modifier, onOpen: () -> Unit,
) {
    val colors = Theme.colors
    val library = browser.library
    val picked = row.id in library.selected
    val open = row.id in library.folders(browser.app.activeSpaceId)
    val title = row.title.ifEmpty { displayUrl(row.url) }
    val count = if (row.links == 1u) strings.t("drawer.linksOne") else strings.t("drawer.links", mapOf("count" to "${row.links}"))
    val turn by animateFloatAsState(if (open) 90f else 0f, Motion.snap.spec(), label = "folder")
    val wash = when {
        landing == BookmarkLanding.INSIDE -> colors.accent.copy(alpha = 0.3f)
        picked -> colors.accent.copy(alpha = 0.14f)
        row.url == browser.activeUrl && !row.folder -> colors.fill
        else -> Color.Transparent
    }
    val remove = RowRemoval(strings.t(if (row.folder) "bookmarks.removeFolder" else "bookmarks.removeLabel", mapOf("title" to title))) {
        browser.removeListed(LibraryPart.BOOKMARKS, listOf(row.id))
    }
    SwipeAway(remove.takeUnless { library.selecting }, modifier) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = BarSize.target).testTag("drawer-row-${row.id}")
                .then(if (carried) Modifier.elevated(Elevation.lifted, ROW_SHAPE) else Modifier)
                .background(colors.surface, ROW_SHAPE).background(wash, ROW_SHAPE)
                .drawBehind {
                    if (landing == null || landing == BookmarkLanding.INSIDE) return@drawBehind
                    val y = if (landing == BookmarkLanding.BEFORE) 0f else size.height
                    drawLine(colors.accent, Offset(0f, y), Offset(size.width, y), Space.xxs.toPx())
                }
                .clearAndSetSemantics {
                    contentDescription = if (row.folder) "$title, $count" else title
                    if (library.selecting) {
                        role = Role.Checkbox
                        toggleableState = ToggleableState(picked)
                    } else {
                        role = Role.Button
                        customActions = bookmarkActions(browser, strings, row, remove)
                    }
                    val does = if (row.folder && !library.selecting) strings.t(if (open) "drawer.closeFolder" else "drawer.openFolder", mapOf("title" to title)) else null
                    onClick(does) { onOpen(); true }
                }
                .then(touch)
                .padding(start = Space.sm + Space.lg * row.depth.toInt(), end = Space.sm, top = Space.xs, bottom = Space.xs),
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (library.selecting) SelectionMark(picked)
            if (row.folder) Box(Modifier.size(LEADING), contentAlignment = Alignment.Center) { BayIconView(BayIcon.FOLDER, size = IconSize.control) }
            else SiteIcon(browser.app, row.url, LEADING)
            BayText(title, Modifier.weight(1f), variant = TextVariant.CALLOUT, weight = if (row.folder) FontWeight.SemiBold else null, maxLines = titleLines())
            if (row.folder) {
                if (row.links > 0u) BayText("${row.links}", variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
                BayIconView(BayIcon.CHEVRON, Modifier.graphicsLayer { rotationZ = turn }, size = IconSize.inline, color = colors.muted)
            }
        }
    }
}

/** What a screen reader can do with a row besides opening it, without picking it first. */
private fun bookmarkActions(browser: BrowserModel, strings: Strings, row: BookmarkTreeRow, remove: RowRemoval): List<CustomAccessibilityAction> {
    fun action(word: String, run: () -> Unit) = CustomAccessibilityAction(strings.t(word)) { run(); true }
    return listOf(
        if (row.folder) action("folder.preview") { browser.previewBookmarks(row) } else action("drawer.share") { browser.share(row.url) },
        action("drawer.rename") { browser.library.edit = LibraryEdit.Rename(row) },
        action("drawer.move") { browser.library.edit = LibraryEdit.Move(listOf(row.id)) },
        action("tabGroup.select") { browser.library.toggle(row.id) },
        CustomAccessibilityAction(remove.label) { remove.run(); true },
    )
}

/** Nothing saved in this space: how bookmarks get here, and both ways to start. */
@Composable
private fun NoBookmarks(browser: BrowserModel, strings: Strings) {
    val space = browser.app.spaces.firstOrNull { it.id == browser.app.activeSpaceId }
    EmptyNote(
        BayIcon.BOOKMARK, strings.t("drawer.empty", mapOf("space" to space?.let { spaceName(it, strings) }.orEmpty())), strings.t("bookmarks.emptyDetail"), "bookmarks-empty",
    ) {
        if (browser.hasPage) PillButton(strings.t("drawer.saveHere"), Modifier.testTag("drawer-empty-save"), onClick = browser::saveFromLibrary)
        PillButton(strings.t("bookmarks.import"), Modifier.testTag("drawer-empty-import")) {
            browser.closeDrawer()
            browser.panel = Panel.IMPORT
        }
    }
}
