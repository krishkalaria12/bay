package bay.app.browser

import bay.core.parseFindResult
import bay.engine.FindDirection
import bay.engine.findMatches
import bay.engine.stepMatch
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.json.JSONObject

internal data class PageHeading(val label: String, val depth: Int)

internal data class PageOutline(val token: String, val rows: List<PageHeading>)

internal suspend fun BrowserModel.pageOutline(): PageOutline? {
    val view = activeView ?: return null
    return runCatching {
        val value = JSONObject(view.runScript(PageScript.PAGE_OUTLINE))
        val rows = value.getJSONArray("rows")
        if (activeView !== view || rows.length() !in 2..160) return null
        PageOutline(value.getString("token"), List(rows.length()) { index ->
            val row = rows.getJSONObject(index)
            PageHeading(row.getString("label").take(170), row.getInt("depth").coerceIn(0, 5))
        })
    }.getOrNull()
}

internal fun BrowserModel.jumpToHeading(outline: PageOutline, index: Int) {
    val view = activeView ?: return
    if (find != null) endFind()
    panel = null
    scope.launch {
        if (activeView !== view) return@launch
        val args = mapOf("token" to outline.token, "index" to index)
        runCatching { view.runScript(PageScript.PAGE_OUTLINE, args) }
    }
}

internal fun BrowserModel.startFind() {
    find = FindState()
}

internal fun BrowserModel.findChanged(query: String) {
    search(find?.copy(query = query) ?: return, debounce = true)
}

internal fun BrowserModel.findOptions(matchCase: Boolean, wholeWords: Boolean) {
    search(find?.copy(matchCase = matchCase, wholeWords = wholeWords) ?: return)
}

internal fun BrowserModel.search(request: FindState, debounce: Boolean = false) {
    findTimer?.cancel()
    // Stepping never uses a previous query's result while the new search is pending.
    find = request.copy(count = null, index = null)
    val view = activeView ?: return
    findTimer = scope.launch {
        if (request.query.isEmpty()) {
            runCatching { view.runScript(PageScript.FIND_CLEAR) }
            return@launch
        }
        if (debounce) delay(150)
        if (activeView !== view) return@launch
        val result = runCatching { view.findMatches(request.query, request.matchCase, request.wholeWords) }
            .getOrNull()?.let(::parseFindResult)
        val count = result?.count ?: 0
        val index = result?.index
        if (!isActive || activeView !== view) return@launch
        find = request.copy(count = count, index = index)
    }
}

internal fun BrowserModel.findStep(direction: FindDirection) {
    val current = find ?: return
    val view = activeView ?: return
    if (current.query.isEmpty()) return
    if (current.count == null) return search(current)
    if (current.count == 0) return
    findTimer?.cancel()
    findTimer = scope.launch {
        val result = runCatching { view.stepMatch(direction) }.getOrNull()?.let(::parseFindResult) ?: return@launch
        if (isActive && activeView === view) find = current.copy(count = result.count, index = result.index)
    }
}

internal fun BrowserModel.endFind() {
    if (find == null) return
    find = null
    findTimer?.cancel()
    activeView?.let { view -> scope.launch { runCatching { view.runScript(PageScript.FIND_CLEAR) } } }
}
