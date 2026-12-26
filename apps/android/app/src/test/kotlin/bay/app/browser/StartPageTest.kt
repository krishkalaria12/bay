package bay.app.browser

import bay.core.StartPageParts
import org.junit.Assert.assertEquals
import org.junit.Test

class StartPageTest {
    @Test
    fun aSwitchInCustomizeChangesItsOwnPartAlone() {
        val parts = StartPageParts(essentials = true, recent = true, bookmarks = false, devices = true)
        StartPart.entries.forEach { part ->
            val switched = part.switched(parts)
            assertEquals(!part.shown(parts), part.shown(switched))
            StartPart.entries.filter { it != part }.forEach { assertEquals(it.shown(parts), it.shown(switched)) }
        }
    }
}
