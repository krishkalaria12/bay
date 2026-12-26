package bay.app.browser

import bay.core.BrowserTab
import bay.core.SpaceColor
import bay.core.TabGroup
import bay.core.TabPair
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class TabCellsTest {
    private fun tab(id: String) = BrowserTab(id, "https://$id.com", "", null, 0, 0, null, false, "personal", null)

    private fun group(vararg ids: String, collapsed: Boolean = false) = TabGroup("g", "personal", "", SpaceColor.GRAY, collapsed, ids.toList())

    private fun pair(left: String, right: String) = TabPair("personal", left, right, false, 0.5)

    private val tabs = listOf("a", "b", "c", "d").map(::tab)

    private fun keys(groups: List<TabGroup> = emptyList(), pairs: List<TabPair> = emptyList(), selecting: Boolean = false) =
        tabCells(tabs, groups, pairs, selecting).map { it.key }

    @Test
    fun everyTabHasACardInOrder() {
        assertEquals(listOf("tab:a", "tab:b", "tab:c", "tab:d"), keys())
        assertEquals(0, lastCards(tabCells(tabs, emptyList(), emptyList(), false)))
        assertEquals(0, lastCards(emptyList()))
    }

    @Test
    fun aFoldedGroupHidesItsCardsAndHoldsThem() {
        val open = tabCells(tabs, listOf(group("a", "b")), emptyList(), false)
        assertEquals(listOf("group:g", "tab:a", "tab:b", "tab:c", "tab:d"), open.map { it.key })
        assertNull(lastCards(open))
        assertEquals(1, open.indexOfFirst { it.holds("a") })

        val folded = tabCells(tabs, listOf(group("a", "b", collapsed = true)), emptyList(), false)
        assertEquals(listOf("group:g", "tab:c", "tab:d"), folded.map { it.key })
        assertEquals(1, lastCards(folded))
        assertEquals(0, folded.indexOfFirst { it.holds("b") })
        assertEquals(listOf(2, 3), folded.filterIsInstance<TabCell.Card>().map { it.index })
    }

    @Test
    fun pairChoicesKeepEligibleOrderAndExcludeBothSidesOfExistingPairs() {
        val eligible = tabs.reversed() + tab("e")
        val pairs = listOf(pair("b", "c"))
        assertEquals(listOf("d", "e"), pairChoices("a", eligible, pairs).map { it.id }.toList())
        assertEquals(listOf("d", "c", "b", "e"), pairChoices("a", eligible, emptyList()).map { it.id }.toList())
    }

    @Test
    fun pairingNeedsAnEligibleUnpairedSourceAndAnotherFreeTab() {
        val pairs = listOf(pair("b", "c"))
        for (source in listOf("b", "c", "gone")) {
            assertFalse(pairChoices(source, tabs, pairs).any())
        }
        assertFalse(pairChoices("a", tabs.take(3), pairs).any())
    }

    @Test
    fun aPairIsOneCellUntilCardsArePicked() {
        val pair = listOf(pair("b", "c"))
        assertEquals(listOf("tab:a", "pair:b", "tab:d"), keys(pairs = pair))
        assertEquals(listOf("tab:a", "tab:b", "tab:c", "tab:d"), keys(pairs = pair, selecting = true))
        assertEquals(listOf("tab:a", "group:g", "tab:b", "tab:c", "tab:d"), keys(groups = listOf(group("b")), pairs = pair))
    }

    @Test
    fun bothTabsMustBePresentAndOrganizableBeforeAPairCanClaimEither() {
        val cards = tabs + tab("blank").copy(url = "") + tab("private").copy(private = true)
        val pairs = listOf(pair("a", "missing"), pair("private", "b"), pair("c", "blank"), pair("b", "d"))
        val cells = tabCells(cards, emptyList(), pairs, selecting = false)
        assertEquals(listOf("tab:a", "pair:b", "tab:c", "tab:blank", "tab:private"), cells.map { it.key })
    }

    @Test
    fun overlappingPairsKeepTheFirstMatchForEachTab() {
        val pairs = listOf(pair("a", "b"), pair("b", "c"))
        assertEquals(listOf("pair:a", "tab:d"), keys(pairs = pairs))
    }
}
