package bay.app.browser

import bay.app.AppModel
import bay.core.ArchivedTab
import bay.core.BookmarkNode
import bay.core.BookmarkTreeRow
import bay.core.BrowserAction
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.design.BayIcon

/** The id of a space's top folder. */
internal const val BOOKMARKS_TOP = "bookmarks"

/** Something to do with the rows picked: a button at the Library's foot. [word] names it. */
internal class LibraryAction(val id: String, val word: String, val icon: BayIcon, val danger: Boolean = false, val run: () -> Unit)

/** What can be done with the rows picked in the list showing. */
internal fun libraryActions(browser: BrowserModel, bookmarks: List<BookmarkTreeRow>): List<LibraryAction> {
    val library = browser.library
    val picked = library.selected.toSet()
    // Picking ends as the thing is done.
    fun action(id: String, word: String, icon: BayIcon, danger: Boolean = false, run: () -> Unit) = LibraryAction(id, word, icon, danger) {
        run()
        library.stopSelecting()
    }
    return buildList {
        when (library.part) {
            LibraryPart.BOOKMARKS -> {
                val only = picked.singleOrNull()?.let { id -> bookmarks.firstOrNull { it.id == id } }
                if (only?.folder == true) add(action("preview", "folder.preview", BayIcon.VISIBILITY) { browser.previewBookmarks(only) })
                if (only?.folder == true && !browser.inPrivate) {
                    add(action("space-copy", "save.newSpace", BayIcon.COPY) { library.edit = LibraryEdit.Copy(browser.app.activeSpaceId, only.id) })
                }
                if (only?.folder == false) add(action("share", "drawer.share", BayIcon.SHARE) { browser.share(only.url) })
                if (only != null) add(action("rename", "drawer.rename", BayIcon.EDIT) { library.edit = LibraryEdit.Rename(only) })
                add(action("move", "drawer.move", BayIcon.FOLDER) { library.edit = LibraryEdit.Move(browser.outermost(picked)) })
            }
            LibraryPart.HISTORY -> {
                add(action("open", "library.open", BayIcon.TABS) { browser.openHistory(browser.libraryIds().filter(picked::contains)) })
                picked.singleOrNull()?.let { url -> add(action("share", "drawer.share", BayIcon.SHARE) { browser.share(url) }) }
            }
            LibraryPart.DOWNLOADS -> {
                val file = browser.downloadsShown().singleOrNull { it.id in picked }
                if (file?.state == DownloadState.FINISHED) add(action("open", "library.open", BayIcon.FILE) { browser.openDownload(file) })
            }
            LibraryPart.ARCHIVE -> add(
                action("restore", "library.open", BayIcon.UNDO) {
                    val ids = browser.libraryIds().filter(picked::contains)
                    browser.closeDrawer()
                    browser.restoreArchived(ids)
                },
            )
        }
        add(action("remove", "drawer.remove", BayIcon.DELETE, danger = true) { browser.removeListed(library.part, picked.toList()) })
    }
}

/** The bookmarks and folders in view, top to bottom, or what a search finds in any folder. */
internal fun BrowserModel.bookmarksShown(): List<BookmarkTreeRow> {
    val space = app.activeSpaceId
    val needle = library.query.trim()
    if (needle.isEmpty()) return app.store.bookmarkTreeRows(space, library.folders(space).toList())
    return app.store.bookmarkListing(space, BOOKMARKS_TOP, needle).rows.map { found ->
        when (val node = found.node) {
            is BookmarkNode.Url -> BookmarkTreeRow(node.id, false, node.title, node.url, 0u, 0u, false)
            is BookmarkNode.Folder -> BookmarkTreeRow(node.id, true, node.title, "", 0u, found.links, false)
        }
    }
}

/** The archived tabs the search leaves, newest first. */
internal fun List<ArchivedTab>.matchingArchive(query: String): List<ArchivedTab> {
    val needle = query.trim()
    if (needle.isEmpty()) return this
    return filter { it.tab.title.contains(needle, true) || it.tab.url.contains(needle, true) }
}

/** The downloads the search leaves, newest first. While private tabs are locked, theirs stay out of sight too. */
internal fun BrowserModel.downloadsShown(): List<DownloadItem> {
    val needle = library.query.trim()
    return app.downloads.filter { !(locked && it.private) && it.filename.contains(needle, true) }
}

/** The rows of the list showing that can be picked, top to bottom, by what picks them. */
internal fun BrowserModel.libraryIds(): List<String> = when (library.part) {
    LibraryPart.BOOKMARKS -> bookmarksShown().map { it.id }
    LibraryPart.HISTORY -> app.store.history(app.activeSpaceId, library.query.trim(), 0u, UInt.MAX_VALUE).map { it.url }
    LibraryPart.DOWNLOADS -> downloadsShown().filter { it.ended }.map { it.id }
    LibraryPart.ARCHIVE -> app.store.archive(app.activeSpaceId).matchingArchive(library.query).map { it.tab.id }
}

/** One page opens on screen, several behind it. */
private fun BrowserModel.openHistory(urls: List<String>) {
    closeDrawer()
    if (urls.isEmpty()) return
    if (urls.size == 1) return openListed(urls[0])
    val opened = app.openHistoryTabs(urls)
    if (opened.isEmpty()) return
    lifecycle.requestMany(opened)
    refreshMounted()
    if (!inPrivate && opened.size > 1) app.telemetry.browserAction(BrowserAction.TAB_BATCH_EDIT, AppModel.now())
    showToast(strings.t("toast.openedTabs", mapOf("count" to "${opened.size}")))
}

/** Containing folders, nearest first, without the top of the list. */
private fun Map<String, BookmarkNode>.foldersAround(id: String): Sequence<String> =
    generateSequence(this[id]?.parent) { this[it]?.parent }.filter { it != BOOKMARKS_TOP }

private val BookmarkNode.parent get() = when (this) {
    is BookmarkNode.Url -> parentId
    is BookmarkNode.Folder -> parentId
}

/** Opens a bookmark folder where it sits, with every folder it's in. */
internal fun BrowserModel.unfold(folder: String) {
    val space = app.activeSpaceId
    val parents = app.store.bookmarks(space).foldersAround(folder).toList().asReversed()
    library.openFolders(space, parents + folder)
}

private fun BrowserModel.outermost(picked: Set<String>): List<String> =
    outermostBookmarks(bookmarksShown(), picked) { app.store.bookmarks(app.activeSpaceId) }

/** Keep display order and move a picked folder's contents with it, even when search hides intermediate folders. */
internal fun outermostBookmarks(
    rows: List<BookmarkTreeRow>,
    picked: Set<String>,
    readTree: () -> Map<String, BookmarkNode>,
): List<String> {
    val ids = rows.mapNotNull { it.id.takeIf(picked::contains) }
    if (picked.size < 2 || ids.isEmpty()) return ids
    // Crossing into the store copies the whole tree. Share one snapshot across the selection.
    val tree = readTree()
    return ids.filter { id -> tree.foldersAround(id).none { it in picked } }
}

/** The folder's pages in a sheet over the Library. */
internal fun BrowserModel.previewBookmarks(row: BookmarkTreeRow) {
    folderPreview = FolderPreview(
        row.id, row.title,
        onRename = { library.edit = LibraryEdit.Rename(row) },
        onDelete = { removeListed(LibraryPart.BOOKMARKS, listOf(row.id)) },
        onMove = { library.edit = LibraryEdit.Move(listOf(row.id)) },
    )
}
