package bay.app.browser

import bay.core.BrowserFolder
import bay.core.PinKind
import bay.core.PinnedSite
import org.junit.Assert.assertEquals
import org.junit.Test

class PinnedRowsTest {
    private val first = BrowserFolder("a", "personal", "First")
    private val second = BrowserFolder("b", "personal", "Second")

    private fun pin(id: String, folder: BrowserFolder? = null) =
        PinnedSite(id, "https://example.com/$id", id, null, "personal", PinKind.ROW, folder?.id)

    @Test
    fun preservesLooseAndNestedRowOrderIndependentlyOfFolderOrder() {
        val rows = listOf(pin("z", second), pin("y"), pin("x", first), pin("w"), pin("v", second))
        val grouped = groupPinnedRows(rows, listOf(first, second))
        assertEquals(listOf(rows[1], rows[3]), grouped.loose)
        assertEquals(listOf(first to listOf(rows[2]), second to listOf(rows[0], rows[4])), grouped.folders)
    }

    @Test
    fun keepsEmptyFoldersAndDoesNotTreatUnknownFoldersAsLoose() {
        val grouped = groupPinnedRows(listOf(pin("missing", second)), listOf(first))
        assertEquals(emptyList<PinnedSite>(), grouped.loose)
        assertEquals(listOf(first to emptyList<PinnedSite>()), grouped.folders)
        assertEquals(grouped, groupPinnedRows(emptyList(), listOf(first)))
    }

    @Test
    fun showsOnlyLooseRowsWhenThereAreNoFolders() {
        val loose = pin("loose")
        assertEquals(PinnedRows(listOf(loose), emptyList()), groupPinnedRows(listOf(pin("missing", first), loose), emptyList()))
    }

    @Test
    fun followsMovesOutOfAndBetweenFoldersAndFolderReorders() {
        val rows = listOf(pin("one", first), pin("two", first), pin("three", second))
        val moved = listOf(rows[0].copy(folderId = null), rows[1].copy(folderId = second.id), rows[2])
        val grouped = groupPinnedRows(moved, listOf(second, first))
        assertEquals(listOf(moved[0]), grouped.loose)
        assertEquals(listOf(second to moved.drop(1), first to emptyList<PinnedSite>()), grouped.folders)
    }
}
