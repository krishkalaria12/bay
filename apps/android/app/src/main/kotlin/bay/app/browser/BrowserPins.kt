package bay.app.browser

import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.BrowserFolder
import bay.core.BrowserTab
import bay.core.PinKind
import bay.core.PinnedSite
import java.util.UUID
import kotlinx.coroutines.cancel

/** Takes a pin away, with a toast to put it back where it was. */
internal fun BrowserModel.unpin(site: PinnedSite): Boolean =
    editTabs(Action.RemovePin(site.id), strings.t("toast.unpinned"))

/** A pinned folder in the space showing, named [name]; answers its id. */
internal fun BrowserModel.newFolder(name: String): String {
    val folder = BrowserFolder(UUID.randomUUID().toString(), app.activeSpaceId, name)
    app.dispatch(Action.NewFolder(folder))
    return folder.id
}

internal fun BrowserModel.renameFolder(id: String, name: String) = app.dispatch(Action.RenameFolder(id, name))

/** Deletes a pinned folder; its pinned rows stay pinned, loose in the space. */
internal fun BrowserModel.deleteFolder(id: String) = app.dispatch(Action.DeleteFolder(id))

/** Puts a pinned folder before the folder [beside], or after it when [after]. */
internal fun BrowserModel.moveFolder(id: String, beside: String, after: Boolean) = editTabs(Action.MoveFolder(id, beside, after), strings.t("toast.folderMoved"))

/**
 * Makes a pin an Essential or a pinned row, in [folderId] or loose, and beside the pin [beside] when it was dropped
 * on one (after it when [after]).
 */
internal fun BrowserModel.movePin(site: PinnedSite, kind: PinKind, folderId: String?, beside: String? = null, after: Boolean = false) =
    editTabs(Action.MovePin(site.id, kind, folderId, beside, after), strings.t("toast.pinMoved"))

/** Private tabs have lifecycle controls but no persistent pin or organizational actions. */
internal fun BrowserModel.showPinMenu(tab: BrowserTab) {
    if (tab.url.isEmpty() || (tab.private && locked)) return
    pinTab = tab
    panel = Panel.PIN
}

/**
 * Sets how a tab's page is pinned from its sheet, which stays open: null unpins it (with Undo), and a pin already
 * there moves rather than toggling off.
 */
internal fun BrowserModel.setPin(tab: BrowserTab, kind: PinKind?, folderId: String?) {
    val current = pinFor(tab)
    when {
        kind == null -> current?.let(::unpin)
        current == null -> editTabs(Action.PinTabs(listOf(tab.id), listOf(UUID.randomUUID().toString()), kind, folderId, null, false), strings.t("toast.pinned"))
        current.kind != kind || current.folderId != folderId -> movePin(current, kind, folderId)
    }
}

internal val BrowserModel.canReturnToFolder: Boolean
    get() = folderOrigin?.let { it.tab == app.activeTabId && (it.url == activeUrl || !activeNavigation.canGoBack) } == true

internal fun BrowserModel.openPreviewItem(item: bay.core.FolderPreviewItem, bookmarks: Boolean) {
    closeDrawer()
    val id = item.tabId
    val pin = if (bookmarks) null else app.pins.firstOrNull { it.url == item.url }
    if (pin != null) {
        openPin(pin)
    } else if (id != null && app.tabs.any { it.id == id && !it.private && it.url == item.url }) {
        activate(id)
    } else {
        overlay = Overlay.NONE
        openTab(item.url)
    }
    folderOrigin = BrowserModel.FolderOrigin(app.activeTabId, activeTab?.url ?: item.url, bookmarks)
}

internal fun BrowserModel.forgetFolderOrigin() {
    if (folderOrigin?.tab != app.activeTabId || drawerOpen || overlay == Overlay.TABS) folderOrigin = null
}

/** Resume the page belonging to the pin, even after it has navigated away from its saved address. */
internal fun BrowserModel.pinFor(tab: BrowserTab): PinnedSite? =
    if (tab.private) null else app.pins.firstOrNull { app.pinTabs[it.id] == tab.id }

internal fun BrowserModel.awayFromHome(site: PinnedSite) =
    app.tabs.any { it.id == app.pinTabs[site.id] && !it.private && it.url != site.url }

internal fun BrowserModel.openPin(site: PinnedSite) {
    if (site.spaceId != app.activeSpaceId || site !in app.pins) return
    val id = app.pinTabs[site.id]
    val blank = activeTab?.takeIf { !it.private && it.url.isEmpty() && overlay == Overlay.NONE }?.id
    if (id != null && app.tabs.any { it.id == id && !it.private }) {
        activate(id)
        if (blank != null && blank != id) close(blank)
        return
    }
    if (blank != null) {
        navigate(blank, site.url)
        app.dispatch(Action.BindPin(site.id, blank))
        return
    }
    val tab = BrowserModel.blankTab(site.spaceId, site.url)
    if (app.dispatch(Action.NewTab(tab, false))) {
        app.dispatch(Action.BindPin(site.id, tab.id))
        didSelectTab()
    }
}

internal fun BrowserModel.returnPinHome(site: PinnedSite) {
    val id = app.pinTabs[site.id] ?: return
    if (!awayFromHome(site)) return
    android.app.AlertDialog.Builder(context)
        .setTitle(strings.t("tabGroup.home"))
        .setMessage(strings.t("tabGroup.homeConfirm", mapOf("address" to site.url)))
        .setNegativeButton(strings.t("tabs.cancel"), null)
        .setPositiveButton(strings.t("tabGroup.home")) { _, _ ->
            if (site in app.pins && id == app.pinTabs[site.id] && awayFromHome(site)) {
                activate(id)
                // A sleeping tab restores its history on first attach. Queue the explicit
                // navigation on that same view so the restored page cannot replace Home.
                activeTab?.takeIf { it.id == id }?.let(::view)
                navigate(id, site.url)
                app.telemetry.browserAction(BrowserAction.PIN_HOME, AppModel.now())
            }
        }.show()
}
