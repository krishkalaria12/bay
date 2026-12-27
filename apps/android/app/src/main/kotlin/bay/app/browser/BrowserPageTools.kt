package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.BrowserTab
import bay.core.ReaderSettings
import bay.core.ReaderSettingsInput
import bay.core.parseInspectedElement
import bay.core.readerVariables
import bay.core.saveElementRule
import bay.core.youtubeSelectors
import bay.engine.BayEngineView
import bay.engine.ElementEdit
import bay.engine.ElementEditResult
import bay.engine.editElement
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.launch
import org.json.JSONObject

internal fun BrowserModel.translate() {
    val page = translations[app.activeTabId]
    if (page?.running == true) {
        if (page.automatic && page.reported) page.record(this, "reverted")
        stopTranslation(app.activeTabId)
    } else translate(page?.target ?: strings.locale)
}

internal fun BrowserModel.translate(locale: String) {
    val view = activeView ?: return
    val tab = app.activeTabId
    stopTranslation(tab)
    translations[tab] = PageTranslation(view, tab, activeUrl, locale)
    panel = Panel.TRANSLATION
}

internal fun BrowserModel.stopTranslation(tab: String) {
    val page = translations.remove(tab) ?: return
    scope.launch { page.restore() }
    if (tab == app.activeTabId && panel == Panel.TRANSLATION) panel = null
}

/** The elements hidden on a tab's site: its own list in a private tab, else the site's saved one. */
internal fun BrowserModel.hiddenSelectors(tab: BrowserTab, url: String = tab.url): List<String> =
    if (tab.private) privateRules[tab.id]?.get(hostOf(url)).orEmpty() else app.store.hiddenSelectors(url)

/** Everything a page hides: its site's hidden elements, and on YouTube what Settings > YouTube cleans up. */
internal data class PageRules(val host: String, val rules: List<String>, val selectors: List<String>) {
    fun isNotEmpty() = rules.isNotEmpty() || selectors.isNotEmpty()
}

internal fun BrowserModel.pageHidden(tab: BrowserTab, url: String) =
    PageRules(hostOf(url), hiddenSelectors(tab, url), youtubeSelectors(app.preferences.youtube, url))

internal fun BrowserModel.applyHiddenToOpenPages() {
    for ((tabId, view) in views) {
        val tab = app.allTabs.firstOrNull { it.id == tabId } ?: continue
        hide(pageHidden(tab, navigation[tabId]?.url?.ifEmpty { null } ?: tab.url), view)
    }
}

/** The elements hidden on the page showing. */
internal val BrowserModel.activeHidden: List<String> get() = activeTab?.let { hiddenSelectors(it, activeUrl) }.orEmpty()

internal fun BrowserModel.hide(page: PageRules, view: BayEngineView) {
    scope.launch {
        runCatching { view.runScript(PageScript.HIDE_ELEMENTS, mapOf("host" to page.host, "rules" to page.rules, "selectors" to page.selectors)) }
    }
}

/** Keeps the site's hidden elements and applies them to the page showing at once. */
private fun BrowserModel.setHidden(selectors: List<String>, remember: Boolean = true) {
    val tab = activeTab ?: return
    if (remember) elementUndo = elementUndo.takeLast(19) + listOf(activeHidden)
    pickerRevision++
    previewRule = null
    editingLayout = false
    picked = null
    val host = hostOf(activeUrl)
    if (tab.private) privateRules[tab.id] = privateRules[tab.id].orEmpty() + (host to selectors)
    else app.dispatch(Action.HiddenElements(host, selectors))
    applyHiddenToOpenPages()
}

/** Starts the element picker: a tap on the page then picks what's under it, and links don't open. */
internal fun BrowserModel.startPicking(mode: PickMode) {
    val view = activeView ?: return
    scope.launch {
        if (readerTab == app.activeTabId) {
            stopTranslation(app.activeTabId)
            readerTab = null
            runCatching { view.runScript(PageScript.CLOSE_READER) }
        }
        if (runCatching { view.runScript(PageScript.START_PICKER) }.getOrNull() != "true" || activeView !== view) return@launch
        picked = null
        inspected = null
        picking = mode
    }
}

internal fun BrowserModel.endPicking() {
    activeView?.let { view -> scope.launch { runCatching { view.runScript(PageScript.STOP_PICKER) } } }
    pickerGone()
}

/** The picker's state goes with its page (a new document, another tab), which stops it anyway. */
internal fun BrowserModel.pickerGone() {
    pickerRevision++
    editingLayout = false
    previewRule = null
    elementUndo = emptyList()
    picking = null
    picked = null
    inspected = null
    if (panel == Panel.INSPECT) panel = null
}

/** Picks the element around the picked one. */
internal fun BrowserModel.pickParent() {
    val view = activeView ?: return
    scope.launch {
        val moved = runCatching { view.runScript(PageScript.PICK_PARENT) }.getOrNull() == "true"
        if (!moved) showNotice(strings.t("notice.noParent"))
    }
}

/** Only the same picker, selection and site may commit an asynchronous page reply. */
internal fun BrowserModel.editElement(op: ElementEdit) {
    val view = activeView ?: return
    if (picking != PickMode.HIDE) return
    val host = hostOf(activeUrl)
    val revision = pickerRevision
    val selector = picked?.selector.orEmpty()
    val labels = listOf(strings.t("picker.move"), strings.t("picker.resize"))
    scope.launch {
        val result = runCatching {
            view.editElement(op, selector, labels)
        }.getOrNull()
        if (revision != pickerRevision || activeView !== view || hostOf(activeUrl) != host) return@launch
        when (op) {
            is ElementEdit.Preview -> {
                previewPaused = result != ElementEditResult.Accepted
                previewRule = op.rule
            }
            ElementEdit.Clear -> {
                if (result != ElementEditResult.Accepted) return@launch
                pickerRevision++
                picked = null
                editingLayout = false
                previewRule = null
            }
            ElementEdit.Hide, ElementEdit.Save -> {
                val next = (result as? ElementEditResult.Rule)?.json?.let { saveElementRule(activeHidden, host, it, op == ElementEdit.Save) }
                if (next == null) {
                    showNotice(strings.t("picker.paused"))
                    return@launch
                }
                setHidden(next)
                if (activeTab?.private == false) {
                    app.telemetry.browserAction(if (op == ElementEdit.Save) BrowserAction.ELEMENT_LAYOUT else BrowserAction.ELEMENT_HIDDEN, AppModel.now())
                }
            }
            is ElementEdit.Step -> Unit
            ElementEdit.Begin -> {
                editingLayout = result == ElementEditResult.Accepted
                if (!editingLayout) showNotice(strings.t("picker.paused"))
            }
        }
    }
}

internal fun BrowserModel.previewNextRule() {
    val rules = activeHidden
    if (rules.isEmpty()) return
    val index = previewRule?.let { rules.indexOf(it) } ?: -1
    editElement(ElementEdit.Preview(rules[(index + 1) % rules.size]))
}

internal fun BrowserModel.restoreRule() {
    val rule = previewRule ?: return
    if (rule in activeHidden) setHidden(activeHidden - rule)
}

internal fun BrowserModel.hidePicked() = editElement(ElementEdit.Hide)

internal fun BrowserModel.undoHide() {
    val previous = elementUndo.lastOrNull() ?: activeHidden.dropLast(1)
    elementUndo = elementUndo.dropLast(1)
    setHidden(previous, remember = false)
}

internal fun BrowserModel.showHidden() = setHidden(emptyList())

/** Reads what the picked element is, for the inspect sheet. */
internal fun BrowserModel.inspectPicked() {
    val view = activeView ?: return
    scope.launch {
        val json = runCatching { view.runScript(PageScript.INSPECT) }.getOrNull() ?: return@launch
        val element = parseInspectedElement(json) ?: return@launch
        inspected = element
        panel = Panel.INSPECT
    }
}

internal fun BrowserModel.copyInspected() {
    val element = inspected ?: return
    copy(element.agent)
    showNotice(strings.t("notice.copiedForAgent"))
}

/** Reader on the page showing, with its settings sheet; when Reader already reads it, only the sheet opens. */
internal fun BrowserModel.openReader() {
    val tabId = app.activeTabId
    if (readerTab == tabId) {
        panel = Panel.READER
        return
    }
    val view = activeView ?: return
    scope.launch {
        if (startReader(view)) {
            readerTab = tabId
            panel = Panel.READER
        } else {
            if (panel == Panel.PAGE) panel = null
            showNotice(strings.t("notice.noArticle"))
        }
    }
}

/** A site that keeps Reader on: as each page there finishes loading, Reader opens by itself, once per address. */
internal fun BrowserModel.openReaderBySite(tabId: String, url: String) {
    if (readerTab == tabId || autoReaderUrl == url || url.isEmpty() || !app.store.siteSetting(url).reader) return
    if (tabChoicesLocked) return
    val view = views[tabId] ?: return
    autoReaderUrl = url
    scope.launch { if (startReader(view) && app.activeTabId == tabId) readerTab = tabId }
}

/** Runs Reader's open script with the chosen look; false when the page has no article. */
private suspend fun BrowserModel.startReader(view: BayEngineView): Boolean {
    if (activeView === view) stopTranslation(app.activeTabId)
    val json = runCatching { view.runScript(PageScript.OPEN_READER, mapOf("variables" to readerVariables(app.preferences.reader))) }.getOrNull()
    return json?.let { runCatching { JSONObject(it).optBoolean("ok") }.getOrNull() } ?: false
}

internal fun BrowserModel.exitReader() {
    stopTranslation(app.activeTabId)
    panel = null
    readerTab = null
    val view = activeView ?: return
    scope.launch { runCatching { view.runScript(PageScript.CLOSE_READER) } }
}

/** Keeps Reader's new look and restyles the page Reader is showing. */
internal fun BrowserModel.changeReader(settings: ReaderSettings) {
    app.dispatch(Action.ReaderSettingsChange(ReaderSettingsInput(settings.theme, settings.font, settings.size.toDouble())))
    val view = activeView?.takeIf { readerTab == app.activeTabId } ?: return
    scope.launch { runCatching { view.runScript(PageScript.UPDATE_READER, mapOf("variables" to readerVariables(settings))) } }
}

internal fun BrowserModel.copyMarkdown() {
    val view = activeView ?: return
    scope.launch {
        val json = runCatching { view.runScript(PageScript.MARKDOWN) }.getOrNull() ?: return@launch
        val markdown = runCatching { JSONObject(json).getString("markdown") }.getOrNull() ?: return@launch
        copy(markdown)
        showNotice(strings.t("notice.markdownCopied"))
    }
}
