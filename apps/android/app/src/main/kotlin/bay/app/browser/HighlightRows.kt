package bay.app.browser

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import bay.app.Strings
import bay.app.featureOutcome
import bay.core.ReaderHighlights
import bay.core.readerHighlights
import bay.core.readerVariables
import bay.design.ActionRow
import bay.design.BayText
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.isActive

@Composable
internal fun HighlightRows(browser: BrowserModel, strings: Strings, showing: () -> Boolean) {
    var refresh by remember { mutableStateOf(0) }
    val tab = remember { browser.app.activeTabId }
    val url = remember(refresh) { browser.activeUrl }
    fun isCurrent() = showing() && browser.panel == Panel.READER && tab == browser.app.activeTabId
    var article by remember(refresh) { mutableStateOf<ReaderHighlights?>(null) }
    var stale by remember(refresh) { mutableStateOf(false) }
    var jump by remember(refresh) { mutableStateOf<UInt?>(null) }
    fun regular() = !browser.inPrivate && browser.activeTab?.private == false
    LaunchedEffect(refresh) {
        if (!isCurrent()) return@LaunchedEffect
        val view = browser.activeView
        if (view == null) {
            stale = true
            return@LaunchedEffect
        }
        if (refresh > 0) {
            // Reopen the article when a same-document navigation has left the old shadow root in place.
            val args = mapOf("variables" to readerVariables(browser.app.preferences.reader))
            val opened = runCatching { org.json.JSONObject(view.runScript(PageScript.OPEN_READER, args)).optBoolean("ok") }.getOrDefault(false)
            if (!isActive || !isCurrent()) return@LaunchedEffect
            if (browser.activeUrl != url || browser.activeView !== view) {
                stale = true
                return@LaunchedEffect
            }
            if (!opened) {
                browser.readerTab = null
                browser.panel = null
                browser.showNotice(strings.t("notice.noArticle"))
                return@LaunchedEffect
            }
        }
        val report = regular()
        val json = runCatching { view.runScript(PageScript.READER_HIGHLIGHTS) }.getOrNull()
        if (!isActive || !isCurrent()) return@LaunchedEffect
        if (browser.activeView !== view || browser.activeUrl != url || json == null || json == "null") {
            stale = true
            return@LaunchedEffect
        }
        article = readerHighlights(json)
        if (article == null) {
            if (report && regular()) browser.app.telemetry.featureOutcome("highlight_jump_result", "empty")
            browser.panel = null
            browser.showNotice(strings.t("reader.empty"))
        }
    }
    LaunchedEffect(jump) {
        val index = jump ?: return@LaunchedEffect
        if (!isCurrent() || stale || browser.activeUrl != url) return@LaunchedEffect
        val token = article?.token ?: return@LaunchedEffect
        val report = regular()
        val view = browser.activeView
        val args = mapOf("token" to token, "index" to index.toInt())
        val result = runCatching { view?.runScript(PageScript.READER_HIGHLIGHTS, args) }.getOrNull()
        if (!isActive || !isCurrent()) return@LaunchedEffect
        val revealed = result == "true" && browser.activeView === view && browser.activeUrl == url && browser.readerTab == tab
        if (report && regular()) browser.app.telemetry.featureOutcome("highlight_jump_result", if (revealed) "revealed" else "stale")
        jump = null
        if (revealed) browser.panel = null else stale = true
    }
    val current = article
    when {
        stale || url != browser.activeUrl || browser.readerTab != tab -> ActionRow(
            strings.t("reader.refresh"), "highlights-refresh", detail = strings.t("reader.stale"), detailLines = Int.MAX_VALUE,
            enabled = !browser.activeNavigation.isLoading,
        ) {
            if (isCurrent()) {
                if (browser.readerTab == tab) refresh++ else {
                    browser.panel = null
                    browser.openReader()
                }
            }
        }
        current == null -> BayText(strings.t("tabLife.loading"))
        else -> {
            BayText(current.title, Modifier.semantics { heading() }, variant = TextVariant.HEADLINE)
            BayText(hostOf(browser.activeUrl), Modifier.padding(bottom = Space.md), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
            RowGroup {
                current.passages.forEachIndexed { index, passage ->
                    ActionRow(passage.text, "highlight-$index", enabled = jump == null) { jump = passage.paragraph }
                }
            }
        }
    }
}
