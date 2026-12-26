package bay.app.settings

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConfirmSheetTest {
    @Test
    fun theSecondTapOfADoubleTapIsNoAnswer() {
        assertFalse(answersConfirm(askedAt = 1_000, now = 1_000))
        assertFalse(answersConfirm(askedAt = 1_000, now = 1_499))
        assertTrue(answersConfirm(askedAt = 1_000, now = 1_500))
    }
}
