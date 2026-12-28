package bay.app.browser

import bay.core.BrowserTab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BarSwipeTest {
    private fun tab(id: String, private: Boolean = false) = BrowserTab(id, "https://$id.com", "", null, 0, 0, null, private, "personal", null)

    private val tabs = listOf(tab("a"), tab("secret", private = true), tab("b"), tab("hidden", private = true), tab("c"))

    @Test
    fun neverCrossesBetweenPrivateAndOtherTabs() {
        assertEquals("b", tabBeside(tabs, 0, 1)?.id)
        assertEquals("a", tabBeside(tabs, 2, -1)?.id)
        assertEquals("hidden", tabBeside(tabs, 1, 1)?.id)
        assertNull(tabBeside(tabs, 1, -1))
        assertNull(tabBeside(tabs, 4, 1))
        assertNull(tabBeside(tabs, -1, 1))
        assertEquals("c", tabBeside(tabs, 0, 2)?.id)
        assertEquals("a", tabBeside(tabs, 4, -2)?.id)
        assertEquals("secret", tabBeside(tabs, 1, 0)?.id)
    }

    /** A page 1080 wide at 2.625 pixels to the dp: a third of it is 360. */
    private fun commits(travel: Float, velocity: Float = 0f) = swipeCommits(travel, velocity, width = 1080f, density = 2.625f)

    @Test
    fun cancellingPastTheThresholdReturnsToTheSamePage() {
        assertFalse(swipeCommits(480f, 0f, 1080f, 2.625f, lifted = false))
    }

    @Test
    fun commitsPastAThirdOfTheWidthEitherWay() {
        for (side in listOf(1f, -1f)) {
            assertFalse(commits(350f * side))
            assertTrue(commits(361f * side))
        }
        assertFalse(commits(0f, 5000f))
    }

    @Test
    fun countsWhereTheFingerIsHeading() {
        assertTrue(commits(100f, 2000f))
        assertFalse(commits(100f, 1000f))
        assertFalse(commits(-100f, 2000f))
    }

    @Test
    fun aFingerGoingBackCancels() {
        assertFalse(commits(900f, -640f))
        assertTrue(commits(900f, -600f))
    }

    @Test
    fun theBarLiftsByDistanceOrAFlick() {
        fun lifts(up: Float, velocity: Float = 0f) = liftCommits(up, velocity, density = 1f)
        assertTrue(lifts(96f))
        assertFalse(lifts(95f))
        assertTrue(lifts(40f, -600f))
        assertFalse(lifts(30f, -600f))
        assertFalse(lifts(120f, 400f))
    }
}
