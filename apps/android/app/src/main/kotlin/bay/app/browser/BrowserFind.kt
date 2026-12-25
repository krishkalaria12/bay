package bay.app.browser

import bay.app.AppModel
import bay.core.BrowserAction
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.cancel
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
        val jumped = runCatching { view.runScript(PageScript.PAGE_OUTLINE, args) }.getOrNull()
        if (jumped == "true" && activeView === view && activeTab?.private == false) {
            app.telemetry.browserAction(BrowserAction.OUTLINE_JUMP, AppModel.now())
        }
    }
}

internal fun BrowserModel.startFind() {
    find = FindState()
}

internal fun BrowserModel.findChanged(query: String) {
    search(find?.copy(query = query) ?: return, debounce = true)
}

internal fun BrowserModel.findOptions(matchCase: Boolean, wholeWords: Boolean) {
    search(find?.copy(matchCase = matchCase, wholeWords = wholeWords, reportedMatch = false) ?: return)
}

private fun BrowserModel.found(json: String?): Pair<Int, Int>? =
    json?.let { runCatching { JSONObject(it) }.getOrNull() }?.let { it.optInt("count") to it.optInt("index", -1) }

internal fun BrowserModel.search(request: FindState, debounce: Boolean = false) {
    findTimer?.cancel()
    // Stepping never uses a previous query's result while the new search is pending.
    find = request.copy(count = null, index = -1)
    val view = activeView ?: return
    findTimer = scope.launch {
        if (request.query.isEmpty()) {
            runCatching { view.runScript(PageScript.FIND_CLEAR) }
            return@launch
        }
        if (debounce) delay(150)
        if (activeView !== view) return@launch
        val args = mapOf("query" to request.query, "matchCase" to request.matchCase, "wholeWords" to request.wholeWords)
        val (count, index) = found(runCatching { view.runScript(PageScript.FIND, args) }.getOrNull()) ?: (0 to -1)
        if (!isActive || activeView !== view) return@launch
        val report = index >= 0 && !request.reportedMatch && activeTab?.private == false
        if (report) {
            val action = when {
                request.matchCase && request.wholeWords -> BrowserAction.FIND_BOTH
                request.matchCase -> BrowserAction.FIND_CASE
                request.wholeWords -> BrowserAction.FIND_WORD
                else -> BrowserAction.FIND_DEFAULT
            }
            app.telemetry.browserAction(action, AppModel.now())
        }
        find = request.copy(count = count, index = index, reportedMatch = request.reportedMatch || report)
    }
}

internal fun BrowserModel.findStep(step: Int) {
    val current = find ?: return
    val view = activeView ?: return
    if (current.query.isEmpty()) return
    if (current.count == null) return search(current)
    if (current.count == 0) return
    findTimer?.cancel()
    findTimer = scope.launch {
        val (count, index) = found(runCatching { view.runScript(PageScript.FIND_STEP, mapOf("step" to step)) }.getOrNull()) ?: return@launch
        if (isActive && activeView === view) find = current.copy(count = count, index = index)
    }
}

internal fun BrowserModel.endFind() {
    if (find == null) return
    find = null
    findTimer?.cancel()
    activeView?.let { view -> scope.launch { runCatching { view.runScript(PageScript.FIND_CLEAR) } } }
}
