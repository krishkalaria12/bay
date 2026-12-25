package bay.app.settings

import androidx.compose.ui.geometry.Size
import androidx.compose.ui.unit.Density
import org.junit.Assert.assertEquals
import org.junit.Test

class SettingsTileTest {
    private val size = Size(300f, 56f)

    private fun corners(index: Int, count: Int) = tileShape(index, count).run {
        val density = Density(1f)
        listOf(topStart, topEnd, bottomStart, bottomEnd).map { it.toPx(size, density) }
    }

    @Test
    fun aGroupIsRoundWhereItEndsAndNearlySquareInside() {
        assertEquals(listOf(22f, 22f, 6f, 6f), corners(0, 3))
        assertEquals(listOf(6f, 6f, 6f, 6f), corners(1, 3))
        assertEquals(listOf(6f, 6f, 22f, 22f), corners(2, 3))
        assertEquals(listOf(22f, 22f, 22f, 22f), corners(0, 1))
    }
}
