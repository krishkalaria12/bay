package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReadingBarTest {
    /** The bar's 56 dp and the 8 it keeps above and below. */
    private val cover = 72f

    @Test
    fun hidesAfterDeliberateScrollAndReturnsOnShortReverse() {
        val bar = ReadingBar()
        bar.move(47f / cover)
        assertFalse(bar.hidden)
        bar.move(48f / cover)
        assertTrue(bar.hidden)
        bar.move(1f)
        bar.move(59f / cover)
        assertTrue(bar.hidden)
        bar.move(57f / cover)
        assertFalse(bar.hidden)
    }

    @Test
    fun partialScrollTracksTheInsetAndReversalStaysVisibleDuringSnapBack() {
        val bar = ReadingBar()
        bar.move(24f / cover)
        assertEquals(0.5f, bar.progress, 0.001f)
        bar.move(12f / cover)
        assertEquals(0.25f, bar.progress, 0.001f)
        bar.move(1f)
        assertTrue(bar.hidden)
        for (offset in listOf(57, 56, 30, 0)) {
            bar.move(offset / cover)
            assertEquals(0f, bar.progress, 0f)
        }
    }

    @Test
    fun reversalUsesActualTurningPointAndResetsBetweenPages() {
        val bar = ReadingBar()
        bar.move(1f)
        bar.show()
        assertFalse(bar.hidden)
        bar.move(49f / cover)
        bar.move(47f / cover)
        assertTrue(bar.hidden)
        bar.move(34f / cover)
        assertFalse(bar.hidden)
    }
}
