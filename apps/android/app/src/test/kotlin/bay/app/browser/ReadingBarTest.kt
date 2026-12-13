package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReadingBarTest {
    @Test
    fun hidesAfterDeliberateScrollAndReturnsOnShortReverse() {
        val bar = ReadingBar()
        bar.move(47f / 64)
        assertFalse(bar.hidden)
        bar.move(48f / 64)
        assertTrue(bar.hidden)
        bar.move(1f)
        bar.move(51f / 64)
        assertTrue(bar.hidden)
        bar.move(50f / 64)
        assertFalse(bar.hidden)
    }

    @Test
    fun partialScrollTracksTheInsetAndReversalStaysVisibleDuringSnapBack() {
        val bar = ReadingBar()
        bar.move(24f / 64)
        assertEquals(0.5f, bar.progress, 0.001f)
        bar.move(12f / 64)
        assertEquals(0.25f, bar.progress, 0.001f)
        bar.move(1f)
        assertTrue(bar.hidden)
        for (offset in listOf(50, 49, 30, 0)) {
            bar.move(offset / 64f)
            assertEquals(0f, bar.progress, 0f)
        }
    }

    @Test
    fun reversalUsesActualTurningPointAndResetsBetweenPages() {
        val bar = ReadingBar()
        bar.move(1f)
        bar.show()
        assertFalse(bar.hidden)
        bar.move(49f / 64)
        bar.move(47f / 64)
        assertTrue(bar.hidden)
        bar.move(35f / 64)
        assertFalse(bar.hidden)
    }
}
