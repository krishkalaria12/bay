package bay.app.browser

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.core.TipId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BarPartsTest {
    private fun file(id: String, state: DownloadState, received: Long = 0, total: Long = 0) =
        DownloadItem(id, "https://files.example/$id", id, state, received, total, null, null, null, 0, null, false)

    @Test
    fun theRingIsAllFilesTogether() {
        val items = listOf(file("a", DownloadState.DOWNLOADING, 10, 100), file("b", DownloadState.DOWNLOADING, 90, 100), file("c", DownloadState.FINISHED))
        assertEquals(0.5f, downloadMark(items, setOf("c"))?.progress)
        assertEquals(false, downloadMark(items, setOf("c"))?.finished)
        val unsized = downloadMark(items + file("d", DownloadState.DOWNLOADING, 5), emptySet())
        assertNull(unsized?.progress)
        assertEquals(false, unsized?.finished)
    }

    @Test
    fun theDotStaysUntilTheFileIsSeen() {
        val items = listOf(file("a", DownloadState.FINISHED, 9, 9))
        assertEquals(true, downloadMark(items, setOf("a"))?.finished)
        assertNull(downloadMark(items, emptySet()))
        assertNull(downloadMark(listOf(file("a", DownloadState.FAILED)), setOf("a")))
    }

    @Test
    fun messagesStayLongerWithAnActionAndWhenRead() {
        assertEquals(2_500L, messageTime(withAction = false, spoken = false))
        assertEquals(8_000L, messageTime(withAction = true, spoken = false))
        for (action in listOf(false, true)) assertTrue(messageTime(action, spoken = true) > messageTime(action, spoken = false))
    }

    @Test
    fun oneMessageAtATime() {
        val toast = ToastMessage(1, "Tab closed", "Undo")
        assertEquals(BarMessage.Said(toast), barMessage(toast, null, "file", TipId.BAR))
        assertEquals(BarMessage.Download("file"), barMessage(null, null, "file", TipId.BAR))
        assertEquals(BarMessage.Tip(TipId.BAR), barMessage(null, null, null, TipId.BAR))
        assertNull(barMessage(null, null, null, null))
    }

    @Test
    fun aSlidingFingerMeansTheLineAtItsHeight() {
        val rows = mapOf("copy" to Rect(100f, 0f, 400f, 50f), "share" to Rect(100f, 50f, 400f, 100f))
        assertEquals("copy", holdRow(rows, Offset(200f, 49f)))
        assertEquals("share", holdRow(rows, Offset(60f, 50f)))
        assertNull(holdRow(rows, Offset(200f, 101f)))
        assertNull(holdRow(rows, Offset(20f, 50f)))
    }

    @Test
    fun aFingerOnATileMeansThatTileNotTheOneBefore() {
        val rows = linkedMapOf("left" to Rect(0f, 0f, 100f, 50f), "right" to Rect(110f, 0f, 210f, 50f))
        assertEquals("left", holdRow(rows, Offset(90f, 20f)))
        assertEquals("right", holdRow(rows, Offset(120f, 20f)))
    }

    @Test
    fun theSpacesSlideWhileAFingerRestsAtTheRowsEnd() {
        val row = Rect(100f, 1000f, 500f, 1056f)
        assertEquals(1, rowEdge(row, Offset(490f, 1020f), 28f, rtl = false))
        assertEquals(-1, rowEdge(row, Offset(110f, 1020f), 28f, rtl = false))
        assertEquals(-1, rowEdge(row, Offset(490f, 1020f), 28f, rtl = true))
        assertEquals(0, rowEdge(row, Offset(300f, 1020f), 28f, rtl = false))
        assertEquals(0, rowEdge(row, Offset(490f, 600f), 28f, rtl = false))
        assertEquals(0, rowEdge(row, null, 28f, rtl = false))
    }
}
