package bay.app.browser

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.setValue
import bay.core.BookmarkTreeRow
import bay.design.BayIcon

/** The lists the Library holds, in the order its foot shows them. */
enum class LibraryPart(val id: String, val icon: BayIcon) {
    BOOKMARKS("bookmarks", BayIcon.BOOKMARK),
    HISTORY("history", BayIcon.HISTORY),
    DOWNLOADS("downloads", BayIcon.DOWNLOAD),
    ARCHIVE("archive", BayIcon.ARCHIVE);

    /** Its name's word, under its icon and over its list, and the search field's. */
    val title get() = "$id.title"
    val search get() = "$id.search"
}

/** A bookmark or folder being renamed, or bookmarks being moved, in a sheet over the Library. */
internal sealed interface LibraryEdit {
    class Copy(val spaceId: String, val folderId: String) : LibraryEdit

    class Rename(val row: BookmarkTreeRow) : LibraryEdit

    class Move(val ids: List<String>) : LibraryEdit
}

/** One of the Library's lists: where it was scrolled to, and how much of a long one has been read. */
internal class LibraryList {
    val scroll = LazyListState()
    var shown by mutableIntStateOf(PAGE)

    companion object {
        /** How many entries a long list reads at a time. */
        const val PAGE = 200
    }
}

/** What the Library shows. Lists keep their place until Bay is closed; nothing here is saved. */
internal class LibraryState {
    var part by mutableStateOf(LibraryPart.BOOKMARKS)
        private set

    /** What's typed in the search field. */
    var query by mutableStateOf("")
        private set

    /** The download a message led to: in view and lit. */
    var download by mutableStateOf<String?>(null)
        private set

    /** Rows are being picked; [selected] are the ones that are. */
    var selecting by mutableStateOf(false)
        private set
    val selected = mutableStateSetOf<String>()

    var edit by mutableStateOf<LibraryEdit?>(null)

    private val lists = HashMap<String, LibraryList>()
    private val open = mutableStateMapOf<String, Set<String>>()

    fun show(part: LibraryPart, download: String? = null) {
        if (part != this.part || query.isNotEmpty()) search("")
        stopSelecting()
        this.part = part
        this.download = download
    }

    fun search(text: String) {
        query = text
        stopSelecting()
    }

    /** Starts picking rows with this one, or picks it or lets it go. */
    fun toggle(id: String) {
        selecting = true
        if (!selected.remove(id)) selected += id
    }

    /** Picks every row of the list, or none when they all are. */
    fun toggleAll(ids: List<String>) {
        val all = selected.containsAll(ids)
        selected.clear()
        if (!all) selected += ids
    }

    fun stopSelecting() {
        selecting = false
        selected.clear()
    }

    /** The list on screen. A search starts at its top each time. */
    fun list(space: String): LibraryList {
        // Downloads belong to every space.
        val place = if (part == LibraryPart.DOWNLOADS) part.id else "${part.id}/$space"
        return if (query.isBlank()) lists.getOrPut(place) { LibraryList() } else LibraryList()
    }

    /** The bookmark folders open in a space. */
    fun folders(space: String): Set<String> = open[space].orEmpty()

    fun toggleFolder(space: String, id: String) {
        open[space] = if (id in folders(space)) folders(space) - id else folders(space) + id
    }

    fun openFolders(space: String, ids: Collection<String>) {
        open[space] = folders(space) + ids
    }
}
