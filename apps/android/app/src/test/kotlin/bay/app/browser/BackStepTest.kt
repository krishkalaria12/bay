package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BackStepTest {
    private fun step(
        overlay: Overlay = Overlay.NONE, finding: Boolean = false, picking: Boolean = false, locked: Boolean = false, canGoBack: Boolean = false,
    ) = backStep(overlay, finding, picking, locked, canGoBack)

    @Test
    fun whatCoversThePageGoesBeforeItsHistory() {
        assertEquals(BackStep.SEARCH, step(Overlay.SEARCH, canGoBack = true))
        assertEquals(BackStep.TABS, step(Overlay.TABS, canGoBack = true))
        assertEquals(BackStep.FIND, step(finding = true, picking = true, canGoBack = true))
        assertEquals(BackStep.PICKER, step(picking = true, canGoBack = true))
        assertEquals(BackStep.PAGE, step(canGoBack = true))
    }

    @Test
    fun searchAndTheTabViewTakeBackWithoutAnyHistory() {
        assertEquals(BackStep.SEARCH, step(Overlay.SEARCH))
        assertEquals(BackStep.TABS, step(Overlay.TABS))
        assertEquals(BackStep.TABS, step(Overlay.TABS, locked = true))
    }

    @Test
    fun aFirstPageLeavesBayToTheSystem() = assertNull(step())

    @Test
    fun aLockedPrivatePageStaysWhereItIs() = assertNull(step(locked = true, canGoBack = true))
}
