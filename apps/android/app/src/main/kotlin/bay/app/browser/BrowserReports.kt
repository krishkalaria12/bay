package bay.app.browser

import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.NavigationReport
import bay.core.TabUpdate
import bay.core.initialTiming
import bay.core.isWebUrl
import bay.core.parseMediaMessage
import bay.core.parsePageSelection
import bay.core.parsePickedMessage
import bay.core.scriptsFor
import bay.core.selectedAddress
import bay.core.siteHost
import bay.engine.BayEngineView
import bay.engine.EngineEvent
import bay.engine.NavigationState
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

/**
 * A page colour as the page shows it: on a site with Force dark, Blink draws a light page dark, which the page's own
 * styles (what the colour is read from) don't say.
 */
internal fun BrowserModel.shownColor(rgb: List<Double>?): List<Double>? {
    if (app.preferences.siteSettings[siteHost(activeUrl)]?.forceDark != true) return rgb
    if (rgb == null || rgb.size < 3) return listOf(18.0, 18.0, 18.0)
    val light = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255
    return if (light > 0.5) rgb.map { 255 - it } else rgb
}

/** The icon the page names, for its site; the core keeps it when the site has none yet, or only a small one. */
private fun BrowserModel.fetchIcon(view: BayEngineView, pageUrl: String) {
    scope.launch {
        val named = runCatching { org.json.JSONObject(view.runScript(PageScript.FAVICON)) }.getOrNull() ?: return@launch
        app.iconFetcher.pageLoaded(pageUrl, named.optString("href").ifEmpty { null }, named.optString("userAgent").ifEmpty { null })
    }
}

internal fun BrowserModel.receive(tabId: String, event: EngineEvent) {
    when (event) {
        is EngineEvent.Navigation -> navigated(tabId, event.state)
        is EngineEvent.Download -> lifecycle.download(tabId, event.url)
        EngineEvent.WorkChanged -> lifecycle.changed()
        EngineEvent.DocumentChanged -> {
            stopTranslation(tabId)
            lifecycle.changed()
            views[tabId]?.let { view -> scope.launch { runCatching { view.runScript(PageScript.WATCH_ACTIVITY) } } }
        }
        is EngineEvent.Renderer -> {
            failures.remove(tabId)
            lifecycle.rendererChanged(tabId, event.state)
        }
        is EngineEvent.Failure -> {
            stopTranslation(tabId)
            failed += tabId
            failures[tabId] = PageFailure(tabId, event.url.ifEmpty { navigation[tabId]?.url.orEmpty() }, event.message, event.code)
        }
        is EngineEvent.NewWindow -> if (isWebUrl(event.url)) {
            val opener = app.allTabs.firstOrNull { it.id == tabId && it.private == event.isPrivate } ?: return
            val target = if (event.userGesture && !opener.private) app.store.spaceRoute(event.url, false)?.spaceId else null
            val view = views[tabId]
            if (target == null || target == opener.spaceId || view == null) {
                openPageLink(event.url, opener, route = false, background = tabId != app.activeTabId)
            } else scope.launch {
                // window.open can have a user gesture too. Only transfer an actual new-tab anchor.
                val direct = runCatching {
                    view.runScript(PageScript.LINK_ACTIVATION, mapOf("url" to event.url))
                }.getOrNull() == "true"
                if (views[tabId] !== view || app.allTabs.none { it.id == tabId && it.spaceId == opener.spaceId }) return@launch
                openPageLink(event.url, opener, route = direct, background = tabId != app.activeTabId)
            }
        }
        is EngineEvent.PageMessage -> {
            if (event.message == "{\"type\":\"translationReady\"}") {
                translations[tabId]?.wake()
                return
            }
            if (event.message.startsWith("{\"type\":\"siteSearch\"")) {
                app.store.discoverSite(tabId, event.message)
                return
            }
            if (event.message == "{\"type\":\"readingEntry\"}") {
                app.allTabs.firstOrNull { it.id == tabId }?.let(::observeReading)
                return
            }
            if (event.message == "{\"type\":\"scrollCorrected\"}") {
                if (app.allTabs.any { it.id == tabId && !it.private }) {
                    app.telemetry.browserAction(BrowserAction.SCROLL_CORRECTED, AppModel.now())
                }
                return
            }
            if (event.message.startsWith("{\"type\":\"reading\"")) {
                val tab = app.allTabs.firstOrNull { it.id == tabId } ?: return
                if (app.reading.observe(tab.spaceId, tab.id, tab.url, tab.private, event.message)) readingRevision++
                return
            }
            val report = parseMediaMessage(event.message)
            val element = if (report == null && picking != null && tabId == app.activeTabId) parsePickedMessage(event.message) else null
            when {
                report != null -> mediaReported(tabId, report)
                element == null && tabId == app.activeTabId -> parsePageSelection(event.message)?.let { text ->
                    selection = if (text.isEmpty()) null else PageSelection(tabId, text, selectedAddress(text))
                }
                element != null -> {
                    pickerRevision++
                    previewRule = null
                    picked = element
                    if (picking == PickMode.INSPECT) inspectPicked()
                }
            }
        }
        is EngineEvent.BarMoved -> if (tabId == app.activeTabId && minimumCover < barCover) {
            val wasHidden = barHidden
            readingBar.move(event.hidden)
            if (!wasHidden && barHidden) tip?.let { app.dispatch(Action.TipSeen(it)) }
            if (wasHidden && !barHidden) {
                views[tabId]?.let { view ->
                    // A small reversal restores the full viewport inset, even before Chromium has snapped back.
                    view.showBar()
                    refreshPageColors(tabId, view)
                }
            }
        }
        EngineEvent.RestedAtEnd -> if (tabId == app.activeTabId && barProgress > 0f && !pageTyping) {
            views[tabId]?.showBarAtEnd()
            readingBar.show()
        }
        is EngineEvent.BlockedCount -> blocked[tabId] = event.count
        is EngineEvent.LinkPress -> if (tabId == app.activeTabId) {
            showLinkMenu(event)
        }
        is EngineEvent.Request -> {
            if (event.request.kind == "auth" && signInSilently(tabId, event.request)) return
            requests.add(tabId, event.request)
        }
        EngineEvent.RequestsCancelled -> dropRequests(tabId)
        is EngineEvent.SwipedPast -> if (tabId == app.activeTabId) swipedPast(event.back)
        else -> {}
    }
}

/** The colours along a page's top and bottom edges: as it draws them, else as its styles say (before it has drawn). */
private suspend fun BrowserModel.readPageColors(tabId: String, view: BayEngineView) {
    suspend fun read(args: Map<String, Any?>?): List<Double>? {
        val json = runCatching { view.runScript(PageScript.PAGE_COLOR, args) }.getOrNull()
        return json?.let { runCatching { JSONArray(it) }.getOrNull() }?.let { array -> List(array.length()) { array.getDouble(it) } }
    }
    val drawn = runCatching { view.edgeColors() }.getOrNull()
    val top = drawn?.first ?: read(null)
    if (top != null) pageColors[tabId] = top else pageColors.remove(tabId)
    val bottom = drawn?.second ?: read(mapOf("edge" to "bottom"))
    if (bottom != null) pageBottomColors[tabId] = bottom else pageBottomColors.remove(tabId)
}

/** Reads a page's edge colours now and again a moment later, once a page that fetches what it shows has drawn it. */
private fun BrowserModel.refreshPageColors(tabId: String, view: BayEngineView) {
    colorJobs[tabId]?.cancel()
    colorJobs[tabId] = scope.launch {
        readPageColors(tabId, view)
        delay(1_500)
        readPageColors(tabId, view)
    }
}

/** Light turned dark or back: a page that follows has other colours along its edges now. */
internal fun BrowserModel.themeChanged() = views.forEach { (id, view) -> refreshPageColors(id, view) }

internal fun BrowserModel.navigated(tabId: String, state: NavigationState) {
    val before = navigation[tabId]
    val started = state.isLoading && before?.isLoading != true
    val finished = !state.isLoading && (before?.isLoading ?: true)
    if (before != state) navigation[tabId] = state
    if (started || finished || state.blank) lifecycle.changed()
    if (before?.url != state.url) views[tabId]?.let { configure(it, state.url) }
    val restored = restoredHost
    if (tabId == app.activeTabId && restored != null && hostOf(state.url) != restored) {
        // A site shown without blocking for one visit gets its blocking back once the tab is somewhere else.
        restoredHost = null
        applyBlockingPauses()
    }
    if (started || before?.url != state.url) stopTranslation(tabId)
    if (started) {
        blocked.remove(tabId)
        if (tabId == app.activeTabId) {
            endFind()
            if (barProgress > 0f) showBar()
        }
        if (readerTab == tabId) readerTab = null
        if (tabId == app.activeTabId) pickerGone()
        failed -= tabId
        failures.remove(tabId)
        // A new document has no media until it reports some.
        if (media.remove(tabId) != null) updateMediaSession()
    }
    val view = views[tabId]
    if (finished && tabId == app.activeTabId) openReaderBySite(tabId, state.url)
    // Read when a load finishes, and when a site that runs as an app moves to another page without one (YouTube's
    // Shorts are dark under a white feed).
    val moved = before != null && before.url != state.url && !state.isLoading
    if ((started || moved) && selection?.tabId == tabId) selection = null
    if ((finished || moved) && view != null) {
        refreshPageColors(tabId, view)
        if (finished) scope.launch {
            val args = mapOf("contents" to strings.t("markdown.contents"))
            val opened = runCatching { view.runScript(PageScript.MARKDOWN_DOCUMENT, args) }.getOrNull()
            if (opened == "true" && views[tabId] === view && !view.isPrivate) {
                app.telemetry.browserAction(BrowserAction.MARKDOWN_OPENED, AppModel.now())
            }
        }
        // The site's icon, unless the tab is private: its icon would say what was opened privately.
        if (!isPrivate(tabId)) fetchIcon(view, state.url)
    }
    val rules = app.allTabs.firstOrNull { it.id == tabId }?.let { pageHidden(it, state.url) } ?: PageRules("", emptyList(), emptyList())
    val plan = scriptsFor(timing[tabId] ?: initialTiming(), NavigationReport(state.url, state.progress, state.isLoading), rules.isNotEmpty())
    timing[tabId] = plan.timing
    if (plan.hideElements && view != null) hide(rules, view)
    if (plan.watchMedia && view != null) {
        // Early in each load (so text doesn't jump late) and again once it finishes.
        applyTweaks(tabId, state.url)
        scope.launch { runCatching { view.runScript(PageScript.IMAGE_BACKDROP) } }
        scope.launch { runCatching { view.runScript(PageScript.WATCH_ACTIVITY) } }
        scope.launch { runCatching { view.runScript(PageScript.WATCH_MEDIA) } }
        scope.launch { runCatching { view.runScript(PageScript.WATCH_SELECTION) } }
        if (!view.isPrivate) scope.launch { runCatching { view.runScript(PageScript.LINK_ACTIVATION) } }
    }

    if (state.blank) {
        app.dispatch(Action.UpdateTab(tabId, TabUpdate("", "", null, null, null)))
        return
    }
    if (!isWebUrl(state.url)) return
    if (tabId in failed) {
        app.dispatch(Action.UpdateTab(tabId, TabUpdate(state.url, null, null, null, null)))
        return
    }
    app.dispatch(Action.UpdateTab(tabId, TabUpdate(state.url, state.title.takeUnless { state.isLoading && it.isEmpty() }, null, null, null)))
    if (finished || moved) considerTranslation(tabId, state.url)
    // Private pages stay out of history.
    val tab = app.allTabs.firstOrNull { it.id == tabId } ?: return
    if (tab.private) return
    if (finished || moved) observeReading(tab)
    if (finished && view != null && app.store.canDiscoverSite(tabId)) {
        scope.launch { runCatching { view.runScript(PageScript.DISCOVER_SITE) } }
    }
    if (state.title.isNotEmpty() && visited[tabId] == state.url) app.dispatch(Action.PageTitle(tab.spaceId, state.url, state.title))
    if (!state.isLoading && visited[tabId] != state.url) {
        visited[tabId] = state.url
        app.dispatch(Action.Visit(tab.spaceId, state.url, state.title, null, AppModel.now()))
        // The tab's picture once the page has drawn: a newer visit replaces it.
        scope.launch {
            delay(600)
            capture(tabId)
        }
    }
}
