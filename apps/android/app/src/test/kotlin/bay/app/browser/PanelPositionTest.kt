package bay.app.browser

import org.junit.Assert.assertEquals
import org.junit.Test

class PanelPositionTest {
    private val saved = PanelPosition().apply {
        rows = mapOf(1 to 0, 2 to 40, 3 to 80, 4 to 120)
        top = 49
    }

    @Test
    fun tracksTheSamePartialRowWhenRowsMove() {
        assertEquals(99, saved.restore(mapOf(1 to 0, 2 to 90)))
        assertEquals(49, saved.restore(saved.rows))
    }

    @Test
    fun choosesTheNearestSurvivorOrResets() {
        assertEquals(59, saved.restore(mapOf(1 to 0, 3 to 50)))
        assertEquals(9, saved.restore(mapOf(1 to 0)))
        assertEquals(0, saved.restore(mapOf(5 to 0)))
        assertEquals(0, saved.restore(emptyMap()))
    }

    @Test
    fun staysAtTopWhenItemsArrive() {
        saved.top = 0
        assertEquals(0, saved.restore(mapOf(1 to 90)))
    }
}
