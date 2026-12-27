package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import bay.app.AppModel
import bay.app.Strings
import bay.core.Action
import bay.core.BookmarkFolderChoice
import bay.core.BrowserAction
import bay.core.ListedKind
import bay.core.SettingsPage
import bay.core.settingsPath
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.IconSize
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.RowGroup
import bay.design.Space
import bay.design.Theme

/** Takes rows off one of the Library's lists, with a message to put them back. A download leaves its file. */
internal fun BrowserModel.removeListed(part: LibraryPart, ids: List<String>) {
    val kind = when (part) {
        LibraryPart.BOOKMARKS -> ListedKind.BOOKMARKS
        LibraryPart.HISTORY -> ListedKind.HISTORY
        LibraryPart.DOWNLOADS -> ListedKind.DOWNLOADS
        LibraryPart.ARCHIVE -> ListedKind.ARCHIVE
    }
    val removal = app.removeListed(kind, ids) ?: return
    val count = removal.count()
    showToast(if (count == 1u) strings.t("library.removedOne") else strings.t("library.removed", mapOf("count" to "$count")), strings.t("toast.undo")) {
        if (app.undoRemoval(removal)) app.telemetry.browserAction(BrowserAction.LIST_UNDO, AppModel.now())
    }
}

/** Saves the page showing as a bookmark, from the list it goes in. */
internal fun BrowserModel.saveFromLibrary() {
    closeDrawer()
    panel = Panel.SAVE
}

/** Clearing history asks how far back first, on its page in Settings. */
internal fun BrowserModel.clearData() {
    closeDrawer()
    openSettings(settingsPath(SettingsPage.CLEAR_DATA))
}

/** The sheets over the Library: a bookmark's or folder's name and address, and the folder the picked ones go to. */
@Composable
internal fun LibraryEdits(browser: BrowserModel, strings: Strings) {
    val library = browser.library
    val edit = library.edit
    val close = { library.edit = null }
    if (edit is LibraryEdit.Copy) SpaceCopyDialog(browser.app, strings, edit.spaceId, edit.folderId, close)
    // Each keeps what it showed while it slides away.
    var rename by remember { mutableStateOf<LibraryEdit.Rename?>(null) }
    var move by remember { mutableStateOf<LibraryEdit.Move?>(null) }
    LaunchedEffect(edit) {
        if (edit is LibraryEdit.Rename) rename = edit
        if (edit is LibraryEdit.Move) move = edit
    }
    (edit as? LibraryEdit.Rename ?: rename)?.let { RenameSheet(browser, strings, it, visible = edit is LibraryEdit.Rename, close) }
    (edit as? LibraryEdit.Move ?: move)?.let { MoveSheet(browser, strings, it, visible = edit is LibraryEdit.Move, close) }
}

@Composable
private fun RenameSheet(browser: BrowserModel, strings: Strings, edit: LibraryEdit.Rename, visible: Boolean, close: () -> Unit) {
    val app = browser.app
    val row = edit.row
    var title by remember(edit) { mutableStateOf(row.title) }
    var url by remember(edit) { mutableStateOf(row.url) }
    val ready = title.isNotBlank() && (row.folder || url.isNotBlank())
    val save = {
        if (ready) {
            app.dispatch(Action.RenameBookmark(app.activeSpaceId, row.id, title.trim(), if (row.folder) null else url.trim()))
            close()
        }
    }
    val heading = strings.t("drawer.rename")
    PanelSheet(visible, heading, "drawer-rename", strings.sheetWords(heading), close) {
        Column(Modifier.fillMaxWidth().padding(bottom = Space.lg), verticalArrangement = Arrangement.spacedBy(Space.md), horizontalAlignment = Alignment.End) {
            Field(title, { title = it }, strings.t(if (row.folder) "save.folderName" else "save.titleField"), "drawer-rename-title", focus = true, onDone = save, leading = {
                if (row.folder) BayIconView(BayIcon.FOLDER, size = IconSize.control, color = Theme.colors.muted) else SiteIcon(app, row.url)
            })
            if (!row.folder) {
                Field(url, { url = it }, strings.t("save.addressField"), "drawer-rename-url", address = true, onDone = save, leading = {
                    BayIconView(BayIcon.LINK, size = IconSize.row, color = Theme.colors.muted)
                })
            }
            PillButton(strings.t("save.done"), Modifier.testTag("drawer-rename-save"), enabled = ready, onClick = save)
        }
    }
}

@Composable
private fun MoveSheet(browser: BrowserModel, strings: Strings, edit: LibraryEdit.Move, visible: Boolean, close: () -> Unit) {
    val app = browser.app
    val space = app.activeSpaceId
    val heading = strings.t("drawer.moveTitle")
    PanelSheet(visible, heading, "drawer-move", strings.sheetWords(heading), close) {
        RowGroup {
            folderTargets(app.store.bookmarkFolders(space), edit.ids.toSet()).forEach { folder ->
                val top = folder.id == BOOKMARKS_TOP
                Column(Modifier.padding(start = Space.lg * (folder.depth.toInt() - 1).coerceAtLeast(0))) {
                    ActionRow(if (top) strings.t("save.topOfList") else folder.title, "drawer-move-${folder.id}", icon = if (top) BayIcon.BOOKMARK else BayIcon.FOLDER) {
                        edit.ids.forEach { app.dispatch(Action.MoveBookmark(space, it, folder.id, null)) }
                        if (!top) browser.unfold(folder.id)
                        close()
                    }
                }
            }
        }
    }
}

/** The folders things can move to: all but the ones moving and what's inside them. [folders] is the tree, top to bottom. */
internal fun folderTargets(folders: List<BookmarkFolderChoice>, moving: Set<String>): List<BookmarkFolderChoice> {
    var inside: UInt? = null
    return folders.filter { folder ->
        val depth = inside
        if (depth != null && folder.depth > depth) return@filter false
        inside = if (folder.id in moving) folder.depth else null
        folder.id !in moving
    }
}
