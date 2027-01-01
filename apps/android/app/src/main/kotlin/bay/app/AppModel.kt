package bay.app

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.util.AtomicFile
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.core.Action
import bay.core.BrowserFolder
import bay.core.BrowserPreferences
import bay.core.BrowserSpace
import bay.core.BrowserStore
import bay.core.BrowserTab
import bay.core.CrashLog
import bay.core.DownloadEvent
import bay.core.DownloadItem
import bay.core.Pairing
import bay.core.PhoneSync
import bay.core.PinnedSite
import bay.core.StoreObserver
import bay.core.StoreRevisions
import bay.core.SyncObserver
import bay.core.SyncType
import bay.core.SyncView
import bay.core.TabClose
import bay.core.TabEdit
import bay.core.resolveLink
import bay.engine.Engine
import bay.engine.MediaControl
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.withContext
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * The app's view of the core: the browser store's slices screens read, and sync's view, refreshed whenever either
 * changes. Every change goes through the core; nothing here edits state of its own.
 */
class AppModel(context: Context, barTitle: String) {
    private val application = context.applicationContext
    private val documents = context.filesDir.absolutePath
    val reading = bay.core.ReadingProgress(documents)
    val store: BrowserStore = BrowserStore.open(documents, UUID.randomUUID().toString(), now())
    val http = UrlConnectionHttp()
    // A destination check only needs the headers, even when a site refuses HEAD and the core retries with GET.
    internal val linkProbe = UrlConnectionHttp(readBody = false)
    val telemetry = (context.applicationContext as BayApplication).telemetry
    val sync = PhoneSync(store, http, KeystoreSecrets(context), documents, deviceName(context), barTitle, null).also { it.attachReading(reading, telemetry) }

    /** Fetches sites' icons from the sites themselves into the app's files; [favicons] lists what it has kept. */
    val iconFetcher = bay.core.Favicons(store, http, documents)

    /** Sign-ins saved from the HTTP sign-in sheet, in the keystore. */
    val logins = bay.core.SavedLogins(KeystoreSecrets(context))

    /** The crashes kept for Settings › Report a problem: the one the application records into. */
    val crashLog: CrashLog = (context.applicationContext as BayApplication).crashLog

    var spaces by mutableStateOf(emptyList<BrowserSpace>())
        private set
    var activeSpaceId by mutableStateOf("")
        private set
    /** The tab showing; empty while Private shows and has none open. */
    var activeTabId by mutableStateOf("")
        private set

    /** Private is on screen in place of a space. [activeSpaceId] is then the space underneath, which leaving goes back to. */
    var showingPrivate by mutableStateOf(false)
        private set
    var privateTabCount by mutableStateOf(0)
        private set

    /** The tabs of the side showing, a space's or Private's, in list order. */
    var tabs by mutableStateOf(emptyList<BrowserTab>())
        private set

    /**
     * Every space's tabs and then the private ones, read once a change: decoding them from the store costs a pass over every tab, which code that
     * asks often (a page's events, the mini player) shouldn't pay each time.
     */
    var allTabs = emptyList<BrowserTab>()
        private set
    internal var tabSpaces = emptyMap<String, String>()
        private set
    var preferences by mutableStateOf<BrowserPreferences>(store.preferences())
        private set
    var syncView by mutableStateOf<SyncView>(sync.view())
        private set

    /** Where the link check's link ended, while the stand-in screens prove the HTTP client. */
    var resolved by mutableStateOf<String?>(null)
        private set

    /** Downloads, newest first. */
    var downloads by mutableStateOf(emptyList<DownloadItem>())
        private set

    /** The space's pinned pages: Essentials and rows. */
    var pinBadges by mutableStateOf(emptyMap<String, bay.core.PinBadge>())
        private set
    var pins by mutableStateOf(emptyList<PinnedSite>())
        private set

    /** Pinned homes and their current pages can differ. A duplicate address is still its own card. */
    var pinTabs by mutableStateOf(emptyMap<String, String>())
        private set
    var tabPairs by mutableStateOf(emptyList<bay.core.TabPair>())
        private set
    var tabGroups by mutableStateOf(emptyList<bay.core.TabGroup>())
        private set

    /** The space's folders of pinned rows. */
    var folders by mutableStateOf(emptyList<BrowserFolder>())
        private set

    /** Saved site icons (local file addresses) by host. */
    var favicons by mutableStateOf(emptyMap<String, String>())
        private set

    /** The store's revision: sheets that read the store directly (history, the archive, bookmarks) redraw when it moves. */
    val revision get() = revisions.store

    /** The revision each part of the store was last read at: a list of one part is read again only when that part moves. */
    var revisions by mutableStateOf(StoreRevisions(0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u))
        private set
    private var loaded = false

    /** Hears the system's media controls (the media notification): the screen showing the media sets it. */
    var mediaControl: ((MediaControl) -> Unit)? = null

    /** Hears each download update once the store has it, for the download toast. */
    var downloadUpdated: ((DownloadEvent) -> Unit)? = null

    private val main = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val wallpaperFile = File(context.filesDir, "BayWallpaper.png")
    private val resolver = context.applicationContext.contentResolver
    internal var wallpaperPhoto by mutableStateOf<WallpaperPhoto?>(null)
        private set
    val wallpaperDark: Boolean?
        get() = if (preferences.wallpaper == bay.core.WallpaperId.PHOTO) wallpaperPhoto?.contrast?.darkSurface else null
    var savingWallpaper by mutableStateOf(false)
        private set

    /** Decode off the UI thread while the system picker grants us access. Keep only a bounded, metadata-free copy. */
    fun selectWallpaper(uri: Uri, failed: () -> Unit) {
        if (savingWallpaper) return
        savingWallpaper = true
        scope.launch {
            val photo = withContext(Dispatchers.IO) {
                runCatching {
                    require(uri.scheme == "content")
                    decodeWallpaper(ImageDecoder.createSource(resolver, uri), wallpaperFile)
                }.getOrNull()
            }
            savingWallpaper = false
            if (photo == null) return@launch failed()
            wallpaperPhoto = photo
            dispatch(Action.Wallpaper(bay.core.WallpaperId.PHOTO, Uri.fromFile(wallpaperFile).toString()))
        }
    }

    /** What the content blocker is doing, for Settings. */
    var blockerStatus by mutableStateOf<BlockerStatus>(BlockerStatus.Off)
        private set
    // Made on first use, after the engine has started.
    private val blocker by lazy { ContentBlocker(context.applicationContext, documents, http, scope) { blockerStatus = it } }
    private var cycles: Job? = null
    private var kick: Job? = null
    private var pairing: Job? = null

    /** Follows a link's redirects without opening it, as the link menu will. */
    fun resolve(url: String) {
        scope.launch { resolved = resolveLink(linkProbe, url) ?: "no answer" }
    }

    init {
        // Reuse the decoded bitmap for the entire session, even when switching back from a built-in.
        if (preferences.wallpaperPhoto != null) scope.launch {
            val photo = withContext(Dispatchers.IO) {
                runCatching { decodeWallpaper(ImageDecoder.createSource(wallpaperFile)) }.getOrNull()
            }
            if (wallpaperPhoto == null) wallpaperPhoto = photo
        }
        // Downloads keep reporting after their tab closes, so the store hears them here.
        Engine.start(
            downloads = { update ->
                // Record a start before another request can check this profile on the UI thread.
                val report = Runnable {
                    store.dispatch(Action.Download(update, now()))
                    downloadUpdated?.invoke(update)
                }
                if (Looper.myLooper() == Looper.getMainLooper()) report.run() else main.post(report)
            },
            media = { control -> mediaControl?.invoke(control) },
        )
        store.observe(object : StoreObserver {
            override fun changed(revision: ULong) {
                main.post { storeChanged() }
            }
        })
        sync.observe(object : SyncObserver {
            override fun changed(view: SyncView) {
                main.post { syncView = view }
            }
        })
        refresh()
        // The icons of sites Bay shows without one, once a launch.
        scope.launch { telemetry.iconFill(iconFetcher.fillKnown(), now()) }
    }

    /**
     * The model follows the change at once, so the code that dispatched it reads the new state: the store's own notice
     * comes a turn later. A tab opened from a link at launch read the old active tab and mounted it, and that tab's
     * page took the window's compositor from the link's for a frame, which left the link's page blank.
     */
    fun dispatch(action: Action): Boolean {
        if (action is Action.ClearHistory) reading.clearSpace(action.spaceId)
        return store.dispatch(action).also { changed -> if (changed) refresh() }
    }

    internal fun openHistoryTabs(urls: List<String>): List<String> =
        store.openHistoryTabs(activeSpaceId, urls, now()).also { if (it.isNotEmpty()) refresh() }

    internal fun restoreTabs(ids: List<String>): Int =
        store.restoreTabs(ids, now()).toInt().also { if (it > 0) refresh() }

    /** Clears what the store keeps of [choice] in every space. The engine's part, which is returned, is still to be done. */
    fun clearBrowsingData(choice: bay.core.ClearChoice): bay.core.EngineClear {
        val left = store.clearBrowsingData(choice, UUID.randomUUID().toString(), now())
        if (left.reading) reading.clearSpace(null)
        refresh()
        return left
    }

    fun importTabs(tabs: List<bay.core.ImportedTab>, archive: Boolean): Int =
        store.importTabs(tabs, archive, now()).toInt().also { if (it != 0) refresh() }

    fun jumpTab(forward: Boolean): Boolean =
        store.jumpTab(forward, now()).also { if (it) refresh() }

    fun editTabs(action: Action): TabEdit? = store.editTabs(action)?.also { refresh() }

    fun undoTabEdit(edit: TabEdit) {
        if (!store.undoTabEdit(edit)) return
        refresh()
        if (tabs.firstOrNull { it.id == activeTabId }?.private == false) {
            telemetry.browserAction(bay.core.BrowserAction.EDIT_UNDONE, now())
        }
    }

    fun removeListed(kind: bay.core.ListedKind, ids: List<String>): bay.core.ListedRemoval? =
        store.removeListed(kind, activeSpaceId, ids)?.also { refresh() }

    fun undoRemoval(removal: bay.core.ListedRemoval): Boolean = store.undoRemoval(removal).also { if (it) refresh() }

    /** Puts a page on the start page, after the Essentials there are. */
    fun addEssential(url: String, title: String): TabEdit? =
        store.addEssential(activeSpaceId, UUID.randomUUID().toString(), url, title)?.also { refresh() }

    fun closeTabs(ids: List<String>, fallback: BrowserTab, archive: Boolean): TabClose? =
        store.closeTabs(ids, fallback, archive, now()).also { refresh() }

    /** The pages open in a space, those opened from its pins too. */
    fun spacePages(id: String): List<BrowserTab> = allTabs.filter { it.spaceId == id && !it.private && it.url.isNotEmpty() }

    fun archiveSpace(id: String): TabClose? =
        store.archiveSpace(id, UUID.randomUUID().toString(), now()).also { refresh() }

    fun undoClose(close: TabClose) {
        val count = store.undoClose(close)
        if (count == 0u) return
        refresh()
        telemetry.tabsReopened(count, now())
    }

    /** Private's tab view or the private tab last shown, in place of the space. */
    fun showPrivate(): Boolean = store.showPrivate().also { if (it) refresh() }

    /** Back to the space and the tab underneath. The private tabs stay open. */
    fun leavePrivate(): Boolean = store.leavePrivate().also { if (it) refresh() }

    /** Closes private tabs for good, and says how many there were: nothing is kept to bring them back. */
    fun closePrivateTabs(ids: List<String>): Int = store.closePrivateTabs(ids).toInt().also { if (it > 0) refresh() }

    /** Opens `tab` on its own side in place of the empty tab `leaving`, in one change. */
    fun openAcross(tab: BrowserTab, leaving: String): Boolean = store.openAcross(tab, leaving).also { if (it) refresh() }

    /** Saves at once: as the app leaves the foreground. */
    fun flush() {
        runCatching { store.flush() }
    }

    /** The bang list: the one saved here (or Bay's own), and a newer one once a day. */
    @Volatile private var bangs: bay.core.BangList? = null

    /** Puts the saved bang list in use, and asks for a newer one when a day has gone by. */
    fun refreshBangs() {
        scope.launch(Dispatchers.IO) {
            val list = bangs ?: bay.core.BangList.open(documents).also { bangs = it }
            val request = list.request(now()) ?: return@launch
            val response = runCatching { http.send(request) }.getOrNull() ?: return@launch
            list.answer(response, now())
        }
    }

    /** Syncs every half minute while Bay is in front. */
    fun startSyncing() {
        cycles?.cancel()
        cycles = scope.launch {
            while (isActive) {
                scope.launch(Dispatchers.IO) { telemetry.tick(http, now()) }
                cycle()
                delay(CYCLE_MS)
            }
        }
    }

    fun stopSyncing() {
        cycles?.cancel()
        kick?.cancel()
    }

    fun syncNow() {
        scope.launch { cycle() }
    }

    /** One cycle. Once started it runs to its end: cancelling the job waiting on it would throw away what it read. */
    private suspend fun cycle() = finishSync { sync.syncNow() }

    /** Shows a code and asks every two seconds whether a computer has let this phone in. */
    fun pair() {
        pairing?.cancel()
        pairing = scope.launch(syncDispatcher) {
            var state: Pairing? = sync.startPairing()
            while (isActive && state is Pairing.Waiting) {
                delay(PAIRING_POLL_MS)
                // A poll that finds the phone let in goes on to join, even if the code's page closes meanwhile.
                state = finishSync { sync.pollPairing() }
            }
        }
    }

    fun cancelPairing() {
        pairing?.cancel()
        scope.launch(syncDispatcher) { sync.cancelPairing() }
    }

    /** Joins with the recovery phrase; the problem with it when it doesn't read. */
    suspend fun join(phrase: String): String? = finishSync {
        runCatching { sync.joinWithPhrase(phrase) }.exceptionOrNull()?.message
    }

    fun setSyncType(kind: SyncType, on: Boolean) {
        scope.launch(syncDispatcher) { sync.setType(kind, on) }
    }

    internal var leavingSync = false
        private set

    fun leave() {
        if (leavingSync) return
        leavingSync = true
        clearWidgetTabs(application)
        scope.launch {
            try {
                finishSync { sync.leave() }
            } finally {
                leavingSync = false
            }
        }
    }

    private fun storeChanged() {
        // A change dispatched from here has been followed already.
        if (store.revision() != revision) refresh()
        // A change to what syncs: a cycle a moment later, once a burst of changes has settled.
        kick?.cancel()
        kick = scope.launch {
            delay(AFTER_CHANGE_MS)
            cycle()
        }
    }

    /** Reads back the parts of the store that moved since the last time. */
    private fun refresh() {
        // Noted first: a change landing while this reads still moves the revision past it, so its notice reads again.
        val now = store.revisions()
        val before = revisions.takeIf { loaded }
        loaded = true
        fun moved(part: (StoreRevisions) -> ULong) = before == null || part(before) != part(now)
        if (moved { it.spaces }) spaces = store.spaces()
        val place = activeSpaceId to showingPrivate
        if (moved { it.tabs }) readTabs()
        if (moved { it.preferences }) {
            preferences = store.preferences()
            blocker.follow(preferences)
        }
        if (moved { it.downloads }) downloads = store.downloads()
        // Private shows nothing of the space underneath.
        val space = activeSpaceId.takeUnless { showingPrivate }
        if (moved { it.pins } || place != (activeSpaceId to showingPrivate)) {
            pins = space?.let(store::pinnedSites).orEmpty()
            pinTabs = if (space == null || pins.isEmpty()) emptyMap() else store.pinTabs(space)
            tabPairs = space?.let(store::tabPairs).orEmpty()
            tabGroups = space?.let(store::tabGroups).orEmpty()
            folders = space?.let(store::folders).orEmpty()
        }
        // The badges come from the titles of the tabs on the pins' pages, and a site's setting hides them.
        if (moved { it.pins } || moved { it.tabs } || moved { it.preferences }) {
            pinBadges = if (space == null || pins.isEmpty()) emptyMap() else store.pinBadges(space)
        }
        if (moved { it.favicons }) {
            val icons = store.favicons()
            // Clearing history or browsing data drops icons: their files go too.
            if (icons.size < favicons.size) iconFetcher.forgetDropped()
            favicons = icons
        }
        revisions = now
    }

    private fun readTabs() {
        activeSpaceId = store.activeSpaceId()
        showingPrivate = store.showingPrivate()
        // Decode tabs once across UniFFI, retaining the order of store.sideTabs().
        allTabs = store.tabs()
        val activeSpace = activeSpaceId
        tabs = if (showingPrivate) {
            allTabs.filter { it.private }
        } else {
            allTabs.filter { !it.private && it.spaceId == activeSpace }
        }
        // An empty Private has no tab. The store then still names the space's, whose page has no place on this side.
        activeTabId = store.activeTabId().takeIf { id -> !showingPrivate || tabs.any { it.id == id } }.orEmpty()
        // Moving a sleeping tab or undoing the move reuses its ID. Its saved Chromium
        // session belongs to the old profile, even when there is no live view to replace.
        tabSpaces = allTabs.associate { tab ->
            val previous = tabSpaces[tab.id]
            if (previous != null && previous != tab.spaceId) Engine.discardTabState(application, tab.id)
            tab.id to tab.spaceId
        }
        privateTabCount = allTabs.count { it.private }
        val hasPrivate = privateTabCount > 0
        if (hasPrivate != privateSession) {
            privateSession = hasPrivate
            Engine.setPrivateSessionActive(hasPrivate)
        }
    }

    /** Whether the engine keeps the private session for tabs whose views are unloaded. */
    private var privateSession = false

    companion object {
        private const val CYCLE_MS = 30_000L
        private const val AFTER_CHANGE_MS = 3_000L
        private const val PAIRING_POLL_MS = 2_000L

        /** Milliseconds since 1970, as the store's timestamps are. */
        fun now(): Long = System.currentTimeMillis()

        /** The name the person gave the phone, else its model. */
        private fun deviceName(context: Context): String =
            Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL ?: "Android"
    }
}


internal data class WallpaperPhoto(val image: ImageBitmap, val contrast: bay.core.WallpaperContrast)

private fun decodeWallpaper(source: ImageDecoder.Source, destination: File? = null): WallpaperPhoto? {
    val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        val scale = 2048.0 / maxOf(info.size.width, info.size.height)
        if (scale < 1) decoder.setTargetSize(maxOf(1, (info.size.width * scale).toInt()), maxOf(1, (info.size.height * scale).toInt()))
    }
    val samples = List(32 * 32) { index ->
        bitmap.getPixel((index % 32 * 2 + 1) * bitmap.width / 64, (index / 32 * 2 + 1) * bitmap.height / 64).toUInt()
    }
    val contrast = bay.core.wallpaperContrast(samples) ?: return null
    if (destination != null) {
        val file = AtomicFile(destination)
        val stream = file.startWrite()
        try {
            check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
            file.finishWrite(stream)
        } catch (error: Exception) {
            file.failWrite(stream)
            throw error
        }
    }
    return WallpaperPhoto(bitmap.asImageBitmap(), contrast)
}
