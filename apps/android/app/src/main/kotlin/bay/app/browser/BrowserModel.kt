package bay.app.browser

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal
import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.app.AppModel
import bay.app.BlockerStatus
import bay.app.Strings
import bay.app.isLight
import bay.core.Action
import bay.core.BayCommand
import bay.core.BookmarkNode
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserFolder
import bay.core.BrowserTab
import bay.core.DownloadEvent
import bay.core.DownloadEventState
import bay.core.DownloadItem
import bay.core.ImportCounts
import bay.core.ImportChoice
import bay.core.ChosenExport
import bay.core.ImportedTab
import bay.core.DownloadState
import bay.core.MediaReport
import bay.core.NavigationReport
import bay.core.PinKind
import bay.core.InspectedElement
import bay.core.PickedElement
import bay.core.PinnedSite
import bay.core.ReaderSettings
import bay.core.ReaderSettingsInput
import bay.core.ScriptTiming
import bay.core.SearchEngine
import bay.core.SiteFont
import bay.core.SiteSetting
import bay.core.SiteSettingInput
import bay.core.SpaceColor
import bay.core.TabClose
import bay.core.TabUpdate
import bay.core.TipId
import bay.core.bayCommand
import bay.core.cleanUrl
import bay.core.incomingLink
import bay.core.initialTiming
import bay.core.isWebUrl
import kotlinx.coroutines.flow.drop
import androidx.compose.runtime.snapshotFlow
import bay.core.youtubeSelectors
import bay.core.opensWhenFinished
import bay.core.parseInspectedElement
import bay.core.parseMediaMessage
import bay.core.parsePickedMessage
import bay.core.saveElementRule
import bay.core.readerVariables
import bay.core.scriptsFor
import bay.core.SelectedAddress
import bay.core.parsePageSelection
import bay.core.selectedAddress
import bay.core.searchUrl
import bay.core.PasteAction
import bay.core.classifyPaste
import bay.core.searchEngine
import bay.core.siteFontFace
import bay.core.siteHost
import bay.engine.BayEngineView
import bay.engine.Engine
import bay.engine.EngineEvent
import bay.engine.MediaControl
import bay.engine.NavigationState
import bay.engine.PageRequest
import bay.engine.PageScript
import bay.engine.runScript
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.async
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import bay.design.Space
import bay.design.style

/** What a search opens: a page, an open tab, or a tab back from the archive. */
sealed interface OpenTarget {
    data class Url(val url: String) : OpenTarget

    data class Tab(val id: String) : OpenTarget

    data class Archived(val id: String) : OpenTarget
}

enum class Overlay { NONE, SEARCH, TABS }

/** The sheet open over the browser. */
enum class Panel { TRANSLATION, PAGE, SPACE_OVERVIEW, SPACE_EDIT, HISTORY, SAVE, DOWNLOADS, SITE_SETTINGS, LINK, PIN, REQUEST, READER, INSPECT, IMPORT }

/** What the element picker does with a tap on the page: hide the element, or describe it. */
enum class PickMode { HIDE, INSPECT }

/** Ad and tracker blocking on the page showing: on, paused for its site, off for this visit only, or off in Settings. */
enum class PageBlocking { ON, PAUSED, RESTORED, OFF }

/** Find on page: the words, what the page found for them (`count` null before the first search ends), the match shown. */
data class FindState(
    val query: String = "",
    val matchCase: Boolean = false,
    val wholeWords: Boolean = false,
    val count: Int? = null,
    val index: Int = -1,
    val reportedMatch: Boolean = false,
)

/** A card growing into its page: the tab and where its card sat on screen, in pixels. */
data class Zoom(val tab: BrowserTab, val frame: androidx.compose.ui.geometry.Rect)

/**
 * A short notice at the top of the screen, under the status bar: the space just switched to, where a bookmark went.
 * Tapping it does `action`, when it has one.
 */
data class TopNote(val id: Long, val text: String, val space: BrowserSpace? = null, val action: (() -> Unit)? = null)

/** One short message above the bar; a newer one replaces it. One with an action (Undo) stays longer. */
/** A short message above the bar; a reading tool's notice (Inspect, Reader, the element picker) has its own id. */
data class ToastMessage(val id: Long, val text: String, val actionLabel: String? = null, val action: (() -> Unit)? = null, val notice: Boolean = false, val editor: Panel? = null)

/** What a tab's media last reported, and when. */
data class TabMedia(val report: MediaReport, val at: Long)

/** A page that failed to load, while its tab shows. */
data class PageFailure(val tabId: String, val url: String, val message: String, val code: String)

/**
 * The browser screen's state over the store: which pages are loaded, what each reports, and what is over them. Every
 * change to tabs goes through the core's store.
 */
class BrowserModel(private val context: Context, val app: AppModel, private val strings: Strings) {
    var overlay by mutableStateOf(Overlay.NONE)

    private var panelState by mutableStateOf<Panel?>(null)

    var panel: Panel?
        get() = panelState
        set(value) {
            val before = panelState
            panelState = value
            // The list shows them all, so none is news any more.
            if (value == Panel.DOWNLOADS) freshDownloads = emptySet()
            if (before == Panel.LINK && value != Panel.LINK) {
                link = null
                preview?.let { page ->
                    preview = null
                    page.cancel()
                    if (!page.parent.private) app.telemetry.browserAction(BrowserAction.PREVIEW_DISMISSED, AppModel.now())
                }
            }
            // The prompts sheet swiped away (or covered by another): the page's question is cancelled.
            if (before == Panel.REQUEST && value != Panel.REQUEST && requests.shown != null) answerPageRequest(false)
            // Inspect's details closed: the picker stays on, ready for the next tap.
            if (before == Panel.INSPECT && value != Panel.INSPECT) inspected = null
            if (before == Panel.TRANSLATION && value != Panel.TRANSLATION && translations[app.activeTabId]?.running != true) {
                stopTranslation(app.activeTabId)
            }
            if (before == Panel.DOWNLOADS && value != Panel.DOWNLOADS) focusedDownload = null
        }

    /** What pages asked and wait on; the prompts sheet shows them while their tab is on screen. */
    internal val requests = RequestQueue()

    /** The pinned or bookmarked folder peeked into, in its own sheet. */
    internal var folderPreview by mutableStateOf<FolderPreview?>(null)

    /** A sheet is open over the browser, which steps back behind it. */
    val sheetOpen: Boolean get() = organizer.task != null || panel != null || folderPreview != null

    /** The element picker on the page showing, while it runs. */
    var picking by mutableStateOf<PickMode?>(null)
        private set

    /** What the picker selected last. */
    var picked by mutableStateOf<PickedElement?>(null)
        private set

    var editingLayout by mutableStateOf(false)
        private set
    var previewRule by mutableStateOf<String?>(null)
        private set
    var previewPaused by mutableStateOf(false)
        private set
    var elementUndo by mutableStateOf<List<List<String>>>(emptyList())
        private set
    private var pickerRevision = 0

    /** What Inspect read about the picked element. */
    var inspected by mutableStateOf<InspectedElement?>(null)
        private set

    /** Private tabs' hidden elements, by tab and host: kept in memory only, and gone with the tab. */
    private val privateRules = mutableStateMapOf<String, Map<String, List<String>>>()

    /** The download the toast above the bar shows: the latest one, until six seconds after it settles. */
    var downloadToastId by mutableStateOf<String?>(null)
        private set
    private var downloadToastTimer: Job? = null

    /** Files saved since the downloads were last looked at, for the dot on the bar's menu. */
    private var freshDownloads by mutableStateOf(emptySet<String>())

    /** What the bar's menu button shows of the downloads on this side: private files only while a private tab shows. */
    internal val downloadMark: DownloadMark?
        get() {
            if (tabChoicesLocked) return null
            val privately = activeTab?.private == true
            return downloadMark(app.downloads.filter { it.private == privately }, freshDownloads)
        }

    fun dismissDownload() {
        downloadToastTimer?.cancel()
        downloadToastId = null
    }

    var focusedDownload by mutableStateOf<String?>(null)
        private set
    private var downloadCue: String? = null

    fun showDownload(id: String) {
        focusedDownload = id
        panel = Panel.DOWNLOADS
    }

    /** Consume at presentation, so progress ticks and remounting the toast never replay a flight. */
    fun takeDownloadCue(item: DownloadItem): Boolean {
        if (downloadCue != item.id) return false
        downloadCue = null
        if (item.state != DownloadState.DOWNLOADING && item.state != DownloadState.FINISHED) return false
        if (!item.private) app.telemetry.browserAction(BrowserAction.DOWNLOAD_CUE, AppModel.now())
        return true
    }

    /** The tab whose page Reader is showing; a new page in it, or another tab, ends Reader. */
    var readerTab by mutableStateOf<String?>(null)
        private set

    /** The address Reader last opened by itself on (a site that keeps Reader on), so coming back stays quiet. */
    private var autoReaderUrl: String? = null

    internal val organizer = TabOrganizer(this, strings)

    /** The tab whose card was held, for the pin sheet. */
    var pinTab by mutableStateOf<BrowserTab?>(null)
        private set

    var zoom by mutableStateOf<Zoom?>(null)
        private set

    var toast by mutableStateOf<ToastMessage?>(null)
        private set
    var topNote by mutableStateOf<TopNote?>(null)
        private set
    private var topNoteTimer: Job? = null
    /** The bookmarks drawer is out, opened on `drawerFolder` when it has one. */
    var drawerOpen by mutableStateOf(false)
        private set
    var drawerFolder: String? = null
        private set
    /** The drawer shows the space's archived tabs instead of its bookmarks. */
    var drawerArchive by mutableStateOf(false)

    /** Chromium moves the viewport. Compose removes the controls when the scroll is deliberate. */
    private val readingBar = ReadingBar()
    private val barHidden get() = readingBar.hidden
    val barProgress get() = readingBar.progress
    private var barCover = 0
    private var minimumCover = 0

    /** The bar brought back for a moment on a site set to Always fullscreen, by a tap on the bottom edge. */
    var peeking by mutableStateOf(false)
        private set
    private var peekJob: Job? = null

    /** The page showing is on a site set to Always fullscreen, with nothing over it: no bar, no status bar. */
    val fullscreen: Boolean
        get() = hasPage && overlay == Overlay.NONE && panel == null && find == null && !drawerOpen && !peeking &&
            app.preferences.siteSettings[siteHost(activeUrl)]?.fullscreen == true

    /** The screen's layout of the bar: each page leaves that much room for it at its bottom while it shows. */
    fun barCoverChanged(pixels: Int, minimum: Int) {
        if (barCover == pixels && minimumCover == minimum) return
        barCover = pixels
        minimumCover = minimum
        if (minimum == pixels) readingBar.show()
        for ((id, view) in views) configure(view, pageUrl(id))
    }

    fun showBar() {
        views[app.activeTabId]?.showBar()
        readingBar.show()
    }

    fun peekBar() {
        peeking = true
        readingBar.show()
        peekJob?.cancel()
        peekJob = scope.launch {
            delay(4_000)
            peeking = false
        }
    }

    /** Media playing (or paused) in each tab, as its page reports it. */
    val media = mutableStateMapOf<String, TabMedia>()

    /** Private tabs are covered once Bay has been in the background, until the owner unlocks them. */
    var locked by mutableStateOf(false)
        private set

    private var toastTimer: Job? = null

    /** Tabs stopped from the mini player or the system's controls: the pause report that follows stays out. */
    private val stopped = HashSet<String>()

    /** The search was started for a new tab (from the switcher or the bar) rather than for the page on screen. */
    var searchInNewTab by mutableStateOf(false)
        private set

    /** The page a new tab's search opened over, so it stays where it is, frosted behind. */
    var searchOverPage by mutableStateOf<BrowserTab?>(null)
        private set

    /** The search came up on a new tab swiped in past the last one: it isn't made until the search goes somewhere. */
    var searchSwipedIn by mutableStateOf(false)
        private set

    /** The search sheet is about the page on screen (editing its address, or from its bar), so the page stays behind it. */
    val searchKeepsPage get() = !searchInNewTab || searchOverPage != null
    var searchPrivately by mutableStateOf(false)

    /** The search card should listen as it opens: the widget's microphone (C7). The card turns it off as it starts. */
    var searchListening by mutableStateOf(false)

    /** What each loaded page last reported. */
    val navigation = mutableStateMapOf<String, NavigationState>()
    private val failures = mutableStateMapOf<String, PageFailure>()
    val failure: PageFailure? get() = failures[app.activeTabId]

    /** The loaded pages, the one showing first. */
    var mounted by mutableStateOf(emptyList<String>())
        private set

    /** The colour at the top of each page, for the strip behind the status bar ([r, g, b]); absent when it has none. */
    val pageColors = mutableStateMapOf<String, List<Double>>()

    /** The colour along each page's bottom edge, for the room under it behind the bar, which the bar takes its look from. */
    val pageBottomColors = mutableStateMapOf<String, List<Double>>()

    /**
     * A page colour as the page shows it: on a site with Force dark, Blink draws a light page dark, which the page's own
     * styles (what the colour is read from) don't say.
     */
    fun shownColor(rgb: List<Double>?): List<Double>? {
        if (app.preferences.siteSettings[siteHost(activeUrl)]?.forceDark != true) return rgb
        if (rgb == null || rgb.size < 3) return listOf(18.0, 18.0, 18.0)
        val light = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255
        return if (light > 0.5) rgb.map { 255 - it } else rgb
    }

    /** The page is on screen: not under the tab view or Settings. */
    val pageShows: Boolean get() = hasPage && overlay != Overlay.TABS && !covered

    /** The colours the page shows along its top and its foot, while it's on screen and they're known. */
    val topColor get() = if (pageShows) pageColor(shownColor(pageColors[app.activeTabId])) else null
    val bottomColor get() = if (pageShows) pageColor(shownColor(pageBottomColors[app.activeTabId] ?: pageColors[app.activeTabId])) else null

    /** Search opened over a dark page is dark too, so the sheet doesn't glare over it. */
    val searchOverDark get() = searchKeepsPage && topColor?.isLight() == false

    /** Find on page, while it is open over the page showing. */
    var find by mutableStateOf<FindState?>(null)
        private set

    /** What the blocker stopped on each page, where the engine counts it. */
    val blocked = mutableStateMapOf<String, Int>()

    /** A site shown without blocking until its tab leaves it. */
    var restoredHost by mutableStateOf<String?>(null)
        private set

    /** The link (or bare image) a long press on the page showing opened the link menu for. */
    var link by mutableStateOf<EngineEvent.LinkPress?>(null)
        private set
    // The oldest parked page is released first. These views never enter saved state or the tab list.
    private val parkedPreviews = LinkedHashMap<String, LinkPreview>()
    private var previewForeground = true
    var preview by mutableStateOf<LinkPreview?>(null)
        private set

    /** AMP pages each tab already left for their publisher's page. One that comes back stays, so the two never bounce. */
    private val ampLeft = HashMap<String, MutableSet<String>>()
    private var findTimer: Job? = null

    private val views = HashMap<String, BayEngineView>()
    private val visited = HashMap<String, String>()
    private val timing = HashMap<String, ScriptTiming>()
    private val failed = HashSet<String>()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val snapshots = Mutex()
    private val privateHistory = mutableMapOf<String, String>()
    internal val lifecycle = TabLifecycle(
        context, this, scope, views, capture = { id ->
            kotlinx.coroutines.withTimeoutOrNull(1_000) { captureAsync(id)?.await() }
        },
        release = { id ->
            views[id]?.takePrivateHistory()?.let { privateHistory[id] = it }
            detach(id, null)
            mounted = mounted - id
        },
    )

    init {
        app.mediaControl = ::mediaControl
        app.downloadUpdated = ::downloadUpdated
        val owner = java.lang.ref.WeakReference(this)
        Engine.checkDownload = { url, profile, private, decide ->
            owner.get()?.checkDownload(url, profile, private, decide) ?: decide(true)
        }
        // A change to Settings > YouTube reaches the YouTube pages already open.
        scope.launch { snapshotFlow { app.preferences.youtube }.drop(1).collect { applyHiddenToOpenPages() } }
    }

    val activeTab: BrowserTab? get() = app.tabs.firstOrNull { it.id == app.activeTabId }

    /** The tab showing has a page; otherwise the start page shows. */
    val hasPage: Boolean get() = !activeTab?.url.isNullOrEmpty()

    val activeNavigation: NavigationState get() = navigation[app.activeTabId] ?: NavigationState.EMPTY

    data class PageSelection(val tabId: String, val text: String, val address: SelectedAddress?)

    var selection by mutableStateOf<PageSelection?>(null)

    fun useSelection(value: PageSelection, search: Boolean = false) {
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

    fun previewSelection(value: PageSelection) {
        val tab = activeTab?.takeIf { it.id == value.tabId } ?: return
        val address = value.address ?: return
        selection = null
        if (!tab.private) app.telemetry.browserAction(BrowserAction.SELECTION_PREVIEW, AppModel.now())
        showLinkMenu(EngineEvent.LinkPress(address.url, address.host, null, null, false))
    }

    /** The tab button keeps the live page with its parent. Close and swipe down still discard it. */
    fun showTabsFromPreview() {
        if (panel != Panel.LINK || preview == null || preview?.adoption != null) return
        overlay = Overlay.TABS
        parkPreview()
    }

    private fun parkPreview() {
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

    fun returnToPreviews() {
        previewForeground = true
        resumePreview()
    }

    fun resumePreview() {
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

    private fun showLinkMenu(press: EngineEvent.LinkPress) {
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

    fun keepPreview(background: Boolean) {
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

    private fun adoptPreview(page: LinkPreview, background: Boolean) {
        val tab = blankTab(page.parent.spaceId, page.address, page.parent.private)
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

    fun copySelection(value: PageSelection) {
        if (value.tabId != app.activeTabId) return
        selection = null
        copy(value.text)
    }

    val engine: SearchEngine get() = searchEngine(app.preferences.searchEngineId, app.preferences.customSearchUrl)

    /** The page view for a tab, made the first time it is shown and kept while it stays loaded. */
    fun view(tab: BrowserTab): BayEngineView = views.getOrPut(tab.id) {
        BayEngineView(context).apply {
            // Off screen until the page host shows it: a view made active by default takes the window's one compositor
            // when its tab is created, so a tab restored behind a link opened at launch drew over nothing and the link's
            // page stayed blank.
            isActive = false
            isPrivate = tab.private
            profile = tab.spaceId
            if (tab.private) privateHistory = this@BrowserModel.privateHistory.remove(tab.id)
            else stateKey = tab.id
            onEvent = { event -> receive(tab.id, event) }
            configure(this, tab.url)
            loadInitial(tab.url.ifEmpty { null })
        }
    }

    /** Keep the visible page first and release closed tabs separately from scheduled sleep. */
    fun refreshMounted() {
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

    private fun detach(id: String, profile: String?) {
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

    fun dispose() {
        closeAllPages()
        scope.cancel()
        lifecycle.dispose()
    }

    /** A screen of its own (Settings) is over the browser: no page is active. */
    var covered by mutableStateOf(false)

    /** Takes every page view off the screen and forgets what they reported, for clearing browsing data. */
    fun closeAllPages() {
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

    // Actions

    fun search(inNewTab: Boolean, privately: Boolean = false) {
        // A fresh picture of the page, drawn blurred behind the search sheet.
        if (!inNewTab && hasPage) capture(app.activeTabId)
        searchInNewTab = inNewTab
        searchPrivately = privately
        searchOverPage = null
        searchSwipedIn = false
        overlay = Overlay.SEARCH
    }

    /** Counts what's done with the bar, never from a private tab. */
    private fun countBar(action: BrowserAction, privately: Boolean = activeTab?.private == true) {
        if (!privately) app.telemetry.browserAction(action, AppModel.now())
    }

    /** The address tapped: this tab's own, to edit. Going somewhere stays in the tab. */
    fun searchFromBar() {
        if (hasPage) countBar(BrowserAction.ADDRESS_EDIT)
        search(inNewTab = false, privately = activeTab?.private == true)
    }

    fun searchNewTab() = searchNewTab(activeTab?.private == true)

    /** Searches for a new tab, which is made only once the search goes somewhere. A page showing stays behind it. */
    fun searchNewTab(privately: Boolean) {
        countBar(BrowserAction.NEW_TAB_SEARCH, privately || activeTab?.private == true)
        val page = activeTab?.takeIf { hasPage && overlay == Overlay.NONE }
        page?.let { capture(it.id) }
        search(inNewTab = true, privately = privately)
        searchOverPage = page
    }

    /** Swiped past the last tab: a new tab's search, over the start page it would open on. */
    fun swipedToNewTab() {
        search(inNewTab = true, privately = activeTab?.private == true)
        searchSwipedIn = true
    }

    fun tapTabs() {
        countBar(BrowserAction.TABS_TAP)
        showTabs()
    }

    /** The bar dragged up. */
    fun liftBar() {
        app.dispatch(Action.TipSeen(TipId.BAR))
        showTabs()
    }

    /** Opens what's on the clipboard in this tab: an address, or a search for the words. */
    fun pasteAndGo() {
        val tab = activeTab ?: return
        val text = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString() ?: return
        when (val action = classifyPaste(text)) {
            is PasteAction.Go -> navigate(tab.id, action.url)
            is PasteAction.Search -> navigate(tab.id, searchUrl(engine.url, action.query))
            null -> Unit
        }
    }

    private val clipboard get() = context.getSystemService(android.content.ClipboardManager::class.java)

    /** Whether there's text to paste. Only its kind is read, which shows the person no "pasted" notice. */
    val clipboardHasText: Boolean get() = clipboard?.primaryClipDescription?.hasMimeType("text/*") == true

    /** The cards closed last, which can come back until others close. Never a private one. */
    private class Closed(val close: TabClose, val ids: List<String>, val spaceId: String)

    private var closed: Closed? = null

    private val lastClosed get() = closed?.takeIf { it.spaceId == app.activeSpaceId }

    private val lastArchived: String?
        get() = app.store.archive(app.activeSpaceId).maxByOrNull { it.closedAt }?.tab?.id

    val canReopen: Boolean get() = lastClosed != null || lastArchived != null

    /** Shows the space's tab closed last again: one just closed goes back to its place, an older one is in the archive. */
    fun reopenClosed() {
        val last = lastClosed ?: return lastArchived?.let(::restoreArchived) ?: Unit
        undoClose(last.close)
        last.ids.firstOrNull { id -> app.allTabs.any { it.id == id } }?.let(::activate)
    }

    private fun undoClose(close: TabClose) {
        if (closed?.close === close) closed = null
        app.undoClose(close)
        refreshMounted()
    }

    /** The menu a held button of the bar has up. */
    internal val holdMenu = HoldMenu()

    /**
     * Answers a link from another app or a `bay://` command from a shortcut or the widget (B9, B15), over whatever is
     * up: a page opens in the blank tab showing or a new one; a command opens a fresh tab, a private one, or the search
     * card over the tab showing. False, and nothing changes, for anything else.
     */
    fun openIncoming(value: String): Boolean {
        val command = bayCommand(value)
        // The page a link opens; a command opens none.
        val url = if (command == null) incomingLink(value) ?: return false else ""
        shelveRequest()
        panel = null
        link = null
        overlay = Overlay.NONE
        when (command) {
            BayCommand.SEARCH, BayCommand.VOICE -> {
                // The widget's search is a new search, so it doesn't take the page over: a new tab, as from the bar.
                search(inNewTab = hasPage)
                searchListening = command == BayCommand.VOICE
            }
            BayCommand.NEW_TAB, BayCommand.PRIVATE_TAB -> openTab("", privately = command == BayCommand.PRIVATE_TAB)
            null -> {
                // External URLs have no private opener. Never reuse a private blank tab.
                openPageLink(url, activeTab?.takeUnless { it.private }, reuseBlank = true)
            }
        }
        return true
    }

    /** Search closes without having gone anywhere. A command run from it (`used`) isn't that. */
    fun dismissSearch(used: Boolean = false) {
        if (overlay == Overlay.SEARCH && !used && !searchInNewTab && hasPage) countBar(BrowserAction.ADDRESS_DISMISSED, searchPrivately || activeTab?.private == true)
        overlay = Overlay.NONE
        if (searchSwipedIn) {
            searchSwipedIn = false
            tabSwipe.leaveNew()
        }
    }

    fun open(target: OpenTarget, privately: Boolean) {
        overlay = Overlay.NONE
        searchSwipedIn = false
        when (target) {
            is OpenTarget.Tab -> activate(target.id)
            is OpenTarget.Archived -> restore(target.id)
            is OpenTarget.Url -> {
                // The tab showing takes the page unless the search was for a new tab, or private mode changed.
                val active = activeTab
                if (active != null && (!searchInNewTab || !hasPage) && active.private == privately) {
                    navigate(active.id, target.url)
                    return
                }
                val emptyTab = if (hasPage) null else active?.id
                openTab(target.url, privately)
                emptyTab?.let(::close)
            }
        }
    }

    fun navigate(tabId: String, url: String) {
        app.dispatch(Action.UpdateTab(tabId, TabUpdate(url, null, null, null, null)))
        views[tabId]?.let { runCatching { it.load(url) } }
        refreshMounted()
    }

    fun activate(id: String) {
        if (id != app.activeTabId) leaveCurrentTab()
        app.dispatch(Action.ActivateTab(id, AppModel.now()))
        didSelectTab()
    }

    val tabChoicesLocked: Boolean get() = locked && activeTab?.private == true

    /** The hold snapshots these IDs once. Reading the list never creates an engine view. */
    val recentChoices: List<BrowserTab>
        get() {
            val active = activeTab ?: return emptyList()
            if (tabChoicesLocked) return emptyList()
            return app.tabs.filter { it.id != active.id && it.private == active.private && it.url.isNotEmpty() }
                .sortedByDescending { it.lastVisit }
        }

    fun pickRecent(id: String) {
        val tab = recentChoices.firstOrNull { it.id == id } ?: return
        if (overlay == Overlay.NONE) capture(app.activeTabId)
        if (tab.snapshot != null) tabSwipe.cover(tab)
        activate(id)
        if (activeTab?.private == false) {
            app.telemetry.browserAction(bay.core.BrowserAction.RECENT_TAB_PICKED, AppModel.now())
        }
    }

    fun jumpTab(forward: Boolean) {
        if (tabChoicesLocked || !app.store.canJumpTab(forward)) return
        if (overlay == Overlay.NONE) capture(app.activeTabId)
        leaveCurrentTab()
        if (!app.jumpTab(forward)) return
        activeTab?.takeIf { it.snapshot != null }?.let { tabSwipe.cover(it) }
        didSelectTab()
        if (activeTab?.private == false) {
            app.telemetry.browserAction(bay.core.BrowserAction.TAB_JUMP, AppModel.now())
        }
    }

    private fun leaveCurrentTab() {
        endFind()
        readerTab = null
        if (picking != null) endPicking()
    }

    private fun didSelectTab() {
        overlay = Overlay.NONE
        showBar()
        refreshMounted()
    }

    /** A peer can leave while its choices are expanded. Recheck the active space before opening. */
    fun openSyncedTab(match: bay.core.SyncedTabMatch, source: bay.core.SyncedTabSource, resume: Boolean = false) {
        val current = app.syncedTabMatches(match.url).firstOrNull { it.url == match.url }
            ?.sources?.firstOrNull { it.deviceId == source.deviceId } ?: return
        val blank = activeTab?.takeIf { !it.private && it.url.isEmpty() }?.id
        val tab = blankTab(app.activeSpaceId, match.url)
        leaveCurrentTab()
        if (!app.dispatch(Action.NewTab(tab, false))) return
        if (resume) app.reading.resumeSynced(tab.spaceId, tab.id, tab.url, tab.private, current.percent)
        blank?.let(::close)
        didSelectTab()
        app.telemetry.browserAction(bay.core.BrowserAction.REMOTE_TAB_OPENED, AppModel.now())
    }

    /** New links only. Restores, duplicates, same-tab loads and live preview promotions retain their own session. */
    fun openPageLink(
        url: String, opener: BrowserTab?, route: Boolean = true, destination: String? = null,
        background: Boolean = false, reuseBlank: Boolean = false,
    ) {
        val privately = opener?.private == true
        val source = opener?.spaceId ?: app.activeSpaceId
        val rule = if (route && !privately) app.store.spaceRoute(url, false)?.spaceId else null
        val target = if (privately) source else destination ?: rule ?: source
        if (app.spaces.none { it.id == target }) return
        if (reuseBlank && opener != null && opener.url.isEmpty() && opener.spaceId == target && !background) {
            navigate(opener.id, url)
            return
        }
        val tab = blankTab(target, url, privately)
        if (!background) leaveCurrentTab()
        if (!app.dispatch(Action.NewTab(tab, background))) return
        if (background) lifecycle.request(tab.id)
        if (background) refreshMounted() else didSelectTab()
        if (!privately && target != source) app.telemetry.browserAction(BrowserAction.SPACE_ROUTE, AppModel.now())
    }

    fun openTab(url: String, privately: Boolean = false, background: Boolean = false) {
        val tab = blankTab(app.activeSpaceId, url, privately)
        if (!app.dispatch(Action.NewTab(tab, background))) return
        if (background) lifecycle.request(tab.id)
        refreshMounted()
    }

    /** Closes a tab into the archive (private tabs are simply gone). A space left without tabs gets a blank one. */
    fun close(id: String) {
        val spaceId = app.allTabs.firstOrNull { it.id == id }?.spaceId ?: app.activeSpaceId
        app.dispatch(Action.CloseTab(id, AppModel.now(), blankTab(spaceId)))
        visited.remove(id)
        refreshMounted()
    }

    /** The toast of a tab archived by swiping back past its first page, which a swipe forward right after undoes. */
    private var swipedAway: Long? = null

    /** A swipe back past the tab's first page archives it (a private tab is gone); one forward right after brings it back. */
    private fun swipedPast(back: Boolean) {
        val tab = activeTab ?: return
        if (back) {
            if (tab.private) discard(tab.id) else archive(tab.id)
            swipedAway = toast?.id
        } else {
            toast?.takeIf { it.id == swipedAway }?.let {
                dismissToast()
                it.action?.invoke()
            }
        }
    }

    fun archive(id: String) = closeCards(listOf(id), archive = true, text = strings.t("toast.tabArchived"))

    fun discard(id: String) = closeCards(listOf(id), archive = false, text = strings.t("toast.tabClosed"))

    private fun closeCards(ids: List<String>, archive: Boolean, text: String) {
        val kept = app.allTabs.filter { it.id in ids && !it.private && it.url.isNotEmpty() }.map { it.id }
        val close = app.closeTabs(ids, blankTab(app.activeSpaceId), archive)
        if (close != null) closed = if (kept.isEmpty()) null else Closed(close, kept, app.activeSpaceId)
        ids.forEach { visited.remove(it) }
        refreshMounted()
        if (close != null) showToast(text, strings.t("toast.undo")) {
            undoClose(close)
        }
    }

    /** Takes a pin away, with a toast to put it back where it was. */
    fun unpin(site: PinnedSite): Boolean =
        editTabs(Action.RemovePin(site.id), strings.t("toast.unpinned"))

    internal fun editTabs(action: Action, message: String): Boolean {
        val edit = app.editTabs(action) ?: return false
        show(ToastMessage(System.nanoTime(), message, strings.t("toast.undo"), action = {
            app.undoTabEdit(edit)
            refreshMounted()
        }, editor = panel))
        return true
    }

    fun reorderTab(id: String, beside: String, after: Boolean) {
        editTabs(Action.ReorderTab(id, beside, after), strings.t("toast.tabMoved"))
    }

    fun showToast(text: String, actionLabel: String? = null, action: (() -> Unit)? = null) = show(ToastMessage(System.nanoTime(), text, actionLabel, action))

    /** A notice at the top of the screen for a moment; one with an action stays a little longer. */
    fun showTopNote(note: TopNote) {
        topNote = note
        topNoteTimer?.cancel()
        topNoteTimer = scope.launch {
            delay(if (note.action == null) 1_400 else 3_000)
            if (topNote?.id == note.id) topNote = null
        }
    }

    fun dismissTopNote() {
        topNote = null
    }

    /** Switches space and says so at the top: for switching from a page, where nothing else shows which space it is. */
    fun switchSpace(id: String, announce: Boolean = true) {
        if (id == app.activeSpaceId) return
        val space = app.spaces.firstOrNull { it.id == id } ?: return
        selectSpace(id)
        // Not where the screen already shows the space (the bookmarks drawer).
        if (announce) showTopNote(TopNote(System.nanoTime(), spaceName(space, strings), space))
    }

    /** Closes Settings when something opens over the page instead (the drawer); Settings sets it. */
    var leaveSettings: () -> Unit = {}

    /** Slides the bookmarks drawer out over the page, with `folder` open in it, or on the space's archive. */
    fun openDrawer(folder: String? = null, archive: Boolean = false) {
        if (covered) leaveSettings()
        panel = null
        drawerFolder = folder
        drawerArchive = archive
        drawerOpen = true
    }

    fun closeDrawer() {
        drawerOpen = false
    }

    /** A reading tool's notice: what Inspect, Reader or the element picker did, or why it couldn't. */
    fun showNotice(text: String) = show(ToastMessage(System.nanoTime(), text, notice = true))

    private fun show(message: ToastMessage) {
        toast = message
        toastTimer?.cancel()
        toastTimer = scope.launch {
            delay(context.messageTime(message.action != null))
            if (toast?.id == message.id) toast = null
        }
    }

    fun dismissToast() {
        toast = null
    }

    // The bar

    /** Sliding the bar sideways between tabs. */
    val tabSwipe = TabSwipe(this)

    /** A swipe along the bar carried the page off to the tab beside it. */
    fun swipedTo(id: String) {
        app.dispatch(Action.TipSeen(TipId.BAR))
        // Left before its page drew, a tab keeps the picture it had.
        if (tabSwipe.cover?.id != app.activeTabId) capture(app.activeTabId)
        activate(id)
    }

    // Media

    /** The tab whose media the mini player shows: the latest playing one that isn't on screen. */
    val player: Pair<BrowserTab, TabMedia>?
        get() {
            val onScreen = if (overlay == Overlay.NONE && hasPage) app.activeTabId else null
            return latestMedia { it.id != onScreen && !(locked && it.private) && keepsPlayer(it.url) }
        }

    /** Media from this site goes on in the mini player once its tab is left (on unless the site turned it off). */
    private fun keepsPlayer(url: String) = app.preferences.siteSettings[siteHost(url)]?.miniPlayer != false

    /** Media left playing in a tab that's no longer showing, from a site with the mini player off, pauses. */
    fun pauseLeftMedia() {
        val onScreen = if (overlay == Overlay.NONE && hasPage) app.activeTabId else null
        val tabs = app.allTabs
        for ((id, state) in media) {
            if (id == onScreen || !state.report.playing) continue
            val tab = tabs.firstOrNull { it.id == id } ?: continue
            if (!keepsPlayer(tab.url)) stopMedia(id)
        }
    }

    private fun latestMedia(include: (BrowserTab) -> Boolean): Pair<BrowserTab, TabMedia>? {
        val tabs = app.allTabs
        return media.mapNotNull { (id, state) -> tabs.firstOrNull { it.id == id }?.takeIf(include)?.let { it to state } }
            .maxWithOrNull(compareBy<Pair<BrowserTab, TabMedia>> { it.second.report.playing }.thenBy { it.second.at })
    }

    /** The media notification shows the latest media outside private tabs. */
    private fun updateMediaSession() {
        val session = latestMedia { !it.private }
        if (session == null) {
            Engine.setMediaSession(context, null, "", false)
            return
        }
        val (tab, state) = session
        Engine.setMediaSession(context, state.report.title.ifEmpty { tab.title }, hostOf(tab.url), state.report.playing)
    }

    private fun mediaControl(control: MediaControl) {
        val tab = latestMedia { !it.private }?.first ?: return
        when (control) {
            MediaControl.TOGGLE -> toggleMedia(tab.id)
            MediaControl.STOP -> stopMedia(tab.id)
            MediaControl.SKIP_FORWARD -> seekMedia(tab.id, 10)
            MediaControl.SKIP_BACKWARD -> seekMedia(tab.id, -10)
        }
    }

    fun toggleMedia(tabId: String) = command(tabId, PageScript.TOGGLE_MEDIA)

    fun seekMedia(tabId: String, seconds: Int) = command(tabId, PageScript.SEEK_MEDIA, mapOf("seconds" to seconds))

    fun stopMedia(tabId: String) {
        stopped += tabId
        command(tabId, PageScript.PAUSE_MEDIA)
        media.remove(tabId)
        updateMediaSession()
    }

    fun pictureInPicture(tabId: String) = command(tabId, PageScript.PIP_MEDIA)

    /** Runs a media script on a tab's page; one that finds no media there forgets the tab's media. */
    private fun command(tabId: String, script: PageScript, args: Map<String, Any?>? = null) {
        val view = views[tabId] ?: return
        scope.launch {
            val result = runCatching { view.runScript(script, args) }.getOrNull()
            if (result == "null") {
                media.remove(tabId)
                updateMediaSession()
            }
        }
    }

    private fun mediaReported(tabId: String, report: MediaReport) {
        if (!report.playing && tabId in stopped) return
        stopped -= tabId
        if (media[tabId]?.report?.playing != report.playing) lifecycle.changed()
        media[tabId] = TabMedia(report, System.currentTimeMillis())
        updateMediaSession()
    }

    /** A card picked in the switcher grows into its page (`TabZoom`). */
    fun pick(tab: BrowserTab, frame: androidx.compose.ui.geometry.Rect) {
        if (zoom != null || zoomLoading != null) return
        zoomLoading = scope.launch {
            // At the page's size, read before it grows, so it never starts as a plain tile.
            preloadFileImage(tab.snapshot, TAB_PICTURE_WIDTH)
            zoom = Zoom(tab, frame)
            zoomLoading = null
        }
    }
    private var zoomLoading: Job? = null

    fun zoomFinished() {
        val current = zoom ?: return
        zoom = null
        activate(current.tab.id)
        if (current.tab.url.isNotEmpty()) tabSwipe.cover(current.tab)
    }

    // Tips

    /**
     * The first-run tip showing, if any, one at a time and never while anything else is up: what blocking did, over the
     * first page that finishes loading with it on, then the bar's swipe once two pages are open.
     */
    val tip: TipId?
        get() {
            if (overlay != Overlay.NONE || panel != null || locked || covered || link != null || find != null) return null
            val seen = app.preferences.tipsSeen
            if (TipId.BLOCKING !in seen && hasPage && !activeNavigation.isLoading && blocking == PageBlocking.ON && app.blockerStatus is BlockerStatus.Ready) {
                return TipId.BLOCKING
            }
            if (TipId.BAR in seen) return null
            return if (app.tabs.count { it.url.isNotEmpty() && !it.private } > 1) TipId.BAR else null
        }

    // Spaces

    val activeSpace: BrowserSpace? get() = app.spaces.firstOrNull { it.id == app.activeSpaceId }

    fun renameSpace(id: String, name: String) = app.dispatch(Action.RenameSpace(id, name))

    fun setSpaceIcon(id: String, icon: String) = app.dispatch(Action.SetSpaceIcon(id, icon))

    fun setSpaceColor(id: String, color: SpaceColor) = app.dispatch(Action.SetSpaceColor(id, color))

    /** Moves a space one place along the bar. */
    fun moveSpace(id: String, step: Int) {
        val index = app.spaces.indexOfFirst { it.id == id }
        if (index >= 0) editTabs(Action.ReorderSpace(id, (index + step).toLong()), strings.t("toast.spaceMoved"))
    }

    /** Deletes a space with what it kept, and a moment later its website data. */
    fun deleteSpace(id: String) {
        panel = null
        val fallback = app.store.spaces().firstOrNull { it.id != id }?.id ?: "personal"
        app.dispatch(Action.DeleteSpace(id, blankTab(fallback)))
        refreshMounted()
        scope.launch {
            delay(1_000)
            runCatching { Engine.deleteProfile(context, id) }
        }
    }

    // Private tabs

    /** Bay left the foreground: private tabs lock, when the owner asked for that and there are any. */
    fun appLeft() {
        previewForeground = false
        if (panel == Panel.LINK) parkPreview()
        if (app.preferences.lockPrivateTabs && app.allTabs.any { it.private }) {
            if (panel == Panel.PIN && pinTab?.private == true) panel = null
            locked = true
        }
    }

    /** The fingerprint, face or screen lock unlocks the private tabs. */
    fun unlock(activity: android.app.Activity) {
        val builder = BiometricPrompt.Builder(activity).setTitle(strings.t("lock.prompt"))
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
        } else {
            @Suppress("DEPRECATION")
            builder.setDeviceCredentialAllowed(true)
        }
        builder.build().authenticate(CancellationSignal(), activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
                locked = false
            }
        })
    }

    /**
     * Something private is on screen: a private tab, the tab view with private cards, or a private search. Recents
     * gets no picture of Bay then (MainActivity).
     */
    val privateShowing: Boolean
        get() = activeTab?.private == true || (overlay == Overlay.TABS && switcherTabs.any { it.private }) ||
            (overlay == Overlay.SEARCH && searchPrivately)

    // The tab switcher

    /** The space's tabs the switcher's grid shows: a tab showing a pinned page is reached by its pin instead. */
    val switcherTabs: List<BrowserTab>
        get() {
            val pinned = app.pinTabs.values.toHashSet()
            return app.tabs.filterNot { it.id in pinned }
        }

    /**
     * What the bar's Tabs button shows, front first: the two tabs used last before the one showing, or the one showing
     * when it's the only one.
     */
    val recentTabs: List<BrowserTab>
        get() = recentChoices.take(2)
            .ifEmpty { listOfNotNull(activeTab) }

    /** Where each tab's card sits in the switcher, in the window: the page shrinks into it and grows out of it. */
    val cardFrames = androidx.compose.runtime.mutableStateMapOf<String, androidx.compose.ui.geometry.Rect>()

    /** The page shrinking into its card as the switcher opens, until it lands (`openingDone`). */
    var opening by mutableStateOf<BrowserTab?>(null)
        private set
    private var openingJob: Job? = null

    fun showSpaceOverview() {
        panel = Panel.SPACE_OVERVIEW
        if (activeTab?.private == false) app.telemetry.browserAction(BrowserAction.SPACE_OVERVIEW, AppModel.now())
    }

    fun moveFromOverview(tab: BrowserTab, space: BrowserSpace) {
        if (tab.private || tab.spaceId == space.id || app.spaces.none { it.id == space.id } ||
            app.allTabs.none { it.id == tab.id && !it.private && it.spaceId == tab.spaceId }) return
        if (!editTabs(Action.MoveTabs(listOf(tab.id), space.id), strings.t("tabs.movedTo", mapOf("space" to spaceName(space, strings))))) return
        refreshMounted()
        if (activeTab?.private == false) app.telemetry.browserAction(BrowserAction.SPACE_MOVE, AppModel.now())
    }

    /**
     * Opens the switcher. From a page, a fresh picture is taken first, if it comes quickly, so the page that shrinks into
     * its card is the page as it is now.
     */
    fun showTabs() {
        val tab = activeTab
        if (!hasPage || tab == null) {
            overlay = Overlay.TABS
            return
        }
        if (openingJob?.isActive == true) return
        openingJob = scope.launch {
            val fresh = captureAsync(tab.id)
            kotlinx.coroutines.withTimeoutOrNull(OPEN_PICTURE_MS) { fresh?.await() }
            val shown = app.tabs.firstOrNull { it.id == tab.id } ?: tab
            preloadFileImage(shown.snapshot, TAB_PICTURE_WIDTH)
            opening = shown
            overlay = Overlay.TABS
        }
    }

    fun openingDone() {
        opening = null
    }

    /** Takes the tab's picture for the switcher now. Private tabs and failed pages keep none. */
    fun capture(tabId: String) {
        captureAsync(tabId)
    }

    /** The tab's picture as it comes in (its file's address), or null when it keeps none. */
    private fun captureAsync(tabId: String): kotlinx.coroutines.Deferred<String?>? {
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

    /** Archives every tab in the switcher's grid; the pinned ones stay. A toast brings them back. */
    fun archiveAll() {
        archiveCards(switcherTabs)
        overlay = Overlay.NONE
    }

    internal fun archiveCards(tabs: List<BrowserTab>) {
        val count = tabs.count { it.url.isNotEmpty() && !it.private }
        val text = if (count == 1) strings.t("toast.oneTabArchived") else strings.t("toast.tabsArchived", mapOf("count" to "$count"))
        closeCards(tabs.map { it.id }, archive = true, text = text)
    }

    /** Switches to a space: the tab it was last on (or a fresh one) becomes current. */
    fun selectSpace(id: String) {
        if (id == app.activeSpaceId) return
        // The page left keeps its latest picture, for the switcher and for coming back to it.
        if (hasPage) capture(app.activeTabId)
        val hasTab = app.allTabs.any { it.spaceId == id }
        app.dispatch(Action.SelectSpace(id, if (hasTab) null else blankTab(id)))
        refreshMounted()
        // Switched from a page to a tab that wasn't kept loaded: its picture shows until its page has drawn, as a
        // swiped-to tab's does; started from nothing, it showed white for a moment before its page came. A loaded page
        // shows at once, so it needs none.
        val tab = activeTab
        if (overlay == Overlay.NONE && tab != null && tab.url.isNotEmpty() && (tab.id !in views || requests.asks(tab.id))) tabSwipe.cover(tab) else tabSwipe.reset()
    }

    fun createSpace(name: String) {
        val space = app.store.newSpace(UUID.randomUUID().toString(), name)
        app.dispatch(Action.CreateSpace(space, blankTab(space.id)))
        refreshMounted()
    }

    /** A pinned folder in the space showing, named [name]; answers its id. */
    fun newFolder(name: String): String {
        val folder = BrowserFolder(UUID.randomUUID().toString(), app.activeSpaceId, name)
        app.dispatch(Action.NewFolder(folder))
        return folder.id
    }

    fun renameFolder(id: String, name: String) = app.dispatch(Action.RenameFolder(id, name))

    /** Deletes a pinned folder; its pinned rows stay pinned, loose in the space. */
    fun deleteFolder(id: String) = app.dispatch(Action.DeleteFolder(id))

    /** Puts a pinned folder before the folder [beside], or after it when [after]. */
    fun moveFolder(id: String, beside: String, after: Boolean) = editTabs(Action.MoveFolder(id, beside, after), strings.t("toast.folderMoved"))

    /**
     * Makes a pin an Essential or a pinned row, in [folderId] or loose, and beside the pin [beside] when it was dropped
     * on one (after it when [after]).
     */
    fun movePin(site: PinnedSite, kind: PinKind, folderId: String?, beside: String? = null, after: Boolean = false) =
        editTabs(Action.MovePin(site.id, kind, folderId, beside, after), strings.t("toast.pinMoved"))

    /** Private moves have no Undo history. */
    fun moveTab(tab: BrowserTab, spaceId: String) {
        if (tab.spaceId == spaceId) return
        val space = app.spaces.firstOrNull { it.id == spaceId } ?: return
        if (!tab.private && tab.url.isNotEmpty()) {
            android.app.AlertDialog.Builder(context)
                .setTitle(strings.t("tabs.moveToSpace", mapOf("name" to spaceName(space, strings))))
                .setMessage(strings.t("spaces.moveWarning", mapOf("name" to spaceName(space, strings))))
                .setNegativeButton(strings.t("tabs.cancel"), null)
                .setPositiveButton(strings.t("drawer.move")) { _, _ ->
                    if (app.tabs.any { it.id == tab.id && it.spaceId == tab.spaceId }) moveConfirmed(tab, space)
                }.show()
        } else moveConfirmed(tab, space)
    }

    private fun moveConfirmed(tab: BrowserTab, space: BrowserSpace) {
        if (space.id == app.activeSpaceId || app.spaces.none { it.id == space.id }) return
        val text = strings.t("tabs.movedTo", mapOf("space" to spaceName(space, strings)))
        if (tab.private) {
            if (app.dispatch(Action.MoveTab(tab.id, space.id, null))) showTopNote(TopNote(System.nanoTime(), text, space))
        } else {
            editTabs(Action.MoveTabs(listOf(tab.id), space.id), text)
        }
        refreshMounted()
    }

    /** A tab card being dragged in the tab view: the space in the bar it's over, which lights up and takes it when let go. */
    var cardDropSpace by mutableStateOf<String?>(null)
        private set

    /** Where each space sits in the tab view's bar, in the window, for a dragged card to find the one it's over. */
    val spaceDropFrames = mutableMapOf<String, androidx.compose.ui.geometry.Rect>()

    /** The space in the bar under [point], a dragged card's place in the window; answers whether that changed. */
    fun cardDragged(point: androidx.compose.ui.geometry.Offset?): Boolean {
        val over = point?.let { at ->
            spaceDropFrames.entries.filter { !it.value.isEmpty && it.value.inflate(16f).contains(at) }
                .minByOrNull { (it.value.center - at).getDistanceSquared() }?.key
        }
        if (over == cardDropSpace) return false
        cardDropSpace = over
        return over != null
    }

    /** A space with the next default name ("Space 3"). */
    fun newSpace() = createSpace(strings.t("space.default", mapOf("index" to "${app.spaces.size + 1}")))

    /** Private tabs have lifecycle controls but no persistent pin or organizational actions. */
    fun showPinMenu(tab: BrowserTab) {
        if (tab.url.isEmpty() || (tab.private && locked)) return
        pinTab = tab
        panel = Panel.PIN
    }

    /**
     * Sets how a tab's page is pinned from its sheet, which stays open: null unpins it (with Undo), and a pin already
     * there moves rather than toggling off.
     */
    fun setPin(tab: BrowserTab, kind: PinKind?, folderId: String?) {
        val current = pinFor(tab)
        when {
            kind == null -> current?.let(::unpin)
            current == null -> editTabs(Action.PinTabs(listOf(tab.id), listOf(UUID.randomUUID().toString()), kind, folderId, null, false), strings.t("toast.pinned"))
            current.kind != kind || current.folderId != folderId -> movePin(current, kind, folderId)
        }
    }

    /** A copy of a tab beside it, in the background. */
    fun duplicate(tab: BrowserTab) {
        if (tab.url.isNotEmpty()) openTab(tab.url, tab.private, background = true)
    }

    /** A page may ask now: its tab is on screen, unlocked, with nothing over it, and it has something to ask. */
    val canAsk: Boolean
        get() = requests.asks(app.activeTabId) && overlay == Overlay.NONE && !holdMenu.open && !sheetOpen && !covered && !drawerOpen && !tabChoicesLocked

    /** Brings up the question of the tab on screen. One whose tab went from under its sheet goes back to waiting. */
    fun presentRequest() {
        if (requests.shown?.let { it.tabId != app.activeTabId } == true) shelveRequest()
        if (canAsk && requests.show(app.activeTabId)) panel = Panel.REQUEST
    }

    private fun shelveRequest() {
        if (requests.shown == null) return
        requests.shelve()
        if (panelState == Panel.REQUEST) panelState = null
    }

    /** The tab's page no longer waits for an answer. */
    private fun dropRequests(tabId: String) {
        if (requests.drop(tabId) && panelState == Panel.REQUEST) panelState = null
    }

    /**
     * Answers the page question on show, then shows the tab's next one, if any. `save` files the sign-in typed into the
     * server's HTTP sign-in, never from a private tab.
     */
    fun answerPageRequest(accepted: Boolean, value: String? = null, username: String? = null, password: String? = null, save: Boolean = false) {
        val (tabId, request) = requests.take() ?: return
        views[tabId]?.answerPageRequest(request.id, accepted, value, username, password)
        if (save && accepted && request.kind == "auth" && username != null && password != null && !isPrivate(tabId)) {
            app.logins.save(request.url, username, password, AppModel.now())
        }
        if (panel == Panel.REQUEST && !requests.show(app.activeTabId)) panel = null
    }

    /**
     * Tabs and sites answered from a saved login whose server hasn't accepted it yet: asking again right after means the
     * saved password is wrong, so that time the sheet asks.
     */
    private val signedInSilently = mutableSetOf<String>()

    /**
     * Answers a sign-in with the login saved for its site; false when there's none, it just failed, or the tab is private
     * (its sign-ins stay in the private session).
     */
    private fun signInSilently(tabId: String, request: PageRequest): Boolean {
        val key = "$tabId ${bay.core.originOf(request.url) ?: request.url}"
        if (signedInSilently.remove(key)) return false
        if (isPrivate(tabId)) return false
        val login = app.logins.find(request.url) ?: return false
        val view = views[tabId] ?: return false
        signedInSilently += key
        // Chromium asks while it's still making the sign-in, and an answer then fails its check
        // (`!creating_login_delegate_`): the answer goes on the next turn of the main loop, as a person's would.
        android.os.Handler(android.os.Looper.getMainLooper()).post {
            view.answerPageRequest(request.id, true, null, login.username, login.password)
        }
        return true
    }

    /** The icon the page names, for its site; the core keeps it when the site has none yet, or only a small one. */
    private fun fetchIcon(view: BayEngineView, pageUrl: String) {
        scope.launch {
            val named = runCatching { org.json.JSONObject(view.runScript(PageScript.FAVICON)) }.getOrNull() ?: return@launch
            app.iconFetcher.pageLoaded(pageUrl, named.optString("href").ifEmpty { null }, named.optString("userAgent").ifEmpty { null })
        }
    }

    private fun isPrivate(tabId: String): Boolean = app.allTabs.firstOrNull { it.id == tabId }?.private == true

    /** Session-only. A preview never unfolds the folder when its page becomes active. */
    val pinFolderToggles = mutableStateMapOf<String, Boolean>()
    var pinPreviewReturn: Pair<String, Int>? = null
    val drawerOpenFolders = mutableMapOf<String, Set<String>>()

    private data class FolderOrigin(val tab: String, val url: String, val bookmarks: Boolean)
    private var folderOrigin by mutableStateOf<FolderOrigin?>(null)
    val canReturnToFolder: Boolean
        get() = folderOrigin?.let { it.tab == app.activeTabId && (it.url == activeUrl || !activeNavigation.canGoBack) } == true

    fun openPreviewItem(item: bay.core.FolderPreviewItem, bookmarks: Boolean) {
        closeDrawer()
        val id = item.tabId
        val pin = if (bookmarks) null else app.pins.firstOrNull { it.url == item.url }
        if (pin != null) {
            openPin(pin)
        } else if (id != null && app.tabs.any { it.id == id && !it.private && it.url == item.url }) {
            activate(id)
        } else {
            overlay = Overlay.NONE
            openTab(item.url)
        }
        folderOrigin = FolderOrigin(app.activeTabId, activeTab?.url ?: item.url, bookmarks)
    }

    fun forgetFolderOrigin() {
        if (folderOrigin?.tab != app.activeTabId || drawerOpen || overlay == Overlay.TABS) folderOrigin = null
    }

    /** Resume the page belonging to the pin, even after it has navigated away from its saved address. */
    internal fun pinFor(tab: BrowserTab): PinnedSite? =
        if (tab.private) null else app.pins.firstOrNull { app.pinTabs[it.id] == tab.id }

    internal fun awayFromHome(site: PinnedSite) =
        app.tabs.any { it.id == app.pinTabs[site.id] && !it.private && it.url != site.url }

    fun openPin(site: PinnedSite) {
        if (site.spaceId != app.activeSpaceId || site !in app.pins) return
        val id = app.pinTabs[site.id]
        val blank = activeTab?.takeIf { !it.private && it.url.isEmpty() && overlay == Overlay.NONE }?.id
        if (id != null && app.tabs.any { it.id == id && !it.private }) {
            activate(id)
            if (blank != null && blank != id) close(blank)
            return
        }
        if (blank != null) {
            navigate(blank, site.url)
            app.dispatch(Action.BindPin(site.id, blank))
            return
        }
        val tab = blankTab(site.spaceId, site.url)
        if (app.dispatch(Action.NewTab(tab, false))) {
            app.dispatch(Action.BindPin(site.id, tab.id))
            didSelectTab()
        }
    }

    internal fun returnPinHome(site: PinnedSite) {
        val id = app.pinTabs[site.id] ?: return
        if (!awayFromHome(site)) return
        android.app.AlertDialog.Builder(context)
            .setTitle(strings.t("tabGroup.home"))
            .setMessage(strings.t("tabGroup.homeConfirm", mapOf("address" to site.url)))
            .setNegativeButton(strings.t("tabs.cancel"), null)
            .setPositiveButton(strings.t("tabGroup.home")) { _, _ ->
                if (site in app.pins && id == app.pinTabs[site.id] && awayFromHome(site)) {
                    activate(id)
                    // A sleeping tab restores its history on first attach. Queue the explicit
                    // navigation on that same view so the restored page cannot replace Home.
                    activeTab?.takeIf { it.id == id }?.let(::view)
                    navigate(id, site.url)
                    app.telemetry.browserAction(BrowserAction.PIN_HOME, AppModel.now())
                }
            }.show()
    }

    internal fun shareCards(ids: List<String>) {
        val urls = app.store.shareTabUrls(ids)
        if (urls.isEmpty()) return
        val send = Intent(Intent.ACTION_SEND).setType("text/plain")
            .putExtra(Intent.EXTRA_TEXT, urls.joinToString("\n") { cleanUrl(it) })
        context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    fun restore(id: String) {
        app.dispatch(Action.RestoreTab(id, UUID.randomUUID().toString(), AppModel.now()))
        refreshMounted()
    }

    /** Opens a page from history or bookmarks: a page on screen stays, and the listed one opens beside it. */
    fun openListed(url: String) {
        panel = null
        overlay = Overlay.NONE
        val tab = activeTab
        if (hasPage || tab == null) openTab(url) else navigate(tab.id, url)
    }

    /** Brings an archived tab back and shows it. */
    fun restoreArchived(id: String) {
        panel = null
        overlay = Overlay.NONE
        restore(id)
    }

    private val pendingDownloads = mutableSetOf<Pair<String, String>>()

    private fun checkDownload(url: String, profile: String, private: Boolean, decide: (Boolean) -> Unit) {
        fun current() = activeTab?.private == private && (private || activeTab?.spaceId == profile.substringBefore('/'))
        val matches = app.store.downloadMatches(url, profile, private)
        if (matches.isNotEmpty() && !current()) return decide(false)
        val active = matches.firstOrNull { it.state == DownloadState.DOWNLOADING }
        if (active != null) {
            if (!private) app.telemetry.browserAction(BrowserAction.DOWNLOAD_ACTIVE, AppModel.now())
            downloadToastTimer?.cancel()
            downloadCue = null
            downloadToastId = active.id
            showDownload(active.id)
            return decide(false)
        }
        if (matches.isEmpty()) return decide(true)
        val key = profile to url.substringBefore('#')
        if (!pendingDownloads.add(key)) return decide(false)
        fun finish(action: BrowserAction?) {
            if (!pendingDownloads.remove(key)) return
            if (action != null && !private) app.telemetry.browserAction(action, AppModel.now())
            decide(action == null || action == BrowserAction.DOWNLOAD_AGAIN)
        }
        scope.launch {
            // MediaStore metadata can outlive the file, so verify the descriptor off the UI thread.
            val saved = withContext(Dispatchers.IO) {
                matches.firstOrNull { item ->
                    val path = item.path?.takeIf { it.startsWith("content://") } ?: return@firstOrNull false
                    runCatching { context.contentResolver.openFileDescriptor(Uri.parse(path), "r")?.use { true } == true }.getOrDefault(false)
                }
            }
            if (saved == null) return@launch finish(null)
            val activity = context as? android.app.Activity
            if (activity == null || activity.isFinishing || activity.isDestroyed || !current()) {
                return@launch finish(BrowserAction.DOWNLOAD_CANCEL)
            }
            android.app.AlertDialog.Builder(activity)
                .setTitle(strings.t("downloads.alreadySaved"))
                .setMessage(saved.filename)
                .setPositiveButton(strings.t("downloadToast.open")) { _, _ ->
                    if (current()) {
                        finish(BrowserAction.DOWNLOAD_OPEN)
                        openDownload(saved)
                    } else {
                        finish(BrowserAction.DOWNLOAD_CANCEL)
                    }
                }
                .setNeutralButton(strings.t("downloads.again")) { _, _ -> finish(BrowserAction.DOWNLOAD_AGAIN) }
                .setNegativeButton(strings.t("downloads.cancel")) { _, _ -> finish(BrowserAction.DOWNLOAD_CANCEL) }
                .setOnDismissListener { finish(BrowserAction.DOWNLOAD_CANCEL) }
                .show()
        }
    }

    /** The download toast's item, while it has one. */
    val downloadToast: DownloadItem?
        get() = downloadToastId?.let { id -> app.downloads.firstOrNull { it.id == id && !(locked && it.private) } }

    /** Shows the toast for a download's update; a Wallet-style pass or a calendar invitation opens itself once saved. */
    private fun downloadUpdated(update: DownloadEvent) {
        // Progress is already observed through the store. Older transfers must not steal the latest toast.
        if (update.state == DownloadEventState.PROGRESS) return
        lifecycle.update(update)
        if (update.state == DownloadEventState.STARTED) downloadCue = update.id
        downloadToastId = update.id
        downloadToastTimer?.cancel()
        // A tab whose first navigation became this download has no page: it goes back to the start page instead of
        // keeping the file's address (and downloading it again when it's restored). The engine doesn't say so itself.
        if (update.state == DownloadEventState.STARTED) {
            navigation.filter { (_, state) -> state.url == update.url && !state.canGoBack }.keys.forEach { tabId ->
                navigation.remove(tabId)
                app.dispatch(Action.UpdateTab(tabId, TabUpdate("", "", null, null, null)))
            }
            refreshMounted()
        }
        if (update.state == DownloadEventState.FINISHED && opensWhenFinished(update.filename)) {
            app.downloads.firstOrNull { it.id == update.id }?.let(::openDownload)
        }
        if (update.state == DownloadEventState.FINISHED && panel != Panel.DOWNLOADS) freshDownloads += update.id
        // The ring on the bar's menu goes on saying how far a file is once its message is gone.
        downloadToastTimer = scope.launch {
            delay(DOWNLOAD_TOAST_MS)
            downloadToastId = null
        }
    }

    // Import

    /** Opens pasted links as background tabs, or files them in the archive, and says how many came in. */
    fun importLinks(tabs: List<ImportedTab>, archive: Boolean) {
        val existing = app.tabSpaces
        val count = app.importTabs(tabs, archive)
        if (!archive && count > 0) {
            app.tabs.filterNot { it.id in existing }.forEach { lifecycle.request(it.id) }
            refreshMounted()
        }
        panel = null
        if (count == 0) {
            showToast(strings.t("toast.linksAlreadyHere"))
            return
        }
        val key = if (archive) (if (count == 1) "toast.archivedTab" else "toast.archivedTabs") else if (count == 1) "toast.openedTab" else "toast.openedTabs"
        showToast(strings.t(key, mapOf("count" to "$count")))
    }

    /** Adds the chosen parts of an export to the space showing; its bookmarks go in a folder named for the browser. */
    fun importExport(chosen: ChosenExport, choice: ImportChoice, folderName: String): ImportCounts =
        app.store.importExport(chosen.contents, choice, folderName, AppModel.now())

    /** Opens a finished download in the phone's viewer for its kind. */
    fun openDownload(item: DownloadItem) {
        freshDownloads -= item.id
        val path = item.path?.takeIf { item.state == DownloadState.FINISHED } ?: return
        scope.launch {
            runCatching { Engine.openDownload(context, path) }.onFailure { showToast(strings.t("downloads.status.failed")) }
        }
    }

    fun retry() {
        val current = failures.remove(app.activeTabId) ?: return
        navigate(current.tabId, current.url)
    }

    // Reading progress

    var readingRevision by mutableStateOf(0)
        private set

    fun readingPercent(tab: BrowserTab, unfinishedOnly: Boolean = false): Int =
        app.reading.percent(tab.id, tab.url, tab.private, unfinishedOnly)

    fun setReadingEnabled(enabled: Boolean) {
        app.reading.setEnabled(enabled)
        app.allTabs.filter { it.id in views }.forEach(::observeReading)
        readingRevision++
    }

    private fun observeReading(tab: BrowserTab) {
        val view = views[tab.id] ?: return
        val options = app.reading.options(tab.id, tab.url, tab.private) ?: return
        val args = mapOf("options" to options, "nativeIndex" to view.historyIndex)
        scope.launch { runCatching { view.runScript(PageScript.WATCH_READING, args) } }
    }

    fun continueReading(tab: BrowserTab) {
        if (tab.private || activeTab?.private == true || readingPercent(tab, unfinishedOnly = true) == 0) return
        app.telemetry.browserAction(BrowserAction.READING_RESUMED, AppModel.now())
        activate(tab.id)
    }

    // Page reports

    private fun receive(tabId: String, event: EngineEvent) {
        when (event) {
            is EngineEvent.Navigation -> navigated(tabId, event.state)
            is EngineEvent.Download -> lifecycle.download(tabId, event.url)
            EngineEvent.WorkChanged -> lifecycle.changed()
            EngineEvent.DocumentChanged -> {
                lifecycle.changed()
                views[tabId]?.let { view -> scope.launch { runCatching { view.runScript(PageScript.WATCH_ACTIVITY) } } }
            }
            is EngineEvent.Renderer -> {
                failures.remove(tabId)
                lifecycle.rendererChanged(tabId, event.state)
            }
            is EngineEvent.Failure -> {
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

    private val colorJobs = mutableMapOf<String, Job>()

    /** The colours along a page's top and bottom edges: as it draws them, else as its styles say (before it has drawn). */
    private suspend fun readPageColors(tabId: String, view: BayEngineView) {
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
    private fun refreshPageColors(tabId: String, view: BayEngineView) {
        colorJobs[tabId]?.cancel()
        colorJobs[tabId] = scope.launch {
            readPageColors(tabId, view)
            delay(1_500)
            readPageColors(tabId, view)
        }
    }

    /** Light turned dark or back: a page that follows has other colours along its edges now. */
    fun themeChanged() = views.forEach { (id, view) -> refreshPageColors(id, view) }

    private fun navigated(tabId: String, state: NavigationState) {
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
        if (started) {
            stopTranslation(tabId)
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
        // Private pages stay out of history.
        val tab = app.allTabs.firstOrNull { it.id == tabId } ?: return
        if (tab.private) return
        if (finished || moved) observeReading(tab)
        if (finished && view != null && app.store.canDiscoverSite(tabId)) {
            scope.launch { runCatching { view.runScript(PageScript.DISCOVER_SITE) } }
        }
        if (state.title.isNotEmpty() && visited[tabId] == state.url) app.dispatch(Action.PageTitle(state.url, state.title))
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

    // The page menu

    private val activeView: BayEngineView? get() = views[app.activeTabId]

    /** The address the page showing is at: what it last reported, else its tab's. */
    val activeUrl: String get() = activeNavigation.url.ifEmpty { activeTab?.url.orEmpty() }

    internal val backStep: BackStep?
        get() = backStep(overlay, find != null, picking != null, tabChoicesLocked, canReturnToFolder || (hasPage && activeNavigation.canGoBack))

    /** System Back, with nothing over the browser to take it. */
    fun back() {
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
    private fun leaveTabs() {
        val tab = activeTab
        val frame = tab?.let { cardFrames[it.id] }
        if (tab != null && frame != null) pick(tab, frame) else didSelectTab()
    }

    fun goBack() {
        val origin = folderOrigin
        if (origin == null || !canReturnToFolder) {
            activeView?.goBack()
            return
        }
        folderOrigin = null
        if (origin.bookmarks) openDrawer() else overlay = Overlay.TABS
    }

    fun goForward() = activeView?.goForward()

    fun reload() {
        if (lifecycle.renderer != null) {
            // A fresh address load can never resubmit the previous document's POST body.
            activeTab?.takeIf { isWebUrl(it.url) }?.let { navigate(it.id, it.url) }
        } else activeView?.reload()
    }

    fun repairReload() = activeView?.reloadWithoutCache()

    fun resetPagePermissions() = activeView?.resetPagePermissions()

    fun clearSiteData(url: String, tabId: String, space: String) {
        val view = activeView ?: return
        fun current() = activeView === view && app.activeTabId == tabId && activeUrl == url && activeTab?.spaceId == space
        if (!current()) return
        scope.launch {
            if (!current()) return@launch
            val result = runCatching { view.runScript(PageScript.CLEAR_SITE_DATA, mapOf("url" to url)) }.getOrNull()
            if (!current()) return@launch
            if (result != "true") showToast(strings.t("site.repair.incomplete"))
            // A rejected script or mismatched document must never reload a new page.
            if (result == "true" || result == "false") view.reloadWithoutCache()
        }
    }

    fun stop() = activeView?.stop()

    /** The page showing is pinned in its space, either way. */
    val isPinned: Boolean
        get() = activeTab?.let(::pinFor) != null

    val isBookmarked: Boolean
        get() {
            val url = activeTab?.url
            return !url.isNullOrEmpty() && app.store.isBookmarked(app.activeSpaceId, url)
        }

    /**
     * The page menu's Pin: unpins a pinned page; otherwise pins it as an Essential, or, when the space has folders, offers
     * the ways to pin it.
     */
    fun togglePin() {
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

    fun toggleBookmark() {
        val tab = activeTab?.takeIf { it.url.isNotEmpty() } ?: return
        val bookmarked = isBookmarked
        val bookmark = BookmarkNode.Url(UUID.randomUUID().toString(), "bookmarks", tab.title.ifEmpty { tab.url }, tab.url, AppModel.now())
        app.dispatch(Action.ToggleBookmark(app.activeSpaceId, bookmark))
        if (bookmarked) {
            showToast(strings.t("toast.unbookmarked"))
        } else {
            showToast(strings.t("toast.bookmarked"), strings.t("toast.showBookmarks")) { openDrawer() }
        }
    }

    fun share() = share(activeUrl)

    /** Shares a page address (a link's, an image's) through the system's share sheet. */
    fun share(address: String) {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, cleanUrl(address))
        context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    fun copyLink() = copyAddress(activeUrl)

    /** Android 13+ confirms copies itself with the system's clipboard preview. */
    fun copyAddress(address: String) {
        copy(cleanUrl(address))
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) showToast(strings.t("toast.linkCopied"))
    }

    /** Saves a web image to Downloads. */
    fun saveImage(address: String) {
        val tab = activeTab ?: return
        scope.launch {
            runCatching { Engine.saveImage(context, address, tab.spaceId, tab.private) }
                .onSuccess { showToast(strings.t("toast.savedToDownloads")) }
                .onFailure { showToast(strings.t("toast.imageNotSaved")) }
        }
    }

    private fun copy(text: String) {
        val clipboard = context.getSystemService(ClipboardManager::class.java)
        clipboard.setPrimaryClip(ClipData.newPlainText(null, text))
    }

    internal val translations = mutableStateMapOf<String, PageTranslation>()

    fun translate() {
        if (translations[app.activeTabId]?.running == true) stopTranslation(app.activeTabId)
        else translate(strings.locale)
    }

    fun translate(locale: String) {
        val view = activeView ?: return
        val tab = app.activeTabId
        stopTranslation(tab)
        translations[tab] = PageTranslation(view, tab, activeUrl, locale)
        panel = Panel.TRANSLATION
    }

    private fun stopTranslation(tab: String) {
        val page = translations.remove(tab) ?: return
        scope.launch { page.restore() }
        if (tab == app.activeTabId && panel == Panel.TRANSLATION) panel = null
    }

    // Hide elements and Inspect

    /** The elements hidden on a tab's site: its own list in a private tab, else the site's saved one. */
    fun hiddenSelectors(tab: BrowserTab, url: String = tab.url): List<String> =
        if (tab.private) privateRules[tab.id]?.get(hostOf(url)).orEmpty() else app.store.hiddenSelectors(url)

    /** Everything a page hides: its site's hidden elements, and on YouTube what Settings > YouTube cleans up. */
    private data class PageRules(val host: String, val rules: List<String>, val selectors: List<String>) {
        fun isNotEmpty() = rules.isNotEmpty() || selectors.isNotEmpty()
    }

    private fun pageHidden(tab: BrowserTab, url: String) =
        PageRules(hostOf(url), hiddenSelectors(tab, url), youtubeSelectors(app.preferences.youtube, url))

    private fun applyHiddenToOpenPages() {
        for ((tabId, view) in views) {
            val tab = app.allTabs.firstOrNull { it.id == tabId } ?: continue
            hide(pageHidden(tab, navigation[tabId]?.url?.ifEmpty { null } ?: tab.url), view)
        }
    }

    /** The elements hidden on the page showing. */
    val activeHidden: List<String> get() = activeTab?.let { hiddenSelectors(it, activeUrl) }.orEmpty()

    private fun hide(page: PageRules, view: BayEngineView) {
        scope.launch {
            runCatching { view.runScript(PageScript.HIDE_ELEMENTS, mapOf("host" to page.host, "rules" to page.rules, "selectors" to page.selectors)) }
        }
    }

    /** Keeps the site's hidden elements and applies them to the page showing at once. */
    private fun setHidden(selectors: List<String>, remember: Boolean = true) {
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
    fun startPicking(mode: PickMode) {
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

    fun endPicking() {
        activeView?.let { view -> scope.launch { runCatching { view.runScript(PageScript.STOP_PICKER) } } }
        pickerGone()
    }

    /** The picker's state goes with its page (a new document, another tab), which stops it anyway. */
    private fun pickerGone() {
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
    fun pickParent() {
        val view = activeView ?: return
        scope.launch {
            val moved = runCatching { view.runScript(PageScript.PICK_PARENT) }.getOrNull() == "true"
            if (!moved) showNotice(strings.t("notice.noParent"))
        }
    }

    /** Only the same picker, selection and site may commit an asynchronous page reply. */
    fun editElement(op: String, delta: Int = 0, rule: String = "") {
        val view = activeView ?: return
        if (picking != PickMode.HIDE) return
        val host = hostOf(activeUrl)
        val revision = pickerRevision
        val selector = picked?.selector.orEmpty()
        val labels = listOf(strings.t("picker.move"), strings.t("picker.resize"))
        scope.launch {
            val result = runCatching {
                view.runScript(PageScript.EDIT_ELEMENTS, mapOf(
                    "op" to op, "selector" to selector, "delta" to delta, "rule" to rule, "labels" to labels,
                ))
            }.getOrNull()
            if (revision != pickerRevision || activeView !== view || hostOf(activeUrl) != host) return@launch
            when (op) {
                "preview" -> {
                    previewPaused = result != "true"
                    previewRule = rule
                }
                "clear" -> {
                    pickerRevision++
                    picked = null
                    editingLayout = false
                    previewRule = null
                }
                "hide", "save" -> {
                    val next = result?.let { saveElementRule(activeHidden, host, it, op == "save") }
                    if (next == null) {
                        showNotice(strings.t("picker.paused"))
                        return@launch
                    }
                    setHidden(next)
                    if (activeTab?.private == false) {
                        app.telemetry.browserAction(if (op == "save") BrowserAction.ELEMENT_LAYOUT else BrowserAction.ELEMENT_HIDDEN, AppModel.now())
                    }
                }
                "begin" -> {
                    editingLayout = result == "true"
                    if (!editingLayout) showNotice(strings.t("picker.paused"))
                }
            }
        }
    }

    fun previewNextRule() {
        val rules = activeHidden
        if (rules.isEmpty()) return
        val index = previewRule?.let { rules.indexOf(it) } ?: -1
        editElement("preview", rule = rules[(index + 1) % rules.size])
    }

    fun restoreRule() {
        val rule = previewRule ?: return
        if (rule in activeHidden) setHidden(activeHidden - rule)
    }

    fun hidePicked() = editElement("hide")

    fun undoHide() {
        val previous = elementUndo.lastOrNull() ?: activeHidden.dropLast(1)
        elementUndo = elementUndo.dropLast(1)
        setHidden(previous, remember = false)
    }

    fun showHidden() = setHidden(emptyList())

    /** Reads what the picked element is, for the inspect sheet. */
    fun inspectPicked() {
        val view = activeView ?: return
        scope.launch {
            val json = runCatching { view.runScript(PageScript.INSPECT) }.getOrNull() ?: return@launch
            val element = parseInspectedElement(json) ?: return@launch
            inspected = element
            panel = Panel.INSPECT
        }
    }

    fun copyInspected() {
        val element = inspected ?: return
        copy(element.agent)
        showNotice(strings.t("notice.copiedForAgent"))
    }

    // Reader

    /** Reader on the page showing, with its settings sheet; when Reader already reads it, only the sheet opens. */
    fun openReader() {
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
    private fun openReaderBySite(tabId: String, url: String) {
        if (readerTab == tabId || autoReaderUrl == url || url.isEmpty() || !app.store.siteSetting(url).reader) return
        if (locked && activeTab?.private == true) return
        val view = views[tabId] ?: return
        autoReaderUrl = url
        scope.launch { if (startReader(view) && app.activeTabId == tabId) readerTab = tabId }
    }

    /** Runs Reader's open script with the chosen look; false when the page has no article. */
    private suspend fun startReader(view: BayEngineView): Boolean {
        if (activeView === view) stopTranslation(app.activeTabId)
        val json = runCatching { view.runScript(PageScript.OPEN_READER, mapOf("variables" to readerVariables(app.preferences.reader))) }.getOrNull()
        return json?.let { runCatching { JSONObject(it).optBoolean("ok") }.getOrNull() } ?: false
    }

    fun exitReader() {
        stopTranslation(app.activeTabId)
        panel = null
        readerTab = null
        val view = activeView ?: return
        scope.launch { runCatching { view.runScript(PageScript.CLOSE_READER) } }
    }

    /** Keeps Reader's new look and restyles the page Reader is showing. */
    fun changeReader(settings: ReaderSettings) {
        app.dispatch(Action.ReaderSettingsChange(ReaderSettingsInput(settings.theme, settings.font, settings.size.toDouble())))
        val view = activeView?.takeIf { readerTab == app.activeTabId } ?: return
        scope.launch { runCatching { view.runScript(PageScript.UPDATE_READER, mapOf("variables" to readerVariables(settings))) } }
    }

    fun copyMarkdown() {
        val view = activeView ?: return
        scope.launch {
            val json = runCatching { view.runScript(PageScript.MARKDOWN) }.getOrNull() ?: return@launch
            val markdown = runCatching { JSONObject(json).getString("markdown") }.getOrNull() ?: return@launch
            copy(markdown)
            showNotice(strings.t("notice.markdownCopied"))
        }
    }

    // This site's own settings

    /**
     * What the page showing follows: its site's own setting, else every global choice. Read through the preferences,
     * which views observe, before the store: read from the store alone, a sheet showing it never heard it change, so
     * a toggle or the zoom kept its old value until the sheet was opened again.
     */
    val siteSetting: SiteSetting
        get() {
            app.preferences.siteSettings
            return app.store.siteSetting(activeUrl)
        }

    /** The page's zoom in percent: its site's own, else Bay's. */
    val pageZoom: Int get() = (siteSetting.textSize ?: app.preferences.textSize).toInt()

    fun setZoom(zoom: Int) {
        val global = app.preferences.textSize.toInt()
        changeSiteSetting { it.copy(textSize = if (zoom == global) null else zoom.toDouble()) }
    }

    fun setDesktop(on: Boolean) = changeSiteSetting { it.copy(desktopMode = on) }

    /** The font this site shows in, or none for the one set for all websites. */
    fun setSiteFont(font: SiteFont?) = changeSiteSetting { it.copy(font = font) }

    fun changeSiteSetting(pin: PinnedSite? = null, change: (SiteSettingInput) -> SiteSettingInput) {
        val url = pin?.url ?: activeUrl
        val host = siteHost(url)
        if (host.isEmpty()) return
        val setting = app.store.siteSetting(url)
        val input = SiteSettingInput(
            textSize = setting.textSize?.toDouble(), reader = setting.reader, desktopMode = setting.desktopMode,
            blockOff = setting.blockOff, swipe = setting.swipe, font = setting.font, fullscreen = setting.fullscreen,
            forceDark = setting.forceDark, miniPlayer = setting.miniPlayer, hideUnread = setting.hideUnread,
        )
        app.dispatch(Action.SiteSettings(host, change(input)))
        if (pin == null) preferencesChanged()
    }

    /** A changed preference or site setting reaches the open pages at once. */
    fun preferencesChanged() {
        for ((id, view) in views) {
            val url = pageUrl(id)
            configure(view, url)
            applyTweaks(id, url)
        }
        applyBlockingPauses()
    }

    /** The address a tab's page shows: where it navigated, else the tab's saved one. */
    private fun pageUrl(tabId: String): String = navigation[tabId]?.url ?: app.tabs.firstOrNull { it.id == tabId }?.url.orEmpty()

    /** The page view's settings for the page it shows: its site's desktop mode and swipe, and Bay's own choices. */
    private fun configure(view: BayEngineView, url: String) {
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
    private fun applyTweaks(tabId: String, url: String) {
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

    /** Each bundled font file as base64, read from the APK's assets the first time a page needs it. */
    private val fontFiles = java.util.concurrent.ConcurrentHashMap<String, String>()

    /** Tabs given one of Bay's fonts on their current page, so a change back to the site's own takes it off again. */
    private val fontedTabs = HashSet<String>()

    /** Tabs whose page wouldn't take Bay's font, and shows in the phone's instead; Site settings says so. */
    val fontBlocked = androidx.compose.runtime.mutableStateListOf<String>()

    /** The site's font (else the one for all websites) on the page a tab shows; nothing to do for the site's own. */
    private fun applyFont(tabId: String, view: BayEngineView, url: String) {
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

    // Blocking on this page

    val blocking: PageBlocking
        get() {
            if (!app.preferences.blockContent) return PageBlocking.OFF
            val host = hostOf(activeUrl)
            return when {
                pausedEntry(host) != null -> PageBlocking.PAUSED
                host.isNotEmpty() && host == restoredHost -> PageBlocking.RESTORED
                else -> PageBlocking.ON
            }
        }

    /** The paused host this site falls under: itself or a domain it's part of. */
    private fun pausedEntry(host: String): String? =
        if (host.isEmpty()) null else app.preferences.blockingPausedHosts.firstOrNull { host == it || host.endsWith(".$it") }

    fun toggleBlocking() {
        val host = hostOf(activeUrl).ifEmpty { return }
        if (restoredHost == host) {
            restoredHost = null
        } else {
            val entry = pausedEntry(host)
            app.dispatch(Action.PauseBlocking(entry ?: host, entry == null))
        }
        applyBlockingPauses()
        // The change applies to new loads; reload so this page shows it.
        reload()
    }

    /**
     * The page again without blocking, and the question whether that fixed it: yes keeps blocking off for the site;
     * otherwise it comes back when the tab leaves.
     */
    fun restoreOriginal() {
        val host = hostOf(activeUrl).ifEmpty { return }
        restoredHost = host
        applyBlockingPauses()
        reload()
        showToast(strings.t("toast.restoredBlocking"), strings.t("toast.keepBlockingOff")) {
            app.dispatch(Action.PauseBlocking(host, true))
            restoredHost = null
            applyBlockingPauses()
        }
    }

    private fun applyBlockingPauses() = Engine.setBlockingPausedHosts(app.preferences.blockingPausedHosts + listOfNotNull(restoredHost))

    // Find on page

    data class Heading(val label: String, val depth: Int)
    data class Outline(val token: String, val rows: List<Heading>)

    suspend fun pageOutline(): Outline? {
        val view = activeView ?: return null
        return runCatching {
            val value = JSONObject(view.runScript(PageScript.PAGE_OUTLINE))
            val rows = value.getJSONArray("rows")
            if (activeView !== view || rows.length() !in 2..160) return null
            Outline(value.getString("token"), List(rows.length()) { index ->
                val row = rows.getJSONObject(index)
                Heading(row.getString("label").take(170), row.getInt("depth").coerceIn(0, 5))
            })
        }.getOrNull()
    }

    fun jumpToHeading(outline: Outline, index: Int) {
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

    fun startFind() {
        find = FindState()
    }

    fun findChanged(query: String) {
        search(find?.copy(query = query) ?: return, debounce = true)
    }

    fun findOptions(matchCase: Boolean, wholeWords: Boolean) {
        search(find?.copy(matchCase = matchCase, wholeWords = wholeWords, reportedMatch = false) ?: return)
    }

    private fun found(json: String?): Pair<Int, Int>? =
        json?.let { runCatching { JSONObject(it) }.getOrNull() }?.let { it.optInt("count") to it.optInt("index", -1) }

    private fun search(request: FindState, debounce: Boolean = false) {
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

    /** Whether the page's own field has the keyboard, which the bar leaves the room to. The screen sets it. */
    var pageTyping by mutableStateOf(false)

    fun findStep(step: Int) {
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

    fun endFind() {
        if (find == null) return
        find = null
        findTimer?.cancel()
        activeView?.let { view -> scope.launch { runCatching { view.runScript(PageScript.FIND_CLEAR) } } }
    }

    companion object {
        /** How long opening the switcher waits for a fresh picture of the page before shrinking the last one. */
        const val OPEN_PICTURE_MS = 400L

        /** Tab pictures are this wide (BaySnapshotWriter.MAX_WIDTH): decoded as they are, wherever they're drawn. */
        const val TAB_PICTURE_WIDTH = 640

        /** A settled download's toast stays this long. */
        private const val DOWNLOAD_TOAST_MS = 6_000L

        fun blankTab(spaceId: String, url: String = "", privately: Boolean = false): BrowserTab {
            val now = AppModel.now()
            return BrowserTab(UUID.randomUUID().toString(), url, "", null, now, now, null, privately, spaceId, null)
        }
    }
}
