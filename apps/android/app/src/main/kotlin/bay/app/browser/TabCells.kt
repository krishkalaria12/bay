package bay.app.browser

import bay.core.BrowserTab
import bay.core.TabGroup
import bay.core.TabPair

/** What stands in the tab view's grid, one to a cell; a group's heading has a whole row. */
internal sealed interface TabCell {
    val key: String

    /** Whether this is where the tab is found: its card, the pair it's in, or the folded group that hides it. */
    fun holds(id: String): Boolean

    class Heading(val group: TabGroup) : TabCell {
        override val key = "group:${group.id}"
        override fun holds(id: String) = group.collapsed && id in group.tabIds
    }

    class Both(val pair: TabPair) : TabCell {
        override val key = "pair:${pair.leftId}"
        override fun holds(id: String) = pair.containsTab(id)
    }

    /** `index`: its place among all the tabs, folded ones too. */
    class Card(val tab: BrowserTab, val index: Int, val group: TabGroup?) : TabCell {
        override val key = "tab:${tab.id}"
        override fun holds(id: String) = tab.id == id
    }
}

/**
 * The cells for `tabs`, in their order. While cards are picked (`selecting`) a pair shows as its two tabs, each to pick
 * by itself; a tab in a group is never shown as a pair.
 */
internal fun tabCells(tabs: List<BrowserTab>, groups: List<TabGroup>, pairs: List<TabPair>, selecting: Boolean): List<TabCell> {
    val grouped = groups.flatMap { group -> group.tabIds.map { it to group } }.toMap()
    val pairByTab = if (selecting || pairs.isEmpty()) emptyMap() else buildMap<String, TabPair> {
        val loose = HashSet<String>()
        for (tab in tabs) if (tab.organizable && tab.id !in grouped) loose.add(tab.id)
        for (pair in pairs) {
            if (pair.leftId !in loose || pair.rightId !in loose) continue
            // Keep the first visible pair for each tab if two pairs overlap.
            putIfAbsent(pair.leftId, pair)
            putIfAbsent(pair.rightId, pair)
        }
    }
    return buildList {
        tabs.forEachIndexed { index, tab ->
            val pair = pairByTab[tab.id]
            val group = grouped[tab.id]
            if (group != null && group.tabIds.first() == tab.id) add(TabCell.Heading(group))
            when {
                pair != null -> if (tab.id == pair.leftId) add(TabCell.Both(pair))
                group?.collapsed != true -> add(TabCell.Card(tab, index, group))
            }
        }
    }
}

/**
 * Where the last cards begin that no heading breaks up. Room left in their rows goes before the first of them, so the
 * newest is nearest the button for a new tab; null where that would part an open group's heading from its cards.
 */
internal fun lastCards(cells: List<TabCell>): Int? {
    val heading = cells.indexOfLast { it is TabCell.Heading }
    val open = (cells.getOrNull(heading) as? TabCell.Heading)?.group?.collapsed == false
    return if (open) null else heading + 1
}
