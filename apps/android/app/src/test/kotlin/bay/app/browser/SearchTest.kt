package bay.app.browser

import androidx.compose.ui.unit.dp
import bay.core.Suggestion
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SearchTest {
    @Test
    fun asManyRowsAsFitUpToEight() {
        val row = SearchSheet.rowHeight(1f)
        assertEquals(56.dp, row)
        assertEquals(8, SearchSheet.rows(900.dp, row))
        assertEquals(5, SearchSheet.rows(320.dp, row))
        assertEquals(1, SearchSheet.rows((-40).dp, row))
    }

    @Test
    fun rowsGrowWithTheText() {
        // Body and footnote at twice the size, the footnote stopping at its own limit, and the room round them.
        assertEquals((21 * 2 + 18 * 1.6f + 12).dp.value, SearchSheet.rowHeight(2f).value, 0.01f)
    }

    @Test
    fun theNextPinShowsByHalf() {
        assertEquals(76.dp, SearchSheet.pinWidth(400.dp, 5))
        val width = SearchSheet.pinWidth(380.dp, 9)
        assertEquals(4.5f, 380.dp / width, 0.001f)
    }

    @Test
    fun theEngineOnlyAddsAtTheFarEnd() {
        val rows = listOf(suggestion("best", engine = false), suggestion("late", engine = true), suggestion("own", engine = false))
        val found = rows.mapIndexed { index, row -> SearchLine.Found(row, index) }
        val synced = listOf(SearchLine.Label("synced-tabs", "On your other devices"))
        assertEquals(listOf("suggestion-0", "suggestion-2", "synced-tabs", "suggestion-1"), searchOrder(found, synced).map { it.id })
    }

    @Test
    fun arrowsSkipWhatDoesNotOpen() {
        val opens = listOf(false, true, true, false)
        assertEquals(1, movedLine(null, up = true, opens))
        assertEquals(2, movedLine(1, up = true, opens))
        assertEquals(2, movedLine(2, up = true, opens))
        assertEquals(1, movedLine(2, up = false, opens))
        assertNull(movedLine(1, up = false, opens))
        assertNull(movedLine(null, up = true, emptyList()))
    }

    @Test
    fun wordsWaitAMinute() {
        val draft = SearchDraft("tide tables", at = 1_000)
        assertEquals("tide tables", draft.text(60_999))
        assertNull(draft.text(61_000))
    }

    private fun suggestion(words: String, engine: Boolean) = Suggestion.Search(words, "https://search.example/?q=$words", "Example", engine)
}
