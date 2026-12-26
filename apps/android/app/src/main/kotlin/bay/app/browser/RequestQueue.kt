package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.engine.PageRequest

/** A page's question and the tab that asks it. */
internal data class TabRequest(val tabId: String, val request: PageRequest)

/**
 * What pages asked and wait on, in the order they asked. A tab's questions are only shown while that tab is, so a page in
 * the background never puts its words over another site.
 */
internal class RequestQueue {
    private val waiting = mutableStateListOf<TabRequest>()

    /** The question on the sheet, still in the queue until it's answered. */
    var shown by mutableStateOf<TabRequest?>(null)
        private set

    fun add(tabId: String, request: PageRequest) {
        waiting += TabRequest(tabId, request)
    }

    fun asks(tabId: String): Boolean = waiting.any { it.tabId == tabId }

    /** Shows the oldest question of the tab on screen; false when it has none. */
    fun show(tabId: String): Boolean {
        shown = waiting.firstOrNull { it.tabId == tabId }
        return shown != null
    }

    /** Takes the question off the sheet unanswered: it waits for its tab again. */
    fun shelve() {
        shown = null
    }

    /** The question on the sheet, out of the queue to be answered. */
    fun take(): TabRequest? = shown?.also {
        waiting -= it
        shown = null
    }

    /** Forgets a tab's questions (it closed, or its page moved on); true when one was on the sheet. */
    fun drop(tabId: String): Boolean {
        waiting.removeAll { it.tabId == tabId }
        if (shown?.tabId != tabId) return false
        shown = null
        return true
    }

    fun clear() {
        waiting.clear()
        shown = null
    }
}
