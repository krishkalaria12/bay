package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserTab
import bay.core.PinKind
import bay.core.ReadingPage
import bay.core.ReadingProgress
import bay.design.ActionRow
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.PillButton
import bay.design.Radius
import bay.design.RowDivider
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.pressFeedback
import kotlinx.coroutines.flow.first

/**
 * The top of the tab view, which stays while its cards scroll: the space's name, a search of the tabs and one menu. While
 * cards are picked it counts them, and while something is carried it's where a pin is dropped.
 */
@Composable
internal fun TabHeader(browser: BrowserModel, strings: Strings, drop: TabDrop, feeds: FeedList, onSettings: () -> Unit) {
    val organizer = browser.organizer
    val target = dropTarget(browser, drop)
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Space.gutter).padding(top = Space.sm).heightIn(min = BarSize.target),
        horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically,
    ) {
        when {
            target != null -> DropPlace(strings, drop, target)
            organizer.selecting -> Picked(browser, strings)
            browser.inPrivate -> PrivateTitle(browser, strings, onSettings)
            else -> SpaceTitle(browser, strings, feeds, onSettings)
        }
    }
}

/** Where a carried pin comes loose, or a carried card is pinned while the space has no Pinned section to drop it on. */
private fun dropTarget(browser: BrowserModel, drop: TabDrop): Landing? {
    val card = (drop.source as? Landing.Card)?.let { source -> browser.switcherTabs.firstOrNull { it.id == source.id } }
    return when {
        drop.source is Landing.Pin -> Landing.Unpin
        card?.organizable == true && browser.app.folders.isEmpty() && browser.app.pins.none { it.kind == PinKind.ROW } -> Landing.Pinned
        else -> null
    }
}

@Composable
private fun RowScope.DropPlace(strings: Strings, drop: TabDrop, target: Landing) {
    val unpin = target == Landing.Unpin
    Box(
        Modifier.weight(1f).heightIn(min = BarSize.target).testTag(if (unpin) "tab-pin-unpin" else "tab-pin-drop")
            .landing(drop, target).background(Theme.colors.fill, RoundedCornerShape(Radius.control)),
        contentAlignment = Alignment.Center,
    ) { BayText(strings.t(if (unpin) "tabGroup.unpin" else "tabGroup.drop"), variant = TextVariant.CALLOUT) }
}

@Composable
private fun RowScope.Picked(browser: BrowserModel, strings: Strings) {
    val organizer = browser.organizer
    val pickable = organizer.eligible.map { it.id }
    val all = organizer.picked.orEmpty().containsAll(pickable)
    PillButton(strings.t(if (all) "tabGroup.none" else "tabGroup.all"), Modifier.testTag("tab-selection-all"), compact = true) {
        organizer.begin(if (all) emptyList() else pickable)
    }
    BayText(
        strings.t("tabGroup.selected", mapOf("count" to "${organizer.selection.size}")), Modifier.weight(1f),
        weight = FontWeight.SemiBold, textAlign = TextAlign.End,
    )
}

@Composable
private fun RowScope.SpaceTitle(browser: BrowserModel, strings: Strings, feeds: FeedList, onSettings: () -> Unit) {
    val space = browser.activeSpace ?: return
    val name = spaceName(space, strings)
    val count = browser.shownCards.size
    Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f, fill = false).heightIn(min = BarSize.target).testTag("tab-switcher-icon")
                .semantics { contentDescription = strings.t("space.edit.title", mapOf("name" to name)) }
                .pressFeedback { browser.panel = Panel.SPACE_EDIT },
            horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically,
        ) {
            SpaceGlyph(space, name, 30.dp)
            BayText(name, Modifier.testTag("tab-switcher-space").semantics { heading() }, variant = TextVariant.TITLE, maxLines = 1)
        }
        if (count > 0) TabCount(strings, count)
    }
    HeaderButton("tab-view-search", strings.t("search.searchTabs"), BayIcon.SEARCH) { browser.search(inNewTab = true, draft = "@tabs ") }
    SpaceMenu(browser, strings, name, feeds, onSettings)
}

/** Private has no name to edit and no space's choices. Locked, it says nothing of what is open. */
@Composable
private fun RowScope.PrivateTitle(browser: BrowserModel, strings: Strings, onSettings: () -> Unit) {
    val count = browser.privateCount
    var open by remember { mutableStateOf(false) }
    fun choose(choice: () -> Unit) {
        open = false
        choice()
    }
    Row(
        Modifier.weight(1f).heightIn(min = BarSize.target), horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.PRIVATE, size = IconSize.control)
        BayText(strings.t("tabs.private"), Modifier.testTag("tab-switcher-private").semantics { heading() }, variant = TextVariant.TITLE, maxLines = 1)
        if (count > 0) TabCount(strings, count)
    }
    if (!browser.locked) HeaderButton("tab-view-search", strings.t("search.searchTabs"), BayIcon.SEARCH) {
        browser.search(inNewTab = true, privately = true, draft = "@tabs ")
    }
    Box {
        HeaderButton("tab-view-menu", strings.t("tabs.spaceMenu", mapOf("space" to strings.t("tabs.private"))), BayIcon.MORE) { open = true }
        if (open) HoldMenu(width = 280.dp, onDismiss = { open = false }) {
            ActionRow(strings.t("tabs.select"), "tab-select", icon = BayIcon.CHECK, enabled = count > 0) { choose { browser.organizer.begin() } }
            ActionRow(strings.t("private.closeAll"), "private-close-all", icon = BayIcon.CLOSE, destructive = true, enabled = count > 0) {
                choose { browser.closePrivateCards(browser.app.tabs.map { it.id }) }
            }
            RowDivider()
            ActionRow(strings.t("bar.settings"), "tab-switcher-settings", icon = BayIcon.SETTINGS) { choose(onSettings) }
        }
    }
}

@Composable
private fun TabCount(strings: Strings, count: Int) = BayText(
    if (count == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to "$count")),
    Modifier.testTag("tab-switcher-count"), variant = TextVariant.FOOTNOTE, color = Theme.colors.overWallpaper, maxLines = 1,
)

@Composable
private fun HeaderButton(id: String, label: String, icon: BayIcon, onClick: () -> Unit) {
    Box(
        Modifier.size(BarSize.target).testTag(id).pressFeedback(onClick = onClick).clearAndSetSemantics { contentDescription = label; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(40.dp).background(Theme.colors.fill, CircleShape), contentAlignment = Alignment.Center) {
            BayIconView(icon, size = IconSize.row, color = Theme.colors.muted)
        }
    }
}

private enum class SpaceMenuPage { SPACE, READING }

/** Everything else there is to do in the tab view, in one menu. */
@Composable
private fun SpaceMenu(browser: BrowserModel, strings: Strings, name: String, feeds: FeedList, onSettings: () -> Unit) {
    var page by remember { mutableStateOf<SpaceMenuPage?>(null) }
    Box {
        HeaderButton("tab-view-menu", strings.t("tabs.spaceMenu", mapOf("space" to name)), BayIcon.MORE) { page = SpaceMenuPage.SPACE }
        if (page != null) HoldMenu(width = 280.dp, onDismiss = { page = null }) {
            val done = { page = null }
            when (page) {
                SpaceMenuPage.READING -> {
                    ActionRow(strings.t("reading.options"), "reading-options-back", icon = BayIcon.BACK) { page = SpaceMenuPage.SPACE }
                    RowDivider()
                    ReadingChoices(browser, strings, done)
                }
                else -> SpaceChoices(browser, strings, feeds, onReading = { page = SpaceMenuPage.READING }, onSettings) { choice ->
                    done()
                    choice()
                }
            }
        }
    }
}

/** The menu's choices about the space and its tabs. `choose` closes the menu first. */
@Composable
private fun SpaceChoices(
    browser: BrowserModel, strings: Strings, feeds: FeedList, onReading: () -> Unit, onSettings: () -> Unit, choose: (() -> Unit) -> Unit,
) {
    ActionRow(strings.t("spaces.overview"), "space-overview-open", icon = BayIcon.UNFOLD) { choose(browser::showSpaceOverview) }
    ActionRow(strings.t("tabsMenu.newSpace"), "bar-new-space", icon = BayIcon.ADD) { choose(browser::newSpace) }
    ActionRow(strings.t("tabs.editSpace"), "space-edit-open", icon = BayIcon.EDIT) { choose { browser.panel = Panel.SPACE_EDIT } }
    RowDivider()
    val organizer = browser.organizer
    ActionRow(strings.t("tabs.select"), "tab-select", icon = BayIcon.CHECK, enabled = organizer.eligible.isNotEmpty()) { choose { organizer.begin() } }
    ActionRow(strings.t("tabs.archiveAllTabs"), "tab-switcher-archive-all", icon = BayIcon.ARCHIVE, enabled = browser.canArchiveAll) { choose(browser::archiveAll) }
    ActionRow(strings.t("tabs.archiveAndClosed"), "bar-archive", icon = BayIcon.HISTORY) { choose { browser.openLibrary(LibraryPart.ARCHIVE) } }
    RowDivider()
    ActionRow(strings.t("reading.options"), "reading-options", icon = BayIcon.READER, chevron = true, onClick = onReading)
    ActionRow(strings.t("feeds.title"), "feeds-add", icon = BayIcon.FOLDER) { choose { feeds.adding = true } }
    ActionRow(strings.t("bar.settings"), "tab-switcher-settings", icon = BayIcon.SETTINGS) { choose(onSettings) }
}

internal fun continueReadingTabs(tabs: List<BrowserTab>, reading: ReadingProgress): List<Pair<BrowserTab, Int>> {
    val pages = tabs.map { ReadingPage(it.id, it.url, it.private) }
    return reading.percents(pages, unfinishedOnly = true)
        .mapIndexedNotNull { index, percent -> if (percent > 0) tabs[index] to percent else null }
        .sortedByDescending { (tab, _) -> tab.lastVisit }
        .take(3)
}

/** Pages left part of the way through, and whether Bay keeps how far. */
@Composable
private fun ReadingChoices(browser: BrowserModel, strings: Strings, onDone: () -> Unit) {
    val unfinished = continueReadingTabs(browser.app.tabs, browser.app.reading)
    if (unfinished.isNotEmpty()) {
        BayText(strings.t("reading.continue"), Modifier.padding(horizontal = Space.lg, vertical = Space.sm),
            variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
        unfinished.forEach { (tab, percent) ->
            ActionRow(
                tab.title.ifEmpty { displayUrl(tab.url) }, "reading-continue-${tab.id}",
                detail = strings.t("reading.percent", mapOf("percent" to "$percent")),
            ) {
                onDone()
                browser.continueReading(tab)
            }
        }
    }
    val enabled = browser.app.reading.enabled()
    ActionRow(strings.t("reading.progress"), "reading-progress", toggle = enabled) {
        onDone()
        browser.setReadingEnabled(!enabled)
    }
}
