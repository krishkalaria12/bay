package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.Suggestion
import bay.core.cleanUrl
import bay.core.pageTitle
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback
import kotlinx.coroutines.delay

/** The shape a chosen row is filled in. */
private val rowShape = RoundedCornerShape(Radius.tile)

@Composable
private fun Modifier.markedWhen(marked: Boolean) = if (marked) background(Theme.colors.fill, rowShape) else this

/** Holding this offers more to do with it, in a menu over it. */
internal fun Modifier.holdOffers(menu: HoldMenu, items: () -> List<HoldItem>): Modifier = composed {
    val frame = remember { arrayOf(Rect.Zero) }
    onGloballyPositioned { frame[0] = it.boundsInWindow() }.holdMenu(menu, HoldSide.START, { frame[0] }, items)
}

/** One line of the sheet. `marked`: it's what Go opens, or what the arrow keys are on. */
@Composable
internal fun SearchLineRow(line: SearchLine, state: SearchState, strings: Strings, menu: HoldMenu, paint: BarPaint, marked: Boolean, height: Dp) {
    when (line) {
        is SearchLine.Found -> SuggestionRow(line, state, strings, menu, paint, marked, height)
        is SearchLine.Page -> PageRow(line, state.browser, strings, paint, height) { state.leaveFor { state.browser.share(line.tab.url) } }
        is SearchLine.Act -> ActRow(line, paint, marked, height)
        is SearchLine.Label -> BayText(
            line.words, Modifier.padding(horizontal = Space.sm, vertical = Space.xs).testTag(line.id), variant = TextVariant.FOOTNOTE, color = paint.muted,
        )
    }
}

/** A row's icon and two lines, laid out the same in every kind of row. */
@Composable
private fun RowScope.LineFace(title: String, detail: String?, ink: Color, muted: Color, saved: Boolean = false, detailLines: Int = 1, icon: @Composable () -> Unit) {
    Box(Modifier.width(SearchSheet.rowIcon), contentAlignment = Alignment.Center) { icon() }
    Column(Modifier.weight(1f).padding(vertical = SearchSheet.rowInset)) {
        BayText(title, color = ink, maxLines = 1)
        if (detail != null) {
            Row(horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically) {
                if (saved) BayIconView(BayIcon.BOOKMARKED, size = IconSize.inline, color = muted)
                BayText(detail, variant = TextVariant.FOOTNOTE, color = muted, maxLines = detailLines)
            }
        }
    }
}

/**
 * One suggestion: a page, a search or a sum, with a button that puts its text into the field below it. Holding one
 * offers it in a new tab.
 */
@Composable
private fun SuggestionRow(line: SearchLine.Found, state: SearchState, strings: Strings, menu: HoldMenu, paint: BarPaint, marked: Boolean, height: Dp) {
    val (row, index) = line.row to line.index
    val app = state.browser.app
    val words = rowWords(row, app, strings, state.browser.engine.name)
    val offers = { listOf(HoldItem("suggestion-new-tab-$index", strings.t("linkMenu.openTab"), BayIcon.ADD) { state.openNew(row) }) }
    Row(Modifier.fillMaxWidth().markedWhen(marked), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).testTag(line.id)
                .pressFeedback { state.choose(row) }.holdOffers(menu, offers)
                .clearAndSetSemantics {
                    contentDescription = "${words.title}, ${words.detail}"
                    role = Role.Button
                    customActions = offers().asActions()
                }
                .heightIn(min = height).padding(start = Space.sm),
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LineFace(words.title, words.detail, paint.ink, paint.muted, saved = words.saved) {
                when (row) {
                    is Suggestion.Page -> SiteIcon(app, row.url)
                    is Suggestion.Scope -> SiteIcon(app, row.scope.home)
                    is Suggestion.Result -> ResultPicture(app, row)
                    else -> BayIconView(BayIcon.SEARCH, size = IconSize.row, color = paint.muted)
                }
            }
        }
        words.fill?.let { fill ->
            FieldButton("suggestion-fill-$index", strings.t("search.fillIn", mapOf("title" to words.title)), BayIcon.FILL_DOWN, paint.muted, IconSize.small) {
                state.fill(fill)
            }
        }
    }
}

/** A row's words. [fill] is what its button puts into the field; [saved], the detail says where it's bookmarked. */
private class RowWords(val title: String, val detail: String, val fill: String? = null, val saved: Boolean = false)

private fun rowWords(row: Suggestion, app: AppModel, strings: Strings, engine: String): RowWords = when (row) {
    is Suggestion.Page -> {
        val address = displayUrl(row.url)
        // Where the page is saved: "Personal · Watchlist", or the space alone at its top level.
        val place = row.location?.takeIf { row.tabId == null }?.let { place ->
            val space = app.spaces.firstOrNull { it.id == place.spaceId }?.let { spaceName(it, strings) }.orEmpty()
            listOf(space, place.folder).filter { it.isNotEmpty() }.joinToString(" · ")
        }
        val detail = if (row.tabId == null) place ?: address else strings.t("search.switchToTab", mapOf("address" to address))
        RowWords(row.title.ifEmpty { address }, detail, row.url, saved = place != null)
    }
    is Suggestion.Search -> RowWords(row.query, strings.t("search.withEngine", mapOf("engine" to row.engine.ifEmpty { engine })), row.query)
    is Suggestion.Calc -> RowWords("= ${row.value}", row.expression)
    is Suggestion.Scope -> RowWords(strings.t("search.withEngine", mapOf("engine" to row.scope.name)), displayUrl(row.scope.home))
    is Suggestion.Result -> RowWords(row.title, row.detail.ifEmpty { displayUrl(row.url) })
    is Suggestion.Emoji -> RowWords(row.value, row.name)
    is Suggestion.Create -> RowWords(row.title, row.site)
}

/** A site's own result shows its poster, where it has one. */
@Composable
private fun ResultPicture(app: AppModel, row: Suggestion.Result) {
    val pixels = with(LocalDensity.current) { SearchSheet.rowIcon.roundToPx() }
    val poster = rememberWebImage(app, row.image, pixels)
    if (poster == null) SiteIcon(app, row.url)
    else Image(poster, null, Modifier.size(SearchSheet.rowIcon, 40.dp).clip(RoundedCornerShape(4.dp)), contentScale = ContentScale.Crop)
}

/** The page whose address is being edited, nearest the field, with its link to copy or share. */
@Composable
private fun PageRow(line: SearchLine.Page, browser: BrowserModel, strings: Strings, paint: BarPaint, height: Dp, share: () -> Unit) {
    val tab = line.tab
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (!copied) return@LaunchedEffect
        delay(SAID_MS)
        copied = false
    }
    Row(
        Modifier.fillMaxWidth().markedWhen(true).heightIn(min = height).padding(start = Space.sm, end = Space.xs),
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).testTag(line.id).semantics(mergeDescendants = true) {},
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LineFace(pageTitle(tab.title, tab.url), strings.t("pageRequest.thisPage"), paint.ink, paint.muted) { SiteIcon(browser.app, tab.url) }
        }
        PageButton(
            "search-site-copy", if (copied) BayIcon.TICK else BayIcon.LINK, strings.t(if (copied) "welcome.copied" else "pageMenu.copyLink"), paint.ink, says = copied,
        ) {
            browser.copy(cleanUrl(tab.url))
            copied = true
        }
        PageButton("search-site-share", BayIcon.SHARE, strings.t("pageMenu.share"), paint.ink, onClick = share)
    }
}

/** How long the button says it's done. */
private const val SAID_MS = 1_500L

/** `says`: the label shows beside the icon for a moment, and is read out. */
@Composable
private fun PageButton(id: String, icon: BayIcon, label: String, ink: Color, says: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.testTag(id).pressFeedback(onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                if (says) liveRegion = LiveRegionMode.Polite
            }
            .heightIn(min = BarSize.target).widthIn(min = BarSize.target).padding(horizontal = if (says) Space.sm else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(icon, size = IconSize.row, color = ink)
        if (says) BayText(label, variant = TextVariant.FOOTNOTE, weight = FontWeight.Medium, color = ink, maxLines = 1)
    }
}

/** A line that isn't a suggestion: paste, a command or a space, laid out as the suggestions are. */
@Composable
private fun ActRow(line: SearchLine.Act, paint: BarPaint, marked: Boolean, height: Dp) {
    val danger = Theme.colors.danger
    Row(
        Modifier.fillMaxWidth().testTag(line.id).markedWhen(marked)
            .semantics(mergeDescendants = true) { role = Role.Button }
            .pressFeedback(onClick = line.run)
            .heightIn(min = height).padding(horizontal = Space.sm),
        horizontalArrangement = Arrangement.spacedBy(Space.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LineFace(line.label, line.detail, if (line.destructive) danger else paint.ink, paint.muted, detailLines = 2) {
            BayIconView(line.icon, size = IconSize.row, color = if (line.destructive) danger else paint.muted)
        }
    }
}
