package bay.app.browser

import android.content.ClipData
import android.content.Intent
import android.os.Build
import android.util.Base64
import bay.app.AppModel
import bay.core.Action
import bay.core.BookmarkNode
import bay.core.BrowserTab
import bay.core.LoadOutcome
import bay.core.PinKind
import bay.core.TabUpdate
import bay.core.cleanUrl
import bay.core.isWebUrl
import bay.core.siteFontFace
import bay.engine.BayEngineView
import bay.engine.Engine
import bay.engine.PageScript
import bay.engine.runScript
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** The page view for a tab, made the first time it is shown and kept while it stays loaded. */
internal fun BrowserModel.view(tab: BrowserTab): BayEngineView = views.getOrPut(tab.id) {
    BayEngineView(context).apply {
        // Off screen until the page host shows it: a view made active by default takes the window's one compositor
        // when its tab is created, so a tab restored behind a link opened at launch drew over nothing and the link's
        // page stayed blank.
        isActive = false
        isPrivate = tab.private
        profile = tab.spaceId
        if (tab.private) privateHistory = this@view.privateHistory.remove(tab.id)
        else stateKey = tab.id
        onEvent = { event -> receive(tab.id, event) }
        configure(this, tab.url)
        loadInitial(tab.url.ifEmpty { null })
    }
}

/** Keep the visible page first and release closed tabs separately from scheduled sleep. */
internal fun BrowserModel.refreshMounted() {
    if (preview?.belongsTo(activeTab) == false) parkPreview()
    parkedPreviews.values.removeAll { page ->
        if (app.allTabs.any { page.belongsTo(it) }) false else {
            page.cancel()
            true
        }
    }
    privateHistory.keys.retainAll(app.tabSpaces.keys)
    val next = lifecycle.plan()
    for ((id, view) in views.toMap()) {
        val profile = if (id in next) app.tabSpaces[id] else null
        if (profile != view.profile) detach(id, profile)
    }
    if (next != mounted) mounted = next
}

internal fun BrowserModel.detach(id: String, profile: String?) {
    val view = views[id] ?: return
    stopTranslation(id)
    lifecycle.detached(id)
    if (profile == null) {
        views.remove(id)
        view.onEvent = null
        // Don't recreate a session just invalidated by moving this tab to a different Space.
        if (app.tabSpaces[id] == null || app.tabSpaces[id] == view.profile) view.saveState()
        (view.parent as? android.view.ViewGroup)?.removeView(view)
        view.dispose()
    }
    if (selection?.tabId == id) selection = null
    navigation.remove(id)
    failures.remove(id)
    timing.remove(id)
    colorJobs.remove(id)?.cancel()
    if (media.remove(id) != null) updateMediaSession()
    dropRequests(id)
    // Move and Undo keep the tab ID, but the replacement engine tab belongs to a new profile.
    if (profile != null) {
        val address = app.allTabs.firstOrNull { it.id == id }?.url
        view.profile = profile
        view.loadInitial(address)
    }
}

internal fun BrowserModel.dispose() {
    closeAllPages()
    scope.cancel()
    lifecycle.dispose()
}

/**
 * Deletes the pictures and the saved page states of tabs that are gone from the tabs and the archive both. Done as Bay
 * starts, while no private tab is open. When the tabs couldn't be read, everything stays.
 */
internal fun BrowserModel.sweepClosedTabs() {
    if (app.store.loadOutcome() is LoadOutcome.Unreadable) return
    val kept = app.allTabs + app.spaces.flatMap { space -> app.store.archive(space.id).map { it.tab } }
    scope.launch(Dispatchers.IO) {
        Engine.pruneSnapshots(context, kept.mapNotNull { it.snapshot })
        Engine.pruneTabStates(context, kept.map { it.id })
    }
}

/** Takes every page view off the screen and forgets what they reported, for clearing browsing data. */
internal fun BrowserModel.closeAllPages() {
    closed = null
    lifecycle.clear()
    privateHistory.clear()
    parkedPreviews.values.forEach { it.cancel() }
    parkedPreviews.clear()
    overlay = Overlay.NONE
    panel = null
    requests.clear()
    views.values.forEach { view ->
        view.onEvent = null
        (view.parent as? android.view.ViewGroup)?.removeView(view)
        view.dispose()
    }
    translations.clear()
    views.clear()
    navigation.clear()
    timing.clear()
    visited.clear()
    media.clear()
    pageColors.clear()
    pageBottomColors.clear()
    failures.clear()
    mounted = emptyList()
    Engine.setMediaSession(context, null, "", false)
}

internal fun BrowserModel.navigate(tabId: String, url: String) {
    // The sleeping tab must open the requested URL instead of its last saved page.
    if (views[tabId] == null) {
        privateHistory.remove(tabId)
        Engine.discardTabState(context, tabId)
    }
    app.dispatch(Action.UpdateTab(tabId, TabUpdate(url, null, null, null, null)))
    views[tabId]?.let { runCatching { it.load(url) } }
    refreshMounted()
}

/** Takes the tab's picture for the switcher now. Private tabs and failed pages keep none. */
internal fun BrowserModel.capture(tabId: String) {
    captureAsync(tabId)
}

/** The tab's picture as it comes in (its file's address), or null when it keeps none. */
internal fun BrowserModel.captureAsync(tabId: String): kotlinx.coroutines.Deferred<String?>? {
    val view = views[tabId] ?: return null
    val space = app.allTabs.firstOrNull { it.id == tabId && !it.private }?.spaceId ?: return null
    if (tabId in failed || space != view.profile || view.interrupted) return null
    return scope.async {
        snapshots.withLock {
            if (view.interrupted || views[tabId] !== view || view.profile != space) return@async null
            val uri = runCatching { view.snapshot() }.getOrNull() ?: return@async null
            // The image belongs to the original sign-in, even if the tab moved during capture.
            if (view.interrupted || views[tabId] !== view || view.profile != space ||
                app.allTabs.none { it.id == tabId && it.spaceId == space && !it.private }) return@async null
            app.dispatch(Action.UpdateTab(tabId, TabUpdate(null, null, null, null, uri)))
            uri
        }
    }
}

/**
 * Another side's tab came on screen. One that wasn't kept loaded shows its picture until its page has drawn, as a
 * swiped-to tab's does; started from nothing, it showed white for a moment before its page came. A loaded page
 * shows at once, so it needs none.
 */
internal fun BrowserModel.coverPage() {
    val tab = activeTab
    if (overlay == Overlay.NONE && tab != null && tab.url.isNotEmpty() && (tab.id !in views || requests.asks(tab.id))) tabSwipe.cover(tab) else tabSwipe.reset()
}

internal fun BrowserModel.isPrivate(tabId: String): Boolean = app.allTabs.firstOrNull { it.id == tabId }?.private == true

internal fun BrowserModel.retry() {
    val current = failures.remove(app.activeTabId) ?: return
    navigate(current.tabId, current.url)
}

internal val BrowserModel.activeView: BayEngineView? get() = views[app.activeTabId]

internal val BrowserModel.backStep: BackStep?
    get() = backStep(overlay, find != null, picking != null, tabChoicesLocked, canReturnToFolder || (hasPage && activeNavigation.canGoBack))

/** System Back, with nothing over the browser to take it. */
internal fun BrowserModel.back() {
    when (backStep) {
        BackStep.SEARCH -> dismissSearch()
        BackStep.TABS -> leaveTabs()
        BackStep.FIND -> endFind()
        BackStep.PICKER -> endPicking()
        BackStep.PAGE -> goBack()
        null -> Unit
    }
}

/** Out of the tab view to the tab it came from: its card grows back into the page when it's in view. */
internal fun BrowserModel.leaveTabs() {
    if (lift.moving) return lift.close()
    // Private opened over a space's tab view, or one with no tab to go to, gives way to the space again.
    if (inPrivate && (privateOver || activeTab == null)) return leavePrivate()
    val tab = activeTab
    val frame = tab?.let { cardPlaces[it.id] }
    if (tab != null && frame != null) pick(tab, frame) else didSelectTab()
}

internal fun BrowserModel.goBack() {
    val origin = folderOrigin
    if (origin == null || !canReturnToFolder) {
        activeView?.goBack()
        return
    }
    folderOrigin = null
    if (origin.bookmarks) openLibrary() else overlay = Overlay.TABS
}

internal fun BrowserModel.goForward() = activeView?.goForward()

internal fun BrowserModel.reload() {
    if (lifecycle.renderer != null) {
        // A fresh address load can never resubmit the previous document's POST body.
        activeTab?.takeIf { isWebUrl(it.url) }?.let { navigate(it.id, it.url) }
    } else activeView?.reload()
}

internal fun BrowserModel.repairReload() = activeView?.reloadWithoutCache()

internal fun BrowserModel.resetPagePermissions() = activeView?.resetPagePermissions()

internal fun BrowserModel.clearSiteData(url: String, tabId: String, space: String) {
    val view = activeView ?: return
    fun current() = activeView === view && app.activeTabId == tabId && activeUrl == url && activeTab?.spaceId == space
    if (!current()) return
    scope.launch {
        if (!current()) return@launch
        app.store.clearIconChecks()
        val result = runCatching { view.runScript(PageScript.CLEAR_SITE_DATA, mapOf("url" to url)) }.getOrNull()
        if (!current()) return@launch
        if (result != "true") showToast(strings.t("site.repair.incomplete"))
        // A rejected script or mismatched document must never reload a new page.
        if (result == "true" || result == "false") view.reloadWithoutCache()
    }
}

internal fun BrowserModel.stop() = activeView?.stop()

/** The page showing is pinned in its space, either way. */
internal val BrowserModel.isPinned: Boolean
    get() = activeTab?.let(::pinFor) != null

internal val BrowserModel.isBookmarked: Boolean
    get() {
        val url = activeTab?.url
        return !url.isNullOrEmpty() && app.store.isBookmarked(app.activeSpaceId, url)
    }

/**
 * The page menu's Pin: unpins a pinned page; otherwise pins it as an Essential, or, when the space has folders, offers
 * the ways to pin it.
 */
internal fun BrowserModel.togglePin() {
    val tab = activeTab?.takeUnless { it.private } ?: return
    val pin = pinFor(tab)
    when {
        pin != null -> unpin(pin)
        app.folders.isNotEmpty() -> showPinMenu(tab)
        else -> {
            editTabs(Action.PinTabs(listOf(tab.id), listOf(UUID.randomUUID().toString()), PinKind.ESSENTIAL, null, null, false), strings.t("toast.pinned"))
        }
    }
}

internal fun BrowserModel.toggleBookmark() {
    val tab = activeTab?.takeIf { it.url.isNotEmpty() } ?: return
    val bookmarked = isBookmarked
    val bookmark = BookmarkNode.Url(UUID.randomUUID().toString(), "bookmarks", tab.title.ifEmpty { tab.url }, tab.url, AppModel.now())
    app.dispatch(Action.ToggleBookmark(app.activeSpaceId, bookmark))
    if (bookmarked) {
        showToast(strings.t("toast.unbookmarked"))
    } else {
        showToast(strings.t("toast.bookmarked"), strings.t("toast.showBookmarks")) { openLibrary() }
    }
}

internal fun BrowserModel.share() = share(activeUrl)

/** Shares a page address (a link's, an image's) through the system's share sheet. */
internal fun BrowserModel.share(address: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, cleanUrl(address))
    context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

internal fun BrowserModel.copyLink() = copyAddress(activeUrl)

/** Android 13+ confirms copies itself with the system's clipboard preview. */
internal fun BrowserModel.copyAddress(address: String) {
    copy(cleanUrl(address))
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) showToast(strings.t("toast.linkCopied"))
}

/** Saves a web image to Downloads. */
internal fun BrowserModel.saveImage(address: String) {
    val tab = activeTab ?: return
    scope.launch {
        runCatching { Engine.saveImage(context, address, tab.spaceId, tab.private) }
            .onSuccess { showToast(strings.t("toast.savedToDownloads")) }
            .onFailure { showToast(strings.t("toast.imageNotSaved")) }
    }
}

/** Copies without a word, where the screen says so itself. */
internal fun BrowserModel.copy(text: String) {
    clipboard?.setPrimaryClip(ClipData.newPlainText(null, text))
}

/** A changed preference or site setting reaches the open pages at once. */
internal fun BrowserModel.preferencesChanged() {
    for ((id, view) in views) {
        val url = pageUrl(id)
        configure(view, url)
        applyTweaks(id, url)
    }
    applyBlockingPauses()
}

/** The address a tab's page shows: where it navigated, else the tab's saved one. */
internal fun BrowserModel.pageUrl(tabId: String): String = navigation[tabId]?.url ?: app.tabs.firstOrNull { it.id == tabId }?.url.orEmpty()

/** The page view's settings for the page it shows: its site's desktop mode and swipe, and Bay's own choices. */
internal fun BrowserModel.configure(view: BayEngineView, url: String) {
    val preferences = app.preferences
    val setting = if (url.isEmpty()) null else app.store.siteSetting(url)
    view.desktopMode = setting?.desktopMode == true
    view.forceDark = setting?.forceDark == true
    view.swipeMode = (setting?.swipe ?: preferences.swipeToNavigate).name.lowercase()
    view.pullToRefreshEnabled = preferences.pullToRefresh
    view.appLinks = preferences.appLinks.name.lowercase()
    // A fullscreen site has no bar over it.
    view.barHeight = if (setting?.fullscreen == true) 0 else barCover
    view.barMinHeight = if (setting?.fullscreen == true) 0 else minimumCover
}

/** Bay's page zoom (the site's own first) and the AMP swap, on the page a tab shows. */
internal fun BrowserModel.applyTweaks(tabId: String, url: String) {
    val view = views[tabId] ?: return
    if (!isWebUrl(url)) return
    val zoom = app.store.siteSetting(url).textSize ?: app.preferences.textSize
    val skipAmp = app.preferences.skipAmp && ampLeft[tabId]?.contains(url) != true
    scope.launch {
        val result = runCatching { view.runScript(PageScript.PAGE_TWEAKS, mapOf("textSize" to zoom, "skipAmp" to skipAmp)) }.getOrNull()
        if (result == "\"amp\"") ampLeft.getOrPut(tabId) { HashSet() } += url
    }
    applyFont(tabId, view, url)
}

/** The site's font (else the one for all websites) on the page a tab shows; nothing to do for the site's own. */
private fun BrowserModel.applyFont(tabId: String, view: BayEngineView, url: String) {
    val face = siteFontFace(app.store.siteFont(url))
    if (face.family.isEmpty() && tabId !in fontedTabs) return
    if (face.family.isEmpty()) fontedTabs -= tabId else fontedTabs += tabId
    scope.launch {
        val faces = withContext(Dispatchers.IO) {
            face.files.mapNotNull { file ->
                val data = fontFiles[file.file] ?: runCatching {
                    Base64.encodeToString(context.assets.open(file.file).use { it.readBytes() }, Base64.NO_WRAP)
                }.getOrNull()?.also { fontFiles[file.file] = it }
                data?.let { mapOf("data" to it, "italic" to file.italic, "weight" to file.weight) }
            }
        }
        val result = runCatching { view.runScript(PageScript.PAGE_FONT, mapOf("family" to face.family, "faces" to faces)) }.getOrNull()
        if (result == "\"blocked\"") {
            if (tabId !in fontBlocked) fontBlocked += tabId
        } else if (result != null) {
            fontBlocked -= tabId
        }
    }
}
