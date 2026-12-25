package bay.app.browser

import bay.core.BookmarkFolderChoice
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
    fun foldersOpenInTheirOwnSpace() {
        library.toggleFolder("home", "a")
        library.openFolders("home", listOf("b", "c"))
        library.toggleFolder("home", "a")
        assertEquals(setOf("b", "c"), library.folders("home"))
        assertTrue(library.folders("work").isEmpty())
    }

    @Test
    fun aFolderIsNotOfferedItselfOrWhatIsInsideIt() {
        val folders = listOf("bookmarks" to 0u, "a" to 1u, "a1" to 2u, "a2" to 3u, "b" to 1u, "c" to 1u, "c1" to 2u)
            .map { (id, depth) -> BookmarkFolderChoice(id, id, depth) }
        assertEquals(listOf("bookmarks", "b", "c", "c1"), folderTargets(folders, setOf("a", "link")).map { it.id })
        assertEquals(listOf("bookmarks", "a", "a1"), folderTargets(folders, setOf("a2", "b", "c")).map { it.id })
    }
}
