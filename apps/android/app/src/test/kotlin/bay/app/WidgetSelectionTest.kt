package bay.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WidgetSelectionTest {
    @Test
    fun pinSurvivesReorderingButDoesNotFollowAnotherDeviceAfterRemoval() {
        assertEquals(1, pinnedIndex(listOf("new", "pinned"), "pinned"))
        assertEquals(0, pinnedIndex(listOf("pinned", "new"), "pinned"))
        assertEquals(-1, pinnedIndex(listOf("new"), "pinned"))
        assertEquals(-1, pinnedIndex(emptyList(), null))
        assertEquals(0, pinnedIndex(listOf("latest"), null))
    }

    @Test
    fun titlesRequireAnUnlockedHomeScreen() {
        assertFalse(canShowWidgetTabs(locked = false, homeScreen = false))
        assertFalse(canShowWidgetTabs(locked = true, homeScreen = true))
        assertFalse(canShowWidgetTabs(locked = true, homeScreen = false))
        assertTrue(canShowWidgetTabs(locked = false, homeScreen = true))
    }

    @Test
    fun compactAndLargeTextLayoutsKeepFewerFullHeightTapTargets() {
        assertEquals(3, widgetRowLimit(204, 1f))
        assertEquals(2, widgetRowLimit(180, 1f))
        assertEquals(2, widgetRowLimit(204, 2f))
        assertEquals(1, widgetRowLimit(108, 1f))
        assertEquals(3, widgetRowLimit(0, 1f))
    }
}
