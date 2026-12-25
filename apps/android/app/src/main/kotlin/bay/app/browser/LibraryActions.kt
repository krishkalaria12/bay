package bay.app.browser

import bay.core.ArchivedTab
import bay.core.BookmarkNode
import bay.core.BookmarkTreeRow
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.design.BayIcon

/** The id of a space's top folder. */
internal const val BOOKMARKS_TOP = "bookmarks"

/** Something to do with the rows picked: a button at the Library's foot. [word] names it. */
internal class LibraryAction(val id: String, val word: String, val icon: BayIcon, val danger: Boolean = false, val run: () -> Unit)

/** What can be done with the rows picked in the list showing. */
internal fun libraryActions(browser: BrowserModel): List<LibraryAction> {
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
                val only = browser.bookmarksShown().filter { it.id in picked }.singleOrNull()
                if (only?.folder == true) add(action("preview", "folder.preview", BayIcon.VISIBILITY) { browser.previewBookmarks(only) })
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
                    ids.forEach(browser::restoreArchived)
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
internal fun BrowserModel.archiveShown(): List<ArchivedTab> {
    val needle = library.query.trim()
    return app.store.archive(app.activeSpaceId).filter { it.tab.title.contains(needle, true) || it.tab.url.contains(needle, true) }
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
    LibraryPart.ARCHIVE -> archiveShown().map { it.tab.id }
}

/** One page opens on screen, several behind it. */
private fun BrowserModel.openHistory(urls: List<String>) {
    closeDrawer()
    if (urls.size == 1) return openListed(urls[0])
    urls.forEach { openTab(it, background = true) }
    showToast(strings.t("toast.openedTabs", mapOf("count" to "${urls.size}")))
}

/** The folders a bookmark sits in, from the top one down; the top of the list aside. */
private fun BrowserModel.foldersAround(id: String): List<String> {
    val tree = app.store.bookmarks(app.activeSpaceId)
    val parents = generateSequence(tree[id]?.parent) { tree[it]?.parent }
    return parents.filter { it != BOOKMARKS_TOP }.toList().asReversed()
}

private val BookmarkNode.parent get() = when (this) {
    is BookmarkNode.Url -> parentId
    is BookmarkNode.Folder -> parentId
}

/** Opens a bookmark folder where it sits, with every folder it's in. */
internal fun BrowserModel.unfold(folder: String) = library.openFolders(app.activeSpaceId, foldersAround(folder) + folder)

/** The picked bookmarks to move or remove, top to bottom: what's inside a picked folder goes with it, so it isn't named twice. */
private fun BrowserModel.outermost(picked: Set<String>): List<String> =
    bookmarksShown().map { it.id }.filter { id -> id in picked && foldersAround(id).none { it in picked } }

/** The folder's pages in a sheet over the Library. */
internal fun BrowserModel.previewBookmarks(row: BookmarkTreeRow) {
    folderPreview = FolderPreview(
        row.id, row.title,
        onRename = { library.edit = LibraryEdit.Rename(row) },
        onDelete = { removeListed(LibraryPart.BOOKMARKS, listOf(row.id)) },
        onMove = { library.edit = LibraryEdit.Move(listOf(row.id)) },
    )
}
