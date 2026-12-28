package bay.app.browser

import android.content.ClipboardManager
import android.content.Context
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.geometry.Offset
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.InspectedElement
import bay.core.MediaReport
import bay.core.PickedElement
import bay.core.ScriptTiming
import bay.core.SearchEngine
import bay.core.TabClose
import bay.core.searchEngine
import bay.core.siteHost
import bay.engine.BayEngineView
import bay.engine.Engine
import bay.engine.EngineEvent
import bay.engine.NavigationState
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex

/** What a search opens: a page, an open tab, or a tab back from the archive. */
sealed interface OpenTarget {
    data class Url(val url: String) : OpenTarget

    data class Tab(val id: String) : OpenTarget

    data class Archived(val id: String) : OpenTarget
}

enum class Overlay { NONE, SEARCH, TABS }

/** The sheet open over the browser. */
enum class Panel { TRANSLATION, PAGE, SPACE_OVERVIEW, SPACE_EDIT, SPACE_NEW, SAVE, SITE_SETTINGS, LINK, PIN, REQUEST, READER, INSPECT, IMPORT, START_CUSTOMIZE, START_ADD }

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
    val index: Int? = null,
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
data class PageFailure(val tabId: String, val url: String, val message: String, val code: String, val at: Long = System.currentTimeMillis())

/**
 * The browser screen's state over the store: which pages are loaded, what each reports, and what is over them. Every
 * change to tabs goes through the core's store.
 */
class BrowserModel(internal val context: Context, val app: AppModel, internal val strings: Strings) {
    var overlay by mutableStateOf(Overlay.NONE)

    internal var panelState by mutableStateOf<Panel?>(null)

    var panel: Panel?
        get() = panelState
        set(value) {
            val before = panelState
            panelState = value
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
        }

    /** What pages asked and wait on; the prompts sheet shows them while their tab is on screen. */
    internal val requests = RequestQueue()

    /** The pinned or bookmarked folder peeked into, in its own sheet. */
    internal var folderPreview by mutableStateOf<FolderPreview?>(null)

    /** A sheet is open over the browser, which steps back behind it. */
    val sheetOpen: Boolean get() = organizer.task != null || panel != null || folderPreview != null || library.edit != null

    /** The element picker on the page showing, while it runs. */
    var picking by mutableStateOf<PickMode?>(null)
        internal set

    /** What the picker selected last. */
    var picked by mutableStateOf<PickedElement?>(null)
        internal set

    var editingLayout by mutableStateOf(false)
        internal set
    var previewRule by mutableStateOf<String?>(null)
        internal set
    var previewPaused by mutableStateOf(false)
        internal set
    var elementUndo by mutableStateOf<List<List<String>>>(emptyList())
        internal set
    internal var pickerRevision = 0

    /** What Inspect read about the picked element. */
    var inspected by mutableStateOf<InspectedElement?>(null)
        internal set

    /** Private tabs' hidden elements, by tab and host: kept in memory only, and gone with the tab. */
    internal val privateRules = mutableStateMapOf<String, Map<String, List<String>>>()

    /** The download the toast above the bar shows: the latest one, until six seconds after it settles. */
    var downloadToastId by mutableStateOf<String?>(null)
        internal set
    internal var downloadToastTimer: Job? = null

    /** Files saved since the downloads were last looked at, for the dot on the bar's menu. */
    internal var freshDownloads by mutableStateOf(emptySet<String>())

    internal var downloadCue: String? = null

    /** The tab whose page Reader is showing; a new page in it, or another tab, ends Reader. */
    var readerTab by mutableStateOf<String?>(null)
        internal set

    /** The address Reader last opened by itself on (a site that keeps Reader on), so coming back stays quiet. */
    internal var autoReaderUrl: String? = null

    internal val organizer = TabOrganizer(this, strings)

    /** The tab whose card was held, for the pin sheet. */
    var pinTab by mutableStateOf<BrowserTab?>(null)
        internal set

    var zoom by mutableStateOf<Zoom?>(null)
        internal set

    internal var handoff by mutableStateOf<bay.core.HandoffOffer?>(null)
    var toast by mutableStateOf<ToastMessage?>(null)
        internal set
    var topNote by mutableStateOf<TopNote?>(null)
        internal set
    internal var topNoteTimer: Job? = null
    /** The Library's drawer is out. */
    var drawerOpen by mutableStateOf(false)
        private set
    internal val library = LibraryState()

    /** Chromium moves the viewport. Compose removes the controls when the scroll is deliberate. */
    internal val readingBar = ReadingBar()
    internal val barHidden get() = readingBar.hidden
    val barProgress get() = readingBar.progress
    internal var barCover = 0
    internal var minimumCover = 0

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

    /** Private was opened from a space's tab view, which is still what leaving it goes back to. */
    internal var privateOver = false

    /** Private tabs are covered once Bay has been in the background, until the owner unlocks them. */
    var locked by mutableStateOf(false)
        internal set

    internal var toastTimer: Job? = null

    /** Tabs stopped from the mini player or the system's controls: the pause report that follows stays out. */
    internal val stopped = HashSet<String>()

    /** The search that is up, and for a moment the one just left, while its card goes back into the bar (BrowserSearch). */
    internal var searching by mutableStateOf<SearchSession?>(null)

    /** The words now in search's field that are worth coming back to, and those of the last search given up. */
    internal var searchTyped = ""
    internal var searchDraft: SearchDraft? = null

    /** What each loaded page last reported. */
    val navigation = mutableStateMapOf<String, NavigationState>()
    internal val failures = mutableStateMapOf<String, PageFailure>()
    val failure: PageFailure? get() = failures[app.activeTabId]

    /** The loaded pages, the one showing first. */
    var mounted by mutableStateOf(emptyList<String>())
        internal set

    /** The colour at the top of each page, for the strip behind the status bar ([r, g, b]); absent when it has none. */
    val pageColors = mutableStateMapOf<String, List<Double>>()

    /** The colour along each page's bottom edge, for the room under it behind the bar, which the bar takes its look from. */
    val pageBottomColors = mutableStateMapOf<String, List<Double>>()

    /** The page is on screen: not under the tab view or Settings. */
    val pageShows: Boolean get() = hasPage && (!tabsUp || lift.moving && !tabChoicesLocked) && !covered

    /** The colours the page shows along its top and its foot, while it's on screen and they're known. */
    val topColor get() = if (pageShows) pageColor(shownColor(pageColors[app.activeTabId])) else null
    val bottomColor get() = if (pageShows) pageColor(shownColor(pageBottomColors[app.activeTabId] ?: pageColors[app.activeTabId])) else null

    /** Find on page, while it is open over the page showing. */
    var find by mutableStateOf<FindState?>(null)
        internal set

    /** What the blocker stopped on each page, where the engine counts it. */
    val blocked = mutableStateMapOf<String, Int>()

    /** A site shown without blocking until its tab leaves it. */
    var restoredHost by mutableStateOf<String?>(null)
        internal set

    /** The link (or bare image) a long press on the page showing opened the link menu for. */
    var link by mutableStateOf<EngineEvent.LinkPress?>(null)
        internal set
    // The oldest parked page is released first. These views never enter saved state or the tab list.
    internal val parkedPreviews = LinkedHashMap<String, LinkPreview>()
    internal var previewForeground = true
    var preview by mutableStateOf<LinkPreview?>(null)
        internal set

    /** AMP pages each tab already left for their publisher's page. One that comes back stays, so the two never bounce. */
    internal val ampLeft = HashMap<String, MutableSet<String>>()
    internal var findTimer: Job? = null

    internal val views = HashMap<String, BayEngineView>()
    internal val visited = HashMap<String, String>()
    internal val timing = HashMap<String, ScriptTiming>()
    internal val failed = HashSet<String>()
    internal val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    internal val snapshots = Mutex()
    internal val privateHistory = mutableMapOf<String, String>()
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
        app.mediaControl = this::mediaControl
        app.downloadUpdated = this::downloadUpdated
        val owner = java.lang.ref.WeakReference(this)
        Engine.checkDownload = { url, profile, private, decide ->
            owner.get()?.checkDownload(url, profile, private, decide) ?: decide(true)
        }
        // A change to Settings > YouTube reaches the YouTube pages already open.
        scope.launch { snapshotFlow { app.preferences.youtube }.drop(1).collect { applyHiddenToOpenPages() } }
    }

    internal val activeTabIndex by derivedStateOf {
        val id = app.activeTabId
        app.tabs.indexOfFirst { it.id == id }
    }
    val activeTab: BrowserTab? get() = app.tabs.getOrNull(activeTabIndex)

    /** The toolbar, grid and drag targets share the same cards until tabs or their pin bindings change. */
    internal val switcherTabs by derivedStateOf {
        if (app.pinTabs.isEmpty()) app.tabs else {
            val pinned = app.pinTabs.values.toHashSet()
            app.tabs.filterNot { it.id in pinned }
        }
    }

    /** The tab button and its hold menu read the same recent pages throughout a gesture. */
    internal val recentChoices by derivedStateOf {
        val active = activeTab
        if (active == null || tabChoicesLocked) emptyList() else {
            app.tabs.filter { it.id != active.id && it.private == active.private && it.url.isNotEmpty() }
                .sortedByDescending { it.lastVisit }
        }
    }

    /** The toolbar shows the last two pages, or the current one when it is the only one. */
    internal val recentTabs by derivedStateOf {
        if (tabChoicesLocked) emptyList() else recentChoices.take(2).ifEmpty { listOfNotNull(activeTab) }
    }

    /** The tab showing has a page; otherwise the start page shows. */
    val hasPage: Boolean get() = !activeTab?.url.isNullOrEmpty()

    val activeNavigation: NavigationState get() = navigation[app.activeTabId] ?: NavigationState.EMPTY

    internal var selection by mutableStateOf<PageSelection?>(null)

    val engine: SearchEngine get() = searchEngine(app.preferences.searchEngineId, app.preferences.customSearchUrl)

    /** A screen of its own (Settings) is over the browser: no page is active. */
    var covered by mutableStateOf(false)

    internal val clipboard get() = context.getSystemService(ClipboardManager::class.java)
    internal val clipboardText get() = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()

    /** The cards closed last, which can come back until others close. Never a private one. */
    internal class Closed(val close: TabClose, val ids: List<String>, val spaceId: String)

    internal var closed: Closed? = null

    /** The menu a held button of the bar has up. */
    internal val holdMenu = HoldMenu()

    val tabChoicesLocked: Boolean get() = locked && inPrivate

    /** The toast of a tab archived by swiping back past its first page, which a swipe forward right after undoes. */
    internal var swipedAway: Long? = null

    /** Closes Settings when something opens over the page instead (the Library), and opens it at a page; Settings sets both. */
    var leaveSettings: () -> Unit = {}
    var openSettings: (List<bay.core.SettingsPage>) -> Unit = {}

    /** Slides the Library out over the page at one of its lists, with a bookmark folder open or a download in view. */
    fun openLibrary(part: LibraryPart = LibraryPart.BOOKMARKS, folder: String? = null, download: String? = null) {
        if (covered) leaveSettings()
        panel = null
        library.show(part, download)
        if (folder != null && folder != BOOKMARKS_TOP) unfold(folder)
        drawerOpen = true
    }

    fun closeDrawer() {
        drawerOpen = false
    }

    /** Sliding the bar sideways between tabs. */
    val tabSwipe = TabSwipe(this)

    internal var zoomLoading: Job? = null

    /** Where each tab's card sits in the tab view: the page shrinks into it and grows out of it. */
    internal val cardPlaces = CardPlaces()

    /** The page on its way into its card as the tab view opens, or back out of it. */
    val lift = PageLift(this)

    /** A tab card being dragged in the tab view: the space in the bar it's over, which lights up and takes it when let go. */
    var cardDropSpace by mutableStateOf<String?>(null)
        internal set

    /** Where each space sits in the tab view's bar, in the window, for a dragged card to find the one it's over. */
    val spaceDropFrames = mutableMapOf<String, androidx.compose.ui.geometry.Rect>()

    /** Where a dragged card is in the window: held at the end of the spaces' row, it slides the row. */
    var cardDragPoint by mutableStateOf<Offset?>(null)
        internal set

    /**
     * Tabs and sites answered from a saved login whose server hasn't accepted it yet: asking again right after means the
     * saved password is wrong, so that time the sheet asks.
     */
    internal val signedInSilently = mutableSetOf<String>()

    /** Session-only. A preview never unfolds the folder when its page becomes active. */
    val pinFolderToggles = mutableStateMapOf<String, Boolean>()
    internal var tabPlace: TabPlace? = null

    internal data class FolderOrigin(val tab: String, val url: String, val bookmarks: Boolean)
    internal var folderOrigin by mutableStateOf<FolderOrigin?>(null)
    internal val pendingDownloads = mutableSetOf<Pair<String, String>>()

    var readingRevision by mutableStateOf(0)
        internal set

    internal val colorJobs = mutableMapOf<String, Job>()

    /** The address the page showing is at: what it last reported, else its tab's. */
    val activeUrl: String get() = activeNavigation.url.ifEmpty { activeTab?.url.orEmpty() }

    internal val translations = mutableStateMapOf<String, PageTranslation>()

    /** Each bundled font file as base64, read from the APK's assets the first time a page needs it. */
    internal val fontFiles = java.util.concurrent.ConcurrentHashMap<String, String>()

    /** Tabs given one of Bay's fonts on their current page, so a change back to the site's own takes it off again. */
    internal val fontedTabs = HashSet<String>()

    /** Tabs whose page wouldn't take Bay's font, and shows in the phone's instead; Site settings says so. */
    val fontBlocked = androidx.compose.runtime.mutableStateListOf<String>()

    /** Whether the page's own field has the keyboard, which the bar leaves the room to. The screen sets it. */
    var pageTyping by mutableStateOf(false)

    companion object {

        /** Tab pictures are this wide (BaySnapshotWriter.MAX_WIDTH): decoded as they are, wherever they're drawn. */
        const val TAB_PICTURE_WIDTH = 640

        fun blankTab(spaceId: String, url: String = "", privately: Boolean = false): BrowserTab {
            val now = AppModel.now()
            return BrowserTab(UUID.randomUUID().toString(), url, "", null, now, now, null, privately, spaceId, null)
        }
    }
}
