package bay.app.browser

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import bay.app.Strings
import bay.core.DayGroupId
import bay.core.pageTitle
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.IconSize
import bay.design.Motion
import bay.design.PillButton
import bay.design.Space
import bay.design.Theme
import bay.engine.Engine

/** How close to the end of what's been read a long list gets before it reads on. */
private const val READ_AHEAD = 40

/** Rows under the headings of their days, which stay in view at the top. */
private fun <T> LazyListScope.days(groups: List<Pair<DayGroupId, List<T>>>, strings: Strings, key: (T) -> String, row: @Composable (T, Modifier) -> Unit) {
    groups.forEach { (day, entries) ->
        stickyHeader("day-${day.name}") { DayHeading(day, strings) }
        items(entries, key) { entry ->
            // One leaves in place and the rest close up behind it.
            row(entry, Modifier.animateItem(fadeInSpec = Motion.tint(), placementSpec = Motion.settle.spec(), fadeOutSpec = Motion.exit()))
        }
    }
}

/** The space's history by day, as far back as it's scrolled. */
@Composable
internal fun HistoryList(browser: BrowserModel, strings: Strings, list: LibraryList) {
    val app = browser.app
    val space = app.activeSpaceId
    val needle = browser.library.query.trim()
    val entries = remember(app.revision, space, needle, list.shown) { app.store.history(space, needle, 0u, list.shown.toUInt()) }
    val groups = remember(entries) { dayGroups(entries) { it.lastVisit } }
    LaunchedEffect(list, entries.size) {
        if (entries.size < list.shown) return@LaunchedEffect
        snapshotFlow { list.scroll.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }.collect {
            if (it > entries.size - READ_AHEAD) list.shown = entries.size + LibraryList.PAGE
        }
    }
    LazyColumn(Modifier.fillMaxSize().testTag("history-screen"), list.scroll, PaddingValues(bottom = Space.lg)) {
        if (entries.isEmpty()) item("empty") {
            if (needle.isEmpty()) EmptyNote(BayIcon.HISTORY, strings.t("history.empty"), strings.t("history.emptyDetail"), "history-empty")
            else NoMatches(strings.t("history.noMatches", mapOf("query" to needle)), "history-no-matches")
        }
        days(groups, strings, { it.url }) { entry, modifier ->
            val title = pageTitle(entry.title, entry.url)
            LibraryRow(
                browser.library, strings, entry.url, title,
                RowTouch("history-open-${entry.url}", strings.t("history.openLabel", mapOf("title" to title)), "${siteName(entry.url)} · ${clockTime(entry.lastVisit, strings.locale)}") {
                    browser.closeDrawer()
                    browser.openListed(entry.url)
                },
                RowRemoval(strings.t("history.removeLabel", mapOf("title" to title))) { browser.removeListed(LibraryPart.HISTORY, listOf(entry.url)) },
                modifier, leading = { SiteIcon(app, entry.url) },
            )
        }
    }
}

/** The space's archived tabs by day: a tap brings one back. */
@Composable
internal fun ArchiveList(browser: BrowserModel, strings: Strings, list: LibraryList) {
    val app = browser.app
    val space = app.activeSpaceId
    val needle = browser.library.query.trim()
    val items = remember(app.revision, space, needle) { browser.archiveShown() }
    val groups = remember(items) { dayGroups(items) { it.closedAt } }
    LazyColumn(Modifier.fillMaxSize().testTag("archive-screen"), list.scroll, PaddingValues(bottom = Space.lg)) {
        if (items.isEmpty()) item("empty") {
            if (needle.isEmpty()) EmptyNote(BayIcon.ARCHIVE, strings.t("archive.empty"), strings.t("archive.emptyDetail"), "archive-empty")
            else NoMatches(strings.t("archive.noMatches", mapOf("query" to needle)), "archive-no-matches")
        }
        days(groups, strings, { it.tab.id }) { item, modifier ->
            val title = pageTitle(item.tab.title, item.tab.url)
            LibraryRow(
                browser.library, strings, item.tab.id, title,
                RowTouch("archive-restore-${item.tab.id}", strings.t("history.openLabel", mapOf("title" to title)), "${siteName(item.tab.url)} · ${clockTime(item.closedAt, strings.locale)}") {
                    browser.closeDrawer()
                    browser.restoreArchived(item.tab.id)
                },
                RowRemoval(strings.t("archive.removeLabel", mapOf("title" to title))) { browser.removeListed(LibraryPart.ARCHIVE, listOf(item.tab.id)) },
                modifier, leading = { SiteIcon(app, item.tab.url) },
            )
        }
    }
}

/** Nothing more will come of it, so it can be taken off the list. */
internal val DownloadItem.ended: Boolean get() = state != DownloadState.DOWNLOADING

/** Downloads by day: a tap opens a finished one. Taking one off the list leaves its file. */
@Composable
internal fun DownloadList(browser: BrowserModel, strings: Strings, list: LibraryList) {
    val needle = browser.library.query.trim()
    val items = browser.downloadsShown()
    val groups = remember(items) { dayGroups(items) { it.startedAt } }
    val focus = browser.library.download
    LaunchedEffect(focus) {
        // Each day before it adds its heading.
        val at = groups.fold(0 to false) { (index, found), (_, entries) ->
            val place = entries.indexOfFirst { it.id == focus }
            when {
                found -> index to true
                place >= 0 -> index + 1 + place to true
                else -> index + 1 + entries.size to false
            }
        }
        if (focus != null && at.second) list.scroll.scrollToItem((at.first - 1).coerceAtLeast(0))
    }
    LazyColumn(Modifier.fillMaxSize().testTag("downloads-panel"), list.scroll, PaddingValues(bottom = Space.lg)) {
        if (items.isEmpty()) item("empty") {
            if (needle.isEmpty()) EmptyNote(BayIcon.DOWNLOAD, strings.t("downloads.empty"), null, "downloads-empty")
            else NoMatches(strings.t("history.noMatches", mapOf("query" to needle)), "downloads-no-matches")
        }
        days(groups, strings, { it.id }) { item, modifier -> DownloadRow(browser, strings, item, items.indexOf(item), modifier) }
    }
}

@Composable
private fun DownloadRow(browser: BrowserModel, strings: Strings, item: DownloadItem, index: Int, modifier: Modifier) {
    val status = downloadStatus(item, strings)
    val finished = item.state == DownloadState.FINISHED
    val lit = browser.library.download == item.id
    LibraryRow(
        browser.library, strings, item.id, item.filename,
        RowTouch(
            "download-$index",
            if (lit && !item.ended) strings.t("downloads.inProgress", mapOf("filename" to item.filename)) else "${item.filename}, $status",
            status, enabled = finished,
        ) { browser.openDownload(item) },
        if (item.ended) RowRemoval(strings.t("downloads.removeLabel", mapOf("filename" to item.filename))) {
            browser.removeListed(LibraryPart.DOWNLOADS, listOf(item.id))
        } else null,
        modifier, detailID = "download-$index-status", lit = lit,
        leading = {
            Box(Modifier.size(LEADING), contentAlignment = Alignment.Center) {
                val icon = when (item.state) {
                    DownloadState.DOWNLOADING -> BayIcon.DOWNLOAD
                    DownloadState.FINISHED -> BayIcon.FILE
                    DownloadState.CANCELLED, DownloadState.FAILED -> BayIcon.ERROR
                }
                BayIconView(icon, size = IconSize.control, color = if (item.state == DownloadState.FAILED) Theme.colors.danger else Theme.colors.muted)
            }
        },
        below = if (item.ended) null else ({ DownloadProgress(item, Modifier.padding(top = Space.sm)) }),
        trailing = if (item.ended) null else ({
            val label = strings.t("downloads.cancelLabel", mapOf("filename" to item.filename))
            PillButton(strings.t("downloads.cancel"), Modifier.padding(horizontal = Space.sm).testTag("download-$index-cancel").semantics { contentDescription = label }, compact = true) {
                Engine.cancelDownload(item.id)
            }
        }),
    )
}
