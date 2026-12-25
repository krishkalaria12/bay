package bay.app.browser

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.Dp
import bay.core.BrowserTab
import bay.core.Suggestion
import bay.design.BayIcon

/**
 * One line of the search sheet. Lines are kept best first: the first stands nearest the field and is read first.
 * [opens]: Go and the arrow keys can be on it. [tall]: as tall as a row, where a label is only as tall as its words.
 */
internal sealed class SearchLine(val id: String, val opens: Boolean = true, val tall: Boolean = true) {
    class Found(val row: Suggestion, val index: Int) : SearchLine("suggestion-$index")

    /** The page whose address is being edited. */
    class Page(val tab: BrowserTab) : SearchLine("search-this-page", opens = false)

    /** Paste, a command, a space or another device's tab. */
    class Act(
        id: String, val icon: BayIcon, val label: String, val detail: String? = null, val destructive: Boolean = false, val run: () -> Unit,
    ) : SearchLine(id)

    /** Words between the lines, which do nothing. */
    class Label(id: String, val words: String) : SearchLine(id, opens = false, tall = false)
}

/**
 * What was found while typing, best first: the phone's own rows, then other devices' tabs, then what the engine
 * suggests, which arrives late and so may only add at the far end.
 */
internal fun searchOrder(found: List<SearchLine.Found>, synced: List<SearchLine>): List<SearchLine> {
    val (suggested, own) = found.partition { it.row is Suggestion.Search && it.row.suggested }
    return own + synced + suggested
}

/**
 * Which line a hardware keyboard is on after an arrow key, or null back in the field. The list reads upward from the
 * field, so up goes further from it. [opens] says which lines can be on.
 */
internal fun movedLine(current: Int?, up: Boolean, opens: List<Boolean>): Int? {
    val from = current ?: -1
    val next = if (up) opens.indices.firstOrNull { it > from && opens[it] } else opens.indices.lastOrNull { it < from && opens[it] }
    return next ?: if (up) current else null
}

/**
 * The lines stacked upward from the field. More than fit scroll, starting at the ones nearest it, and other words
 * ([query]) start there again.
 */
@Composable
internal fun SearchLineStack(
    lines: List<SearchLine>, room: Dp, rowHeight: Dp, query: String, modifier: Modifier = Modifier, row: @Composable (Int, SearchLine) -> Unit,
) {
    val scroll = rememberScrollState()
    LaunchedEffect(query) { scroll.scrollTo(0) }
    val over = rowHeight * lines.count { it.tall } > room
    Column(modifier.then(if (over) Modifier.heightIn(max = maxOf(room, rowHeight)).verticalScroll(scroll, reverseScrolling = true) else Modifier)) {
        for (index in lines.indices.reversed()) {
            val line = lines[index]
            key(line.id) {
                // Drawn upward, but read from the best match, the one nearest the field.
                Box(Modifier.readAt(index.toFloat())) { row(index, line) }
            }
        }
    }
}

/** Where a screen reader comes to this part of the sheet: the field is before 0, then the lines by their number. */
internal fun Modifier.readAt(place: Float): Modifier = semantics {
    isTraversalGroup = true
    traversalIndex = place
}
