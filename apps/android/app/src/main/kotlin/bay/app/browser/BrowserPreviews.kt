package bay.app.browser

import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.SelectedAddress
import bay.core.isWebUrl
import bay.core.searchUrl
import bay.engine.EngineEvent
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

internal data class PageSelection(val tabId: String, val text: String, val address: SelectedAddress?)

internal fun BrowserModel.useSelection(value: PageSelection, search: Boolean = false) {
    val tab = activeTab?.takeIf { it.id == value.tabId } ?: return
    selection = null
    if (search) {
        openTab(searchUrl(engine.url, value.text), tab.private)
    } else {
        val address = value.address ?: return
        if (!tab.private) app.telemetry.browserAction(bay.core.BrowserAction.SELECTION_OPEN, AppModel.now())
        openPageLink(address.url, tab)
    }
}

internal fun BrowserModel.previewSelection(value: PageSelection) {
    val tab = activeTab?.takeIf { it.id == value.tabId } ?: return
    val address = value.address ?: return
    selection = null
    if (!tab.private) app.telemetry.browserAction(BrowserAction.SELECTION_PREVIEW, AppModel.now())
    showLinkMenu(EngineEvent.LinkPress(address.url, address.host, null, null, false))
}

/** The tab button keeps the live page with its parent. Close and swipe down still discard it. */
internal fun BrowserModel.showTabsFromPreview() {
    if (panel != Panel.LINK || preview == null || preview?.adoption != null) return
    overlay = Overlay.TABS
    parkPreview()
}

internal fun BrowserModel.parkPreview() {
    preview?.let { page ->
        preview = null
        page.adoption = null
        page.view.parkPreview()
        parkedPreviews.put(page.parent.id, page)?.cancel()
        if (parkedPreviews.size > 2) parkedPreviews.remove(parkedPreviews.keys.first())?.cancel()
        if (!page.parent.private) app.telemetry.browserAction(BrowserAction.PREVIEW_PARKED, AppModel.now())
    }
    panel = null
}

internal fun BrowserModel.returnToPreviews() {
    previewForeground = true
    resumePreview()
}

internal fun BrowserModel.resumePreview() {
    if (!previewForeground || panel != null || overlay != Overlay.NONE || covered || drawerOpen || tabChoicesLocked) return
    val page = parkedPreviews.remove(app.activeTabId) ?: return
    if (!page.belongsTo(activeTab)) return page.cancel()
    views[page.parent.id]?.isActive = false
    link = page.link
    preview = page
    panel = Panel.LINK
    page.view.resumePreview()
    if (!page.parent.private) app.telemetry.browserAction(BrowserAction.PREVIEW_RESUMED, AppModel.now())
}

internal fun BrowserModel.showLinkMenu(press: EngineEvent.LinkPress) {
    val parent = activeTab ?: return
    if (panel == Panel.LINK) return
    link = press
    panel = Panel.LINK
    if (press.image || !isWebUrl(press.url)) return
    val owner = views[parent.id] ?: return
    // Only one Chromium surface can draw in this window. If capture fails, leave the original menu usable.
    owner.previewBackdrop { frame ->
        if (frame == null || link !== press || panel != Panel.LINK) return@previewBackdrop
        val current = activeTab ?: return@previewBackdrop
        if (current.id != parent.id || current.spaceId != parent.spaceId || current.private != parent.private) return@previewBackdrop
        parkedPreviews.remove(parent.id)?.cancel()
        val page = LinkPreview(context, parent, press, frame)
        configure(page.view, press.url)
        owner.isActive = false
        page.start(app.store)
        preview = page
        if (!parent.private) app.telemetry.browserAction(BrowserAction.PREVIEW_OPENED, AppModel.now())
    }
}

internal fun BrowserModel.keepPreview(background: Boolean) {
    val page = preview ?: return
    if (!page.belongsTo(activeTab) || panel != Panel.LINK || page.adoption != null) return
    val attempt = Any()
    page.adoption = attempt
    // Arm the document before resizing it. An unresponsive renderer must not hold the sheet open.
    fun adopt() {
        if (page.adoption === attempt && page === preview && page.belongsTo(activeTab) && panel == Panel.LINK) {
            adoptPreview(page, background)
        }
    }
    val fallback = scope.launch {
        delay(350)
        adopt()
    }
    scope.launch {
        runCatching { page.view.runScript(PageScript.KEEP_PREVIEW) }
        fallback.cancel()
        adopt()
    }
}

private fun BrowserModel.adoptPreview(page: LinkPreview, background: Boolean) {
    val tab = BrowserModel.blankTab(page.parent.spaceId, page.address, page.parent.private)
    val view = page.view
    preview = null
    // Wait for the full-page host, not a timer started while the sheet still owns the view.
    // Blink can move the viewport when Chromium attaches the page to its new compositor.
    (view.parent as? android.view.ViewGroup)?.removeView(view)
    view.addOnLayoutChangeListener(object : android.view.View.OnLayoutChangeListener {
        override fun onLayoutChange(
            v: android.view.View, left: Int, top: Int, right: Int, bottom: Int,
            oldLeft: Int, oldTop: Int, oldRight: Int, oldBottom: Int,
        ) {
            if (bottom <= top || right <= left) return
            view.removeOnLayoutChangeListener(this)
            view.postOnAnimation {
                if (views[tab.id] === view) scope.launch {
                    runCatching { view.runScript(PageScript.KEEP_PREVIEW, mapOf("mounted" to true)) }
                }
            }
        }
    })
    view.isActive = false
    view.isLinkPreview = false
    view.stateKey = if (tab.private) null else tab.id
    view.onEvent = { receive(tab.id, it) }
    configure(view, tab.url)
    views[tab.id] = view
    panel = null
    if (!background) leaveCurrentTab()
    if (!app.dispatch(Action.NewTab(tab, background))) {
        views.remove(tab.id)
        page.cancel()
        return
    }
    if (background) refreshMounted() else didSelectTab()
    page.state?.takeIf { it.url.isNotEmpty() }?.let { navigated(tab.id, it) }
    if (!tab.private) {
        app.telemetry.browserAction(if (background) BrowserAction.PREVIEW_BACKGROUND else BrowserAction.PREVIEW_PROMOTED, AppModel.now())
    }
}

internal fun BrowserModel.copySelection(value: PageSelection) {
    if (value.tabId != app.activeTabId) return
    selection = null
    copy(value.text)
}
