package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The menu's and the held tab's choices, permission wishes, and what a failed page does and where it puts it. */
class SmallSurfacesTest {
    private fun offers(private: Boolean = false, pinned: Boolean = false, organizable: Boolean = true, pairable: Boolean = false, spaces: Int = 1) =
        heldOffers(private, pinned, organizable, pairable, spaces)

    @Test
    fun aHeldTabOffersOnlyWhatItCanDoWithCloseLast() {
        assertEquals(listOf(HeldOffer.PIN, HeldOffer.GROUP, HeldOffer.COPY, HeldOffer.MORE, HeldOffer.CLOSE), offers())
        assertEquals(HeldOffer.entries, offers(pairable = true, spaces = 2))
        assertFalse(HeldOffer.GROUP in offers(pinned = true))
        assertFalse(HeldOffer.GROUP in offers(organizable = false))
    }

    @Test
    fun aHeldPrivateTabOffersNothingThatWouldBeKept() =
        assertEquals(listOf(HeldOffer.COPY, HeldOffer.MORE, HeldOffer.CLOSE), offers(private = true, pairable = true, spaces = 3))

    @Test
    fun everyPermissionHasItsOwnSentence() = assertEquals(
        4, listOf("camera", "microphone", "camera-microphone", "location").map(::permissionWish).toSet().size,
    )

    @Test
    fun tryAgainStartsTheLowerThird() {
        val places = errorPlaces(room = 900, words = 100, actions = 48, gap = 24)
        assertEquals(ErrorPlaces(words = 250, actions = 600, height = 900), places)
    }

    @Test
    fun tallButtonsMoveUpAndTallWordsMakeItScroll() {
        assertEquals(376, errorPlaces(room = 600, words = 100, actions = 200, gap = 24).actions)
        val places = errorPlaces(room = 600, words = 700, actions = 200, gap = 24)
        assertTrue(places.height > 600)
        assertTrue(places.words >= 24 && places.actions >= places.words + 700 && places.actions + 200 < places.height)
    }

    @Test
    fun aPageLoadsAgainOnceTheConnectionIsBack() {
        assertFalse(loadsAgain(offline = true, lost = true, reaches = false, age = 0))
        assertTrue(loadsAgain(offline = true, lost = true, reaches = true, age = 0))
        // It failed while another tab showed, and the connection came back before this one did.
        assertTrue(loadsAgain(offline = true, lost = false, reaches = true, age = 60_000))
    }

    @Test
    fun aPageThatFailsOnAWorkingConnectionIsLeftToThePerson() {
        assertFalse(loadsAgain(offline = false, lost = true, reaches = true, age = 60_000))
        assertFalse(loadsAgain(offline = true, lost = false, reaches = true, age = 100))
    }
}
