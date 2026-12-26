package bay.app.browser

import bay.core.ArchivedTab
import bay.core.BrowserTab
import bay.core.BookmarkFolderChoice
import bay.core.BookmarkNode
import bay.core.BookmarkTreeRow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class LibraryStateTest {
    private val library = LibraryState()

    @Test
    fun pickingGoesOnUntilItIsEndedAndEndsWithTheListItWasIn() {
        library.toggle("a")
        library.toggle("b")
        library.toggle("a")
        assertEquals(setOf("b"), library.selected.toSet())
        library.toggle("b")
        // Nothing picked is still picking: its Cancel or another row comes next.
        assertTrue(library.selecting)
        library.toggleAll(listOf("a", "b"))
        assertEquals(setOf("a", "b"), library.selected.toSet())
        library.toggleAll(listOf("a", "b"))
        assertTrue(library.selected.isEmpty())
        library.toggle("a")
        library.show(LibraryPart.ARCHIVE)
        assertFalse(library.selecting)
        assertTrue(library.selected.isEmpty())
    }

    @Test
    fun aSearchDropsWhatWasPickedAndEndsWithItsList() {
        library.toggle("a")
        library.search("bay")
        assertFalse(library.selecting)
        library.show(LibraryPart.DOWNLOADS, download = "file")
        assertEquals("", library.query)
        assertEquals("file", library.download)
        // Opened again some other way, nothing is lit.
        library.show(LibraryPart.DOWNLOADS)
        assertEquals(null, library.download)
    }

    @Test
    fun aListKeepsItsPlaceInEachSpaceAndASearchStartsAtItsTop() {
        library.show(LibraryPart.HISTORY)
        val home = library.list("home")
        assertSame(home, library.list("home"))
        assertNotSame(home, library.list("work"))
        library.search("bay")
        assertNotSame(home, library.list("home"))
        library.search("")
        assertSame(home, library.list("home"))
        library.show(LibraryPart.DOWNLOADS)
        assertSame(library.list("home"), library.list("work"))
    }

    @Test
    fun archiveFilteringReusesTheOriginalOrderAndClearsWithoutDroppingRows() {
        fun entry(title: String, url: String) = ArchivedTab(BrowserTab(url, url, title, null, 0, 0, null, false, "personal", null), 0)
        val archive = listOf(entry("Bay", "https://one.test"), entry("Other", "https://two.test"), entry("Site", "https://bay.test"))
        assertEquals(listOf(archive[0], archive[2]), archive.matchingArchive(" BAY "))
        assertTrue(archive.matchingArchive("absent").isEmpty())
        assertSame(archive, archive.matchingArchive("  "))
    }

    @Test
    fun foldersOpenInTheirOwnSpace() {
        library.toggleFolder("home", "a")
        library.openFolders("home", listOf("b", "c"))
        library.toggleFolder("home", "a")
        assertEquals(setOf("b", "c"), library.folders("home"))
        assertTrue(library.folders("work").isEmpty())
    }

    @Test
    fun movingSearchResultsReadsOneTreeAndSkipsDescendantsThroughHiddenFolders() {
        val rows = listOf("b", "nested", "folder", "other", "a").map { id ->
            BookmarkTreeRow(id, id == "folder", id, "", 0u, 0u, false)
        }
        val tree = mapOf(
            "folder" to BookmarkNode.Folder("folder", BOOKMARKS_TOP, "", listOf("hidden"), 0),
            "hidden" to BookmarkNode.Folder("hidden", "folder", "", listOf("nested"), 0),
            "nested" to BookmarkNode.Url("nested", "hidden", "", "", 0),
            "a" to BookmarkNode.Url("a", BOOKMARKS_TOP, "", "", 0),
            "b" to BookmarkNode.Url("b", BOOKMARKS_TOP, "", "", 0),
        )
        var reads = 0
        val ids = outermostBookmarks(rows, setOf("folder", "nested", "a", "b", "missing")) {
            reads++
            tree
        }
        assertEquals(listOf("b", "folder", "a"), ids)
        assertEquals(1, reads)
        assertEquals(listOf("nested"), outermostBookmarks(rows, setOf("nested")) { error("single selection") })
        assertEquals(emptyList<String>(), outermostBookmarks(rows.take(2), setOf("folder", "nested")) { tree })
    }

    @Test
    fun aFolderIsNotOfferedItselfOrWhatIsInsideIt() {
        val folders = listOf("bookmarks" to 0u, "a" to 1u, "a1" to 2u, "a2" to 3u, "b" to 1u, "c" to 1u, "c1" to 2u)
            .map { (id, depth) -> BookmarkFolderChoice(id, id, depth) }
        assertEquals(listOf("bookmarks", "b", "c", "c1"), folderTargets(folders, setOf("a", "link")).map { it.id })
        assertEquals(listOf("bookmarks", "a", "a1"), folderTargets(folders, setOf("a2", "b", "c")).map { it.id })
    }
}
