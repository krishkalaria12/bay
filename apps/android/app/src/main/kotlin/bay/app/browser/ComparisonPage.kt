package bay.app.browser

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import bay.app.Strings
import bay.app.featureOutcome
import bay.core.ComparisonSource
import bay.core.comparisonSelection
import bay.core.comparisonSources
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.RowGroup
import bay.design.SheetPage
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.engine.PageScript
import bay.engine.runScript
import java.util.UUID
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** Keep the work in the menu step's lifetime, independent of the sheet's outgoing animation. */
@Composable
internal fun comparisonPage(browser: BrowserModel, strings: Strings, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("compare.title")
    val tab = browser.app.activeTabId
    val url = browser.activeUrl
    val view = browser.activeView
    fun regular() = !browser.inPrivate && browser.activeTab?.private == false
    fun current() = regular() && browser.panel == Panel.PAGE && browser.app.activeTabId == tab &&
        browser.activeUrl == url && !browser.activeNavigation.isLoading && browser.activeView === view
    fun report(outcome: String) {
        if (regular()) browser.app.telemetry.featureOutcome("source_compare_result", outcome)
    }
    var token by remember { mutableStateOf(UUID.randomUUID().toString()) }
    var changed by remember(token) { mutableStateOf(false) }
    var candidates by remember(token) { mutableStateOf<List<ComparisonSource>?>(null) }
    var selected by remember(token) { mutableStateOf(emptySet<String>()) }
    var sources by remember(token) { mutableStateOf(emptyList<ComparisonSource>()) }
    var results by remember(token) { mutableStateOf(emptyList<String?>()) }
    val scope = rememberCoroutineScope()
    var work by remember(token) { mutableStateOf<Job?>(null) }

    fun invalidate() {
        changed = true
        sources = emptyList()
        results = emptyList()
        selected = emptySet()
        work = null
        report("fallback")
    }
    LaunchedEffect(token) {
        if (!current()) return@LaunchedEffect
        val args = mapOf("token" to token)
        val json = runCatching { view?.runScript(PageScript.COMPARISON_LINKS, args) }.getOrNull()
        if (!isActive || !current()) return@LaunchedEffect
        if (json == null || json == "null") {
            invalidate()
            return@LaunchedEffect
        }
        val links = comparisonSources(json, !regular())
        candidates = links
        if (links.size < 2) report("fallback")
    }
    fun start(selection: List<ComparisonSource>) {
        if (!current() || work != null || sources.isNotEmpty()) return
        val approved = comparisonSelection(selection, !regular())
        if (approved.isEmpty()) return
        val args = mapOf("token" to token, "selected" to approved.map { it.url })
        sources = approved
        work = scope.launch {
            try {
                for (source in approved) {
                    if (!isActive || !current()) return@launch
                    val matches = runCatching { view?.runScript(PageScript.COMPARISON_LINKS, args) }.getOrNull()
                    if (!isActive || !current()) return@launch
                    if (matches != "true") {
                        invalidate()
                        return@launch
                    }
                    val quote = readComparisonSource(source)
                    if (!isActive || !current()) return@launch
                    results = results + quote
                }
                if (null in results) report("fallback")
                work = null
            } finally {
                if (!isActive && work === coroutineContext[Job]) report("cancelled")
            }
        }
    }
    return SheetPage(title, "compare-sheet", strings.sheetWords(title), back, level) {
        if (!regular()) return@SheetPage
        val links = candidates
        when {
            browser.activeNavigation.isLoading -> BayText(strings.t("tabLife.loading"))
            changed || (links != null && links.size < 2) -> ActionRow(
                strings.t("pageError.tryAgain"), "compare-retry", detail = strings.t(if (changed) "compare.changed" else "compare.empty"),
                detailLines = Int.MAX_VALUE,
            ) { token = UUID.randomUUID().toString() }
            sources.isNotEmpty() -> {
                if (results.size < sources.size) {
                    val params = mapOf("index" to "${results.size + 1}", "total" to "${sources.size}", "host" to sources[results.size].host)
                    BayText(strings.t("compare.progress", params), Modifier.testTag("compare-progress").semantics { liveRegion = LiveRegionMode.Polite })
                    ActionRow(strings.t("pageRequest.cancel"), "compare-cancel", icon = BayIcon.CLOSE) {
                        val running = work
                        work = null
                        running?.cancel()
                        sources = emptyList()
                        results = emptyList()
                        if (running != null) report("cancelled")
                    }
                }
                sources.forEachIndexed { index, source ->
                    val quote = results.getOrNull(index)
                    val label = "[${index + 1}] ${source.host}"
                    RowGroup {
                        if (quote != null) {
                            ActionRow(label, "compare-source-$index", detail = source.url, detailLines = Int.MAX_VALUE, chevron = true) {
                                if (current() && source in sources) {
                                    val running = work
                                    work = null
                                    running?.cancel()
                                    report("opened_source")
                                    browser.panel = null
                                    browser.openTab(source.url)
                                }
                            }
                            BayText("“$quote”", Modifier.testTag("compare-quote-$index").padding(horizontal = Space.lg).padding(bottom = Space.md))
                        } else {
                            Column(Modifier.padding(Space.lg)) {
                                BayText(label, weight = FontWeight.SemiBold)
                                BayText(source.url, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
                                if (index < results.size) BayText(strings.t("compare.unavailable"), variant = TextVariant.SUBHEAD)
                            }
                        }
                    }
                }
                if (results.size == sources.size && null in results) {
                    ActionRow(strings.t("pageError.tryAgain"), "compare-retry") { token = UUID.randomUUID().toString() }
                }
            }
            links == null -> BayText(strings.t("tabLife.loading"))
            else -> {
                BayText(strings.t("compare.disclosure"), Modifier.padding(bottom = Space.md), variant = TextVariant.SUBHEAD)
                RowGroup {
                    ActionRow(strings.t("compare.fetch"), "compare-fetch", icon = BayIcon.GLOBE, enabled = selected.size >= 2) {
                        start(links.filter { it.url in selected })
                    }
                }
                RowGroup {
                    links.forEachIndexed { index, source ->
                        val chosen = source.url in selected
                        ActionRow(
                            source.host, "compare-choice-$index", detail = source.url, detailLines = Int.MAX_VALUE,
                            selected = chosen, enabled = chosen || selected.size < 3,
                        ) {
                            if (chosen) selected -= source.url else if (selected.size < 3) selected += source.url
                        }
                    }
                }
            }
        }
    }
}
