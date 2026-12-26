package bay.app.browser

import android.content.Intent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import bay.app.AppModel
import bay.core.Action
import bay.core.BayCommand
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.ChosenExport
import bay.core.ImportChoice
import bay.core.ImportCounts
import bay.core.ImportedTab
import bay.core.TabClose
import bay.core.TipId
import bay.core.bayCommand
import bay.core.cleanUrl
import bay.core.incomingLink
import bay.engine.PageScript
import bay.engine.runScript
import java.util.UUID
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/** Counts what's done with the bar, never from a private tab. */
internal fun BrowserModel.countBar(action: BrowserAction, privately: Boolean = inPrivate) {
    if (!privately) app.telemetry.browserAction(action, AppModel.now())
}

internal fun BrowserModel.tapTabs() {
    countBar(BrowserAction.TABS_TAP)
    showTabs()
}

/** The bar was dragged up into the tab view. */
internal fun BrowserModel.lifted() {
    app.dispatch(Action.TipSeen(TipId.BAR))
    countBar(BrowserAction.TABS_LIFT)
}

private val BrowserModel.lastClosed get() = closed?.takeIf { it.spaceId == app.activeSpaceId }

private val BrowserModel.lastArchived: String?
    get() = app.store.archive(app.activeSpaceId).maxByOrNull { it.closedAt }?.tab?.id

internal val BrowserModel.canReopen: Boolean get() = lastClosed != null || lastArchived != null

/** Shows the space's tab closed last again: one just closed goes back to its place, an older one is in the archive. */
internal fun BrowserModel.reopenClosed() {
    val last = lastClosed ?: return lastArchived?.let(::restoreArchived) ?: Unit
    undoClose(last.close)
    last.ids.firstOrNull { id -> app.allTabs.any { it.id == id } }?.let(::activate)
}

private fun BrowserModel.undoClose(close: TabClose) {
    if (closed?.close === close) closed = null
    app.undoClose(close)
    refreshMounted()
}

/**
 * Answers a link from another app or a `bay://` command from a shortcut or the widget (B9, B15), over whatever is
 * up: a page opens in the blank tab showing or a new one; a command opens a fresh tab, a private one, or the search
 * card over the tab showing. False, and nothing changes, for anything else.
 */
internal fun BrowserModel.openIncoming(value: String): Boolean {
    val command = bayCommand(value)
    // The page a link opens; a command opens none.
    val url = if (command == null) incomingLink(value) ?: return false else ""
    shelveRequest()
    panel = null
    link = null
    overlay = Overlay.NONE
    when (command) {
        BayCommand.SEARCH, BayCommand.VOICE -> {
            // The widget's search is a new search, so it doesn't take the page over: a new tab, as from the bar. Nor
            // is it ever a private one, whichever side Bay was left on.
            search(inNewTab = hasPage || inPrivate, listening = command == BayCommand.VOICE)
        }
        BayCommand.NEW_TAB, BayCommand.PRIVATE_TAB -> openTab("", privately = command == BayCommand.PRIVATE_TAB)
        null -> {
            // External URLs have no private opener. Never reuse a private blank tab.
            openPageLink(url, activeTab?.takeUnless { it.private }, reuseBlank = true)
        }
    }
    return true
}

internal fun BrowserModel.activate(id: String) {
    if (id != app.activeTabId) leaveCurrentTab()
    app.dispatch(Action.ActivateTab(id, AppModel.now()))
    didSelectTab()
}

/** The hold snapshots these IDs once. Reading the list never creates an engine view. */
internal val BrowserModel.recentChoices: List<BrowserTab>
    get() {
        val active = activeTab ?: return emptyList()
        if (tabChoicesLocked) return emptyList()
        return app.tabs.filter { it.id != active.id && it.private == active.private && it.url.isNotEmpty() }
            .sortedByDescending { it.lastVisit }
    }

internal fun BrowserModel.pickRecent(id: String) {
    val tab = recentChoices.firstOrNull { it.id == id } ?: return
    if (overlay == Overlay.NONE) capture(app.activeTabId)
    if (tab.snapshot != null) tabSwipe.cover(tab)
    activate(id)
    if (activeTab?.private == false) {
        app.telemetry.browserAction(bay.core.BrowserAction.RECENT_TAB_PICKED, AppModel.now())
    }
}

internal fun BrowserModel.jumpTab(forward: Boolean) {
    if (tabChoicesLocked || !app.store.canJumpTab(forward)) return
    if (overlay == Overlay.NONE) capture(app.activeTabId)
    leaveCurrentTab()
    if (!app.jumpTab(forward)) return
    activeTab?.takeIf { it.snapshot != null }?.let { tabSwipe.cover(it) }
    didSelectTab()
    if (activeTab?.private == false) {
        app.telemetry.browserAction(bay.core.BrowserAction.TAB_JUMP, AppModel.now())
    }
}

internal fun BrowserModel.leaveCurrentTab() {
    endFind()
    readerTab = null
    if (picking != null) endPicking()
}

internal fun BrowserModel.didSelectTab() {
    overlay = Overlay.NONE
    showBar()
    refreshMounted()
}

/** A peer can leave while its choices are expanded. Recheck the active space before opening. */
internal fun BrowserModel.openSyncedTab(match: bay.core.SyncedTabMatch, source: bay.core.SyncedTabSource, resume: Boolean = false) {
    val current = app.syncedTabMatches(match.url).firstOrNull { it.url == match.url }
        ?.sources?.firstOrNull { it.deviceId == source.deviceId } ?: return
    val blank = activeTab?.takeIf { !it.private && it.url.isEmpty() }?.id
    val tab = BrowserModel.blankTab(app.activeSpaceId, match.url)
    leaveCurrentTab()
    if (!app.dispatch(Action.NewTab(tab, false))) return
    if (resume) app.reading.resumeSynced(tab.spaceId, tab.id, tab.url, tab.private, current.percent)
    blank?.let(::close)
    didSelectTab()
    app.telemetry.browserAction(bay.core.BrowserAction.REMOTE_TAB_OPENED, AppModel.now())
}

/** New links only. Restores, duplicates, same-tab loads and live preview promotions retain their own session. */
internal fun BrowserModel.openPageLink(
    url: String, opener: BrowserTab?, route: Boolean = true, destination: String? = null,
    background: Boolean = false, reuseBlank: Boolean = false,
) {
    val privately = opener?.private == true
    // A private page's links stay in Private, which is no space.
    val source = opener?.spaceId ?: app.activeSpaceId
    val rule = if (route && !privately) app.store.spaceRoute(url, false)?.spaceId else null
    val target = if (privately) source else destination ?: rule ?: source
    if (!privately && app.spaces.none { it.id == target }) return
    if (reuseBlank && opener != null && opener.url.isEmpty() && opener.spaceId == target && !background) {
        navigate(opener.id, url)
        return
    }
    val tab = BrowserModel.blankTab(target, url, privately)
    if (!background) leaveCurrentTab()
    if (!app.dispatch(Action.NewTab(tab, background))) return
    if (background) lifecycle.request(tab.id)
    if (background) refreshMounted() else didSelectTab()
    if (!privately && target != source) app.telemetry.browserAction(BrowserAction.SPACE_ROUTE, AppModel.now())
}

internal fun BrowserModel.openTab(url: String, privately: Boolean = false, background: Boolean = false) {
    val tab = BrowserModel.blankTab(app.activeSpaceId, url, privately)
    if (!app.dispatch(Action.NewTab(tab, background))) return
    if (background) lifecycle.request(tab.id)
    refreshMounted()
}

/** Closes a tab into the archive (private tabs are simply gone). A space left without tabs gets a blank one. */
internal fun BrowserModel.close(id: String) {
    val spaceId = app.allTabs.firstOrNull { it.id == id && !it.private }?.spaceId ?: app.activeSpaceId
    app.dispatch(Action.CloseTab(id, AppModel.now(), BrowserModel.blankTab(spaceId)))
    visited.remove(id)
    refreshMounted()
}

/** A swipe back past the tab's first page archives it (a private tab is gone); one forward right after brings it back. */
internal fun BrowserModel.swipedPast(back: Boolean) {
    val tab = activeTab ?: return
    if (back) {
        if (tab.private) discard(tab.id) else archive(tab.id)
        swipedAway = toast?.id
    } else {
        toast?.takeIf { it.id == swipedAway }?.let {
            dismissToast()
            it.action?.invoke()
        }
    }
}

internal fun BrowserModel.archive(id: String) = closeCards(listOf(id), archive = true, text = strings.t("toast.tabArchived"))

internal fun BrowserModel.discard(id: String) = closeCards(listOf(id), archive = false, text = strings.t("toast.tabClosed"))

private fun BrowserModel.closeCards(ids: List<String>, archive: Boolean, text: String) {
    if (app.allTabs.any { it.private && it.id in ids }) {
        closePrivate(ids)
        return
    }
    val kept = app.allTabs.filter { it.id in ids && it.url.isNotEmpty() }.map { it.id }
    val close = app.closeTabs(ids, BrowserModel.blankTab(app.activeSpaceId), archive)
    if (close != null) closed = if (kept.isEmpty()) null else BrowserModel.Closed(close, kept, app.activeSpaceId)
    ids.forEach { visited.remove(it) }
    refreshMounted()
    if (close != null) showToast(text, strings.t("toast.undo")) {
        if (kept.isNotEmpty()) app.telemetry.browserAction(BrowserAction.CARD_UNDO, AppModel.now())
        undoClose(close)
    }
}

/**
 * Closes private tabs and says how many. They are simply gone, so there is nothing to undo; with the last of them
 * Private closes too, onto the space it was opened over.
 */
internal fun BrowserModel.closePrivate(ids: List<String>): Int {
    val count = app.closePrivateTabs(ids)
    ids.forEach { visited.remove(it) }
    refreshMounted()
    if (!inPrivate) coverPage()
    return count
}

internal fun BrowserModel.editTabs(action: Action, message: String): Boolean {
    val edit = app.editTabs(action) ?: return false
    show(ToastMessage(System.nanoTime(), message, strings.t("toast.undo"), action = {
        app.undoTabEdit(edit)
        refreshMounted()
    }, editor = panel))
    return true
}

internal fun BrowserModel.reorderTab(id: String, beside: String, after: Boolean) {
    editTabs(Action.ReorderTab(id, beside, after), strings.t("toast.tabMoved"))
}

/** A swipe along the bar carried the page off to the tab beside it. */
internal fun BrowserModel.swipedTo(id: String) {
    app.dispatch(Action.TipSeen(TipId.BAR))
    // Left before its page drew, a tab keeps the picture it had.
    if (tabSwipe.cover?.id != app.activeTabId) capture(app.activeTabId)
    activate(id)
}

/** A card picked in the switcher grows into its page (`TabZoom`). */
internal fun BrowserModel.pick(tab: BrowserTab, frame: androidx.compose.ui.geometry.Rect) {
    if (zoom != null || zoomLoading != null) return
    if (lift.moving) {
        if (tab.id == lift.tab?.id) return lift.close()
        lift.reset()
    }
    zoomLoading = scope.launch {
        // At the page's size, read before it grows, so it never starts as a plain tile.
        preloadFileImage(tab.snapshot, BrowserModel.TAB_PICTURE_WIDTH)
        zoom = Zoom(tab, frame)
        zoomLoading = null
    }
}

internal fun BrowserModel.zoomFinished() {
    val current = zoom ?: return
    zoom = null
    activate(current.tab.id)
    if (current.tab.url.isNotEmpty()) tabSwipe.cover(current.tab)
}

/** The space's tabs the switcher's grid shows: a tab showing a pinned page is reached by its pin instead. */
internal val BrowserModel.switcherTabs: List<BrowserTab>
    get() {
        val pinned = app.pinTabs.values.toHashSet()
        return app.tabs.filterNot { it.id in pinned }
    }

/**
 * What the bar's Tabs button shows, front first: the two tabs used last before the one showing, or the one showing
 * when it's the only one.
 */
internal val BrowserModel.recentTabs: List<BrowserTab>
    get() = recentChoices.take(2)
        .ifEmpty { listOfNotNull(activeTab) }

internal fun BrowserModel.showTabs() {
    if (overlay == Overlay.NONE) lift.open()
}

internal val BrowserModel.canArchiveAll: Boolean get() = app.spacePages(app.activeSpaceId).isNotEmpty()

/** Archives every page of the space at once, those opened from its pins too; the pins stay. Undo brings all back. */
internal fun BrowserModel.archiveAll() {
    val space = app.activeSpaceId
    val kept = app.spacePages(space).map { it.id }
    val close = app.archiveSpace(space) ?: return
    closed = BrowserModel.Closed(close, kept, space)
    kept.forEach { visited.remove(it) }
    refreshMounted()
    showToast(archivedText(kept.size), strings.t("toast.undo")) { undoClose(close) }
}

internal fun BrowserModel.archiveCards(tabs: List<BrowserTab>) {
    val count = tabs.count { it.url.isNotEmpty() && !it.private }
    closeCards(tabs.map { it.id }, archive = true, text = archivedText(count))
}

private fun BrowserModel.archivedText(count: Int) = if (count == 1) strings.t("toast.oneTabArchived") else strings.t("toast.tabsArchived", mapOf("count" to "$count"))

/** A private tab belongs to no space, so it can't be moved to one. */
internal fun BrowserModel.moveTab(tab: BrowserTab, spaceId: String) {
    if (tab.private || tab.spaceId == spaceId) return
    val space = app.spaces.firstOrNull { it.id == spaceId } ?: return
    if (tab.url.isNotEmpty()) {
        android.app.AlertDialog.Builder(context)
            .setTitle(strings.t("tabs.moveToSpace", mapOf("name" to spaceName(space, strings))))
            .setMessage(strings.t("spaces.moveWarning", mapOf("name" to spaceName(space, strings))))
            .setNegativeButton(strings.t("tabs.cancel"), null)
            .setPositiveButton(strings.t("drawer.move")) { _, _ ->
                if (app.tabs.any { it.id == tab.id && it.spaceId == tab.spaceId }) moveConfirmed(tab, space)
            }.show()
    } else moveConfirmed(tab, space)
}

private fun BrowserModel.moveConfirmed(tab: BrowserTab, space: BrowserSpace) {
    if (space.id == app.activeSpaceId || app.spaces.none { it.id == space.id }) return
    editTabs(Action.MoveTabs(listOf(tab.id), space.id), strings.t("tabs.movedTo", mapOf("space" to spaceName(space, strings))))
    refreshMounted()
}

/** The space in the bar under [point], a dragged card's place in the window; answers whether that changed. */
internal fun BrowserModel.cardDragged(point: androidx.compose.ui.geometry.Offset?): Boolean {
    cardDragPoint = point
    val over = point?.let { at ->
        spaceDropFrames.entries.filter { !it.value.isEmpty && it.value.inflate(16f).contains(at) }
            .minByOrNull { (it.value.center - at).getDistanceSquared() }?.key
    }
    if (over == cardDropSpace) return false
    cardDropSpace = over
    return over != null
}

/** A copy of a tab beside it, in the background. */
internal fun BrowserModel.duplicate(tab: BrowserTab) {
    if (tab.url.isNotEmpty()) openTab(tab.url, tab.private, background = true)
}

internal fun BrowserModel.shareCards(ids: List<String>) {
    val urls = app.store.shareTabUrls(ids)
    if (urls.isEmpty()) return
    val send = Intent(Intent.ACTION_SEND).setType("text/plain")
        .putExtra(Intent.EXTRA_TEXT, urls.joinToString("\n") { cleanUrl(it) })
    context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

internal fun BrowserModel.restore(id: String) {
    app.dispatch(Action.RestoreTab(id, UUID.randomUUID().toString(), AppModel.now()))
    refreshMounted()
}

/** Opens a page from history or bookmarks: a page on screen stays, and the listed one opens beside it. */
internal fun BrowserModel.openListed(url: String) {
    panel = null
    overlay = Overlay.NONE
    val tab = activeTab
    if (hasPage || tab == null) openTab(url) else navigate(tab.id, url)
}

/** Brings an archived tab back and shows it. */
internal fun BrowserModel.restoreArchived(id: String) {
    panel = null
    overlay = Overlay.NONE
    restore(id)
}

/** Opens pasted links as background tabs, or files them in the archive, and says how many came in. */
internal fun BrowserModel.importLinks(tabs: List<ImportedTab>, archive: Boolean) {
    val existing = app.tabSpaces
    val count = app.importTabs(tabs, archive)
    if (!archive && count > 0) {
        app.tabs.filterNot { it.id in existing }.forEach { lifecycle.request(it.id) }
        refreshMounted()
    }
    panel = null
    if (count == 0) {
        showToast(strings.t("toast.linksAlreadyHere"))
        return
    }
    val key = if (archive) (if (count == 1) "toast.archivedTab" else "toast.archivedTabs") else if (count == 1) "toast.openedTab" else "toast.openedTabs"
    showToast(strings.t(key, mapOf("count" to "$count")))
}

/** Adds the chosen parts of an export to the space showing; its bookmarks go in a folder named for the browser. */
internal fun BrowserModel.importExport(chosen: ChosenExport, choice: ImportChoice, folderName: String): ImportCounts =
    app.store.importExport(chosen.contents, choice, folderName, AppModel.now())

internal fun BrowserModel.readingPercent(tab: BrowserTab, unfinishedOnly: Boolean = false): Int =
    app.reading.percent(tab.id, tab.url, tab.private, unfinishedOnly)

internal fun BrowserModel.setReadingEnabled(enabled: Boolean) {
    app.reading.setEnabled(enabled)
    app.allTabs.filter { it.id in views }.forEach(::observeReading)
    readingRevision++
}

internal fun BrowserModel.observeReading(tab: BrowserTab) {
    val view = views[tab.id] ?: return
    val options = app.reading.options(tab.id, tab.url, tab.private) ?: return
    val args = mapOf("options" to options, "nativeIndex" to view.historyIndex)
    scope.launch { runCatching { view.runScript(PageScript.WATCH_READING, args) } }
}

internal fun BrowserModel.continueReading(tab: BrowserTab) {
    if (tab.private || inPrivate || readingPercent(tab, unfinishedOnly = true) == 0) return
    app.telemetry.browserAction(BrowserAction.READING_RESUMED, AppModel.now())
    activate(tab.id)
}
