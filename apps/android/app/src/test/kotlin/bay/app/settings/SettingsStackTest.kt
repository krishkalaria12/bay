package bay.app.settings

import bay.core.SettingsPage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsStackTest {
    private val stack = SettingsStack()

    @Test
    fun backGoesThroughThePagesToTheIndexAndThenOut() {
        assertNull(stack.front)
        stack.push(SettingsPage.PRIVACY)
        stack.push(SettingsPage.CLEAR_DATA)
        assertEquals(SettingsPage.CLEAR_DATA, stack.front)
        assertTrue(stack.back())
        assertEquals(SettingsPage.PRIVACY, stack.front)
        assertTrue(stack.back())
        assertNull(stack.front)
        assertFalse(stack.back())
    }

    @Test
    fun aPageAlwaysShowsBesideTheIndex() {
        stack.wide = true
        assertEquals(SettingsPage.GENERAL, stack.front)
        assertFalse(stack.goesBack)
        assertFalse(stack.back())
        // From the page that shows by itself, a page inside it has that page behind it.
        stack.push(SettingsPage.WEBSITES)
        assertEquals(listOf(SettingsPage.GENERAL, SettingsPage.WEBSITES), stack.shown)
        assertTrue(stack.back())
        assertEquals(SettingsPage.GENERAL, stack.front)
        assertFalse(stack.back())
    }

    @Test
    fun theIndexReplacesWhatWasOpen() {
        stack.push(SettingsPage.PRIVACY)
        stack.push(SettingsPage.CLEAR_DATA)
        stack.show(listOf(SettingsPage.SEARCH))
        assertEquals(listOf(SettingsPage.SEARCH), stack.shown)
    }

    @Test
    fun turningThePhoneKeepsThePageOpen() {
        stack.push(SettingsPage.PRIVACY)
        stack.wide = true
        assertEquals(SettingsPage.PRIVACY, stack.front)
        assertFalse(stack.goesBack)
        stack.wide = false
        assertEquals(SettingsPage.PRIVACY, stack.front)
        assertTrue(stack.goesBack)
    }
}
