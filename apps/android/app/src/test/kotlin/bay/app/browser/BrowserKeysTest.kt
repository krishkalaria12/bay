package bay.app.browser

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BrowserKeysTest {
    @Test
    fun noTwoKeysShareAChord() {
        val chords = BrowserKey.entries.flatMap { it.also + it.chord } + (1..8).map { Chord(KeyEvent.KEYCODE_0 + it) }
        assertEquals(chords.size, chords.toSet().size)
    }

    @Test
    fun shiftAndAltTellKeysApart() {
        assertEquals(KeyPress.Browser(BrowserKey.NEW_TAB), keyPress(Chord(KeyEvent.KEYCODE_T)))
        assertEquals(KeyPress.Browser(BrowserKey.REOPEN_TAB), keyPress(Chord(KeyEvent.KEYCODE_T, shift = true)))
        assertEquals(KeyPress.Browser(BrowserKey.NEXT_SPACE), keyPress(Chord(KeyEvent.KEYCODE_DPAD_RIGHT, alt = true)))
        assertEquals(KeyPress.Browser(BrowserKey.FORWARD), keyPress(Chord(KeyEvent.KEYCODE_DPAD_RIGHT, ctrl = false, alt = true)))
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_T, alt = true)))
    }

    @Test
    fun typingIsLeftAlone() {
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_T, ctrl = false)))
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_3, ctrl = false)))
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_DPAD_LEFT)))
        // What text fields use themselves.
        listOf(KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_C, KeyEvent.KEYCODE_V, KeyEvent.KEYCODE_X, KeyEvent.KEYCODE_Y, KeyEvent.KEYCODE_Z)
            .forEach { assertNull(keyPress(Chord(it))) }
    }

    @Test
    fun numbersGoToTabsAndNineToTheLast() {
        assertEquals(KeyPress.Tab(1), keyPress(Chord(KeyEvent.KEYCODE_1)))
        assertEquals(KeyPress.Tab(8), keyPress(Chord(KeyEvent.KEYCODE_8)))
        assertEquals(KeyPress.Browser(BrowserKey.LAST_TAB), keyPress(Chord(KeyEvent.KEYCODE_9)))
        assertEquals(KeyPress.Browser(BrowserKey.ZOOM_RESET), keyPress(Chord(KeyEvent.KEYCODE_0)))
    }

    @Test
    fun heldDownOnlyTheKeysThatStepGoOn() {
        assertEquals(KeyPress.Browser(BrowserKey.NEXT_TAB), keyPress(Chord(KeyEvent.KEYCODE_TAB), held = true))
        assertEquals(KeyPress.Browser(BrowserKey.ZOOM_IN), keyPress(Chord(KeyEvent.KEYCODE_EQUALS), held = true))
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_W), held = true))
        assertNull(keyPress(Chord(KeyEvent.KEYCODE_2), held = true))
    }
}
