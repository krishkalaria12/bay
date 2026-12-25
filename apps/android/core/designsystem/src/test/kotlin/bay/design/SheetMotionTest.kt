package bay.design

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SheetMotionTest {
    private fun closes(offset: Float, velocity: Float) = sheetCloses(offset, velocity, distance = 80f, flick = 400f)

    @Test
    fun aSlowReleaseGoesByDistance() {
        assertFalse(closes(offset = 80f, velocity = 0f))
        assertTrue(closes(offset = 81f, velocity = 0f))
    }

    @Test
    fun aFlickGoesByItsDirection() {
        assertTrue(closes(offset = 10f, velocity = 400f))
        assertFalse(closes(offset = 200f, velocity = -400f))
    }

    @Test
    fun aSheetFlickedDownWhileLiftedStays() = assertFalse(closes(offset = -10f, velocity = 900f))
}
