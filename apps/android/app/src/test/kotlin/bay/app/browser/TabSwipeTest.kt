package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TabSwipeTest {
    private fun target(distance: Float, velocity: Float = 0f) =
        tabSwipeTarget(distance, width = 200f, velocity = velocity, flingThreshold = 1200f)

    @Test
    fun aCardThrownBackPastItsPlaceStays() {
        assertEquals(0f, tabSwipeTarget(-12f, width = 200f, velocity = -2400f, flingThreshold = 1200f, farthest = 110f), 0f)
    }

    @Test
    fun continuesOnTheReleaseSideEvenPastTheUsualExitPoint() {
        for (distance in listOf(81f, 180f, 350f)) {
            assertTrue(target(distance) > distance)
            assertTrue(target(-distance) < -distance)
        }
    }

    @Test
    fun onlyAnOutwardFlickCommitsAShortSwipe() {
        for (sign in listOf(1f, -1f)) {
            assertEquals(0f, target(80f * sign), 0f)
            assertEquals(0f, target(30f * sign, -1500f * sign), 0f)
            assertTrue(target(30f * sign, 1500f * sign) * sign > 30f)
        }
    }
}
