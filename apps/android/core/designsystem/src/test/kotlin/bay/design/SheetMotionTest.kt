package bay.design

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SheetMotionTest {
    private fun stop(offset: Float, velocity: Float = 0f, room: Float = 0f) = sheetStop(offset, velocity, room, distance = 80f, flick = 400f)

    @Test
    fun aSlowReleaseGoesByDistance() {
        assertEquals(SheetStop.REST, stop(offset = 80f))
        assertEquals(SheetStop.CLOSED, stop(offset = 81f))
    }

    @Test
    fun aFlickGoesByItsDirection() {
        assertEquals(SheetStop.CLOSED, stop(offset = 10f, velocity = 400f))
        assertEquals(SheetStop.REST, stop(offset = 200f, velocity = -400f))
    }

    @Test
    fun aSheetFlickedDownWhileLiftedStays() = assertEquals(SheetStop.REST, stop(offset = -10f, velocity = 900f))

    @Test
    fun aPullUpGoesToTheNearerHeight() {
        assertEquals(SheetStop.REST, stop(offset = -140f, room = 300f))
        assertEquals(SheetStop.FULL, stop(offset = -160f, room = 300f))
    }

    @Test
    fun aFlickBetweenTheHeightsGoesItsWay() {
        assertEquals(SheetStop.FULL, stop(offset = -10f, velocity = -400f, room = 300f))
        assertEquals(SheetStop.REST, stop(offset = -290f, velocity = 400f, room = 300f))
    }

    @Test
    fun aFlickFromTheFullHeightNeverClosesAtOnce() = assertEquals(SheetStop.REST, stop(offset = -300f, velocity = 5000f, room = 300f))
}

class CommitPointTest {
    @Test
    fun ticksOnTheWayPastAndOnTheWayBack() {
        val point = CommitPoint()
        assertFalse(point.moved(false))
        assertTrue(point.moved(true))
        assertFalse(point.moved(true))
        assertTrue(point.moved(false))
    }

    @Test
    fun aNewSwipeStartsOver() {
        val point = CommitPoint()
        point.moved(true)
        point.reset()
        assertFalse(point.moved(false))
        assertTrue(point.moved(true))
    }
}
