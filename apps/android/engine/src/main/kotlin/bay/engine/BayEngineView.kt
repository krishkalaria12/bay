package bay.engine

import android.Manifest
import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.PixelFormat
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.OpenableColumns
import android.util.Log
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.webkit.MimeTypeMap
import android.widget.FrameLayout
import org.bay.engine.BayTab
import org.bay.engine.BayTabClient
import org.chromium.content_public.browser.RenderCoordinates
import org.chromium.content_public.browser.SurfaceInputTransferHandlerMap
import org.json.JSONArray
import org.json.JSONObject
import kotlin.coroutines.suspendCoroutine

/**
 * A page in Bay's own Chromium (org.bay.engine.BayTab), with the same props, events and functions as iOS's WebKit
 * view. Content blocking, cosmetic filtering and scriptlets run inside the engine for every request and frame; page
 * scripts run in an isolated world.
 */
@SuppressLint("ViewConstructor")
class BayEngineView(context: Context) : FrameLayout(context) {
  /** Everything the view reports, on the main thread. */
  var onEvent: ((EngineEvent) -> Unit)? = null

  private fun emit(event: EngineEvent) {
    onEvent?.invoke(event)
  }

  /** The page, once the engine has started and the first props have applied; null before and after. */
  private var tab: BayTab? = null
  private var tabIsPrivate = false
  private var disposed = false
  private var startedLoading = false
  private var pendingRestore: Any? = null
  /** What to open once the tab exists: an address `load` was given, or else the initial one. */
  private var pendingLoad: String? = null
  private var pendingInitial: String? = null
  private var wasLoading = false
  private var monitor: PageMonitor? = null
  val work: PageWork get() = monitor?.work ?: PageWork()
  val interrupted: Boolean get() = monitor?.interrupted == true
  val documentToken: Any? get() = monitor?.document
  private var nextRequest = 0
  private val pendingDialogs = mutableMapOf<String, Int>()
  private val pendingAuth = mutableMapOf<String, Int>()
  private val pendingPermissions = mutableMapOf<String, PendingPermission>()
  private val pendingExternal = mutableMapOf<String, String>()
  private val density = resources.displayMetrics.density
  private var scrollOffset = 0.0
  private val snapshots = BaySnapshotWriter(context)
  private val fullscreen = BayFullscreen(context)
  private val gestures = BayPageGestures(this, object : BayPageGestures.Page {
    override val view: View get() = tab?.view ?: this@BayEngineView
    override val hasPage: Boolean get() = !disposed && !tab?.url.isNullOrEmpty()
    override val isLoading: Boolean get() = tab?.isLoading == true
    override val pullToRefreshEnabled: Boolean get() = this@BayEngineView.pullToRefreshEnabled
    override val isAtTop: Boolean get() = scrollOffset <= 0.0
    override fun canGoBack() = tab?.canGoBack() == true
    override fun canGoForward() = tab?.canGoForward() == true
    override fun goBack() = this@BayEngineView.goBack()
    override fun goForward() = this@BayEngineView.goForward()
    override fun reload() = this@BayEngineView.reload()
    override val swipeMode: String get() = this@BayEngineView.swipeMode
    override fun pastHistory(back: Boolean) {
      emit(EngineEvent.SwipedPast(back))
    }
  })

  var isLinkPreview = false
    set(value) {
      field = value
      if (!value) previewAddress = null
    }
  var previewAddress: String? = null
  var pullToRefreshEnabled = true
  var refreshBackground = android.graphics.Color.WHITE

  /** Swipe to navigate (C5): "anywhere" on the page, "edges", or "off". */
  var swipeMode = "edges"

  /**
   * Open app links in (C12, C19): "app" hands a link tapped in the page to another site to the app that claims it
   * (Android's verified app links, never another browser); "browser" keeps every web link in Bay.
   */
  var appLinks = "app"

  /** Private pages use the private session's profile (BayEngineBackend), which ends with the session. Set at creation. */
  var isPrivate = false
    set(value) {
      if (field == value) return
      field = value
      // A tab that hasn't loaded anything yet moves to the right profile; one that has keeps its own.
      if (tab != null && !startedLoading) {
        destroyTab()
        createTab()
      }
    }

  /**
   * The space whose profile (cookies, storage, cache) the page uses, as each desktop space has its own. A page that
   * has loaded moves to the new space's profile and opens its address again there.
   */
  var profile = BayEngineBackend.PERSONAL_PROFILE
    set(value) {
      if (field == value) return
      field = value
      val current = tab ?: return
      if (tabIsPrivate) return
      val address = current.url?.takeIf { startedLoading && isWebUrl(Uri.parse(it)) }
      cancelPageRequests()
      destroyTab()
      startedLoading = false
      wasLoading = false
      // A saved session from the previous profile must not start a second navigation here.
      createTab(restore = false)
      if (address != null) load(address)
    }

  /** Hidden tabs stay mounted; keep them out of TalkBack. */
  var isActive = true
    set(value) {
      val was = field
      field = value
      tab?.view?.importantForAccessibility = accessibility()
      if (value) lastActive = this
      // The tab on screen draws: it takes the window's one compositor from the tab that had it.
      if (value && !was) {
        takeSurface()
        monitor?.activated()
      }
      // Leaving the screen is a good moment to save (B6): the tab may be the next one unmounted for memory.
      if (was && !value) {
        // A video that fills the screen belongs to the page: another tab never opens under it.
        if (fullscreen.isShowing) tab?.exitFullscreen()
        saveState()
        checkFrames()
      }
    }

  /**
   * Puts the page on the window's compositor. A page that has finished loading sends no new frame of its own, so the
   * new surface would stay blank until it next changed: hiding and showing it again makes its renderer draw one, as a
   * tab switch does in Chrome. The surface has no size until it's laid out, and a page that hears of that is left zoomed
   * all the way out, so it's given its own size while hidden. One stopped in a dialog can't draw: it waits for the answer.
   */
  private fun takeSurface() {
    val current = tab ?: return
    drawsOnAnswer = pendingDialogs.isNotEmpty()
    if (drawsOnAnswer) return
    if (isSuspended) return current.showPage()
    current.setVisible(false)
    current.showPage()
    val page = current.view
    if (page.width > 0 && page.height > 0) current.webContents.setSize(page.width, page.height)
    current.setVisible(true)
  }

  /** The page came on screen stopped in a dialog: it draws once the last one is answered. */
  private var drawsOnAnswer = false

  private fun dialogAnswered() {
    // The page may ask again right away; it runs on for a moment first.
    if (drawsOnAnswer) postDelayed({ if (drawsOnAnswer && isActive && pendingDialogs.isEmpty()) takeSurface() }, DIALOG_SETTLE_MS)
  }

  /** Hidden tabs that aren't playing media stop drawing, and their timers slow. */
  var isSuspended = false
    set(value) {
      if (field == value) return
      field = value
      tab?.setVisible(!value)
    }

  /** Retain the document only. A parked child cannot answer prompts, play audio or take the compositor. */
  fun parkPreview() {
    if (!isLinkPreview || disposed) return
    cancelPageRequests()
    isActive = false
    isSuspended = true
    tab?.webContents?.apply {
      setAudioMuted(true)
      suspendAllMediaPlayers()
    }
    (parent as? android.view.ViewGroup)?.removeView(this)
    if (lastActive === this) lastActive = null
  }

  fun resumePreview() {
    if (!isLinkPreview || disposed) return
    isSuspended = false
    isActive = true
    tab?.webContents?.setAudioMuted(false)
  }

  /** Desktop site (B12): the site is asked again as a desktop browser; changing it reloads the page. */
  var desktopMode = false
    set(value) {
      if (field == value) return
      field = value
      tab?.setDesktopMode(value)
    }

  /**
   * How much of the page's bottom the app's bar covers, in pixels; 0 for none (a fullscreen site). The page keeps its
   * size: Chromium treats the bar as its bottom toolbar, lifting what the page pins to its bottom above it while it
   * shows, sliding it away with the page as it scrolls down and back as it scrolls up (EngineEvent.BarMoved).
   */
  var barHeight = 0
    set(value) {
      if (field == value) return
      field = value
      tab?.let(::fitBar)
    }

  /**
   * Fixed bottom inset in pixels: system navigation, or the full bar when touch exploration is on.
   * Chromium slides only the rest, keeping the page surface at a stable size throughout a scroll.
   */
  var barMinHeight = 0
    set(value) {
      if (field == value) return
      field = value
      tab?.let(::fitBar)
    }

  private val slidingBar get() = (barHeight - barMinHeight).coerceAtLeast(0)

  private fun fitBar(tab: BayTab) {
    tab.setBottomControlsHeight(slidingBar)
    (tab.view.layoutParams as? LayoutParams)?.let { params ->
      if (params.bottomMargin != barMinHeight) {
        params.bottomMargin = barMinHeight
        tab.view.layoutParams = params
      }
    }
  }

  /** Brings the bar back with the page's room for it, as a new page does. */
  fun showBar() {
    tab?.showBrowserControls(true)
  }

  /** Brings the bar back over a page left at its end, and the end up from under it. */
  fun showBarAtEnd() {
    liftingEnd = true
    showBar()
  }

  /** The page's end is still to follow the bar up, unless a finger takes the page first. */
  private var liftingEnd = false

  /**
   * Scrolls the page by the room the bar took, once the bar is all there: the page takes one step while it still moves
   * and no more. As the wheel's scroll, because that is the one kind that leaves the bar where it is, and the page's own
   * scripts don't know of the room under the bar. At the page's edge, where no scrolling box of its own is likely to be.
   */
  private fun liftEnd() {
    liftingEnd = false
    val view = tab?.view ?: return
    val notch = ViewConfiguration.get(context).scaledVerticalScrollFactor
    if (notch <= 0f) return
    val pointer = MotionEvent.PointerProperties().apply { toolType = MotionEvent.TOOL_TYPE_MOUSE }
    val at = MotionEvent.PointerCoords().apply {
      x = 1f
      y = view.height / 2f
      setAxisValue(MotionEvent.AXIS_VSCROLL, -slidingBar / notch)
    }
    val now = SystemClock.uptimeMillis()
    val event = MotionEvent.obtain(
      now, now, MotionEvent.ACTION_SCROLL, 1, arrayOf(pointer), arrayOf(at), 0, 0, 1f, 1f, 0, 0,
      InputDevice.SOURCE_MOUSE, 0,
    )
    view.dispatchGenericMotionEvent(event)
    event.recycle()
  }

  /** Blink's own forced dark mode for this tab: pages without a dark look of their own are drawn dark. */
  var forceDark = false
    set(value) {
      if (field == value) return
      field = value
      tab?.setForceDark(value)
    }

  /** Private history lasts only until this private tab closes. It never enters the file-backed store. */
  var privateHistory: String? = null

  fun takePrivateHistory(): String? =
    if (isPrivate && !disposed && !interrupted) tab?.saveState() else null

  /** The tab's saved state (B6): its tab id, or null for private tabs. */
  var stateKey: String? = null
    set(value) {
      if (field == value) return
      field = value
      if (tab != null && !startedLoading) {
        restoreState()
        openInitialUrl()
      }
    }

  init {
    live.add(this)
    // A turn later, so the first props (`private` in particular) have applied.
    post {
      if (disposed) return@post
      BayEngineBackend.whenStarted(context, ready = { if (!disposed && tab == null) createTab() }, failed = {
        if (!disposed) emit(EngineEvent.Failure(pendingLoad ?: pendingInitial ?: "", "engine-failed", "Bay's engine didn't start."))
      })
    }
  }

  // MARK: The tab

  /** Pages are told the look the app has (`prefers-color-scheme`): dark in night mode. */
  private fun prefersDark(configuration: Configuration) =
    configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

  /** Night mode turned on or off while Bay runs (the activity keeps itself through it): pages hear it at once. */
  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    tab?.setPrefersDark(prefersDark(newConfig))
  }

  private fun createTab(restore: Boolean = true) {
    val activity = activityFor(context) ?: Engine.host?.currentActivity
    if (activity == null) {
      Log.e("BayEngine", "A page view without an activity can't show a page.")
      return
    }
    // The page draws on a SurfaceView under the window, seen through the hole it punches. The engine's tab view keeps
    // the SurfaceView from asking for a transparent region (a stale one left a strip over Bay's sheets), and that ask
    // is also what makes an opaque window translucent: without it the window covers the page in black.
    activity.window.setFormat(PixelFormat.TRANSLUCENT)
    tabIsPrivate = isPrivate
    val session = if (tabIsPrivate) BayEngineBackend.acquirePrivateProfile() else BayEngineBackend.profileFor(profile)
    val created = BayTab(activity, session, client)
    tab = created
    monitor = PageMonitor(created, { isActive }, ::emit)
    created.view.importantForAccessibility = accessibility()
    created.setDesktopMode(desktopMode)
    created.setForceDark(forceDark)
    created.setPrefersDark(prefersDark(activity.resources.configuration))
    created.setVisible(!isSuspended)
    if (isLinkPreview && isSuspended) created.webContents.setAudioMuted(true)
    addView(created.view, 0, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    fitBar(created)
    if (isActive) {
      lastActive = this
      created.showPage()
    }
    val address = pendingLoad
    pendingLoad = null
    if (address != null) return load(address)
    if (restore) restoreState()
    openInitialUrl()
  }

  private fun destroyTab() {
    pendingRestore = null
    val closing = tab ?: return
    gestures.cancel()
    // Sleeping another tab must not dismiss the visible page's system file picker.
    if (monitor?.picking == true) BayFileChooser.cancelPending()
    monitor?.dispose()
    monitor = null
    tab = null
    removeView(closing.view)
    closing.destroy()
    if (tabIsPrivate) BayEngineBackend.releasePrivateProfile()
  }

  private fun accessibility() = if (isActive) IMPORTANT_FOR_ACCESSIBILITY_AUTO else IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS

  // MARK: Navigation

  fun load(address: String) {
    check(!disposed) { "This page view has been disposed." }
    require(isWebUrl(Uri.parse(address))) { "Only HTTP and HTTPS addresses can be opened." }
    pendingRestore = null
    pendingInitial = null
    startedLoading = true
    val current = tab
    if (current == null) {
      // Opens once the engine has started (createTab).
      pendingLoad = address
      emitState(pending = address)
      return
    }
    monitor?.navigate()
    cancelPageRequests()
    // Use the same query policy as Copy and Share, even on older engine builds.
    val target = bay.core.cleanUrl(address)
    current.loadUrl(target)
    // The engine reports a start once the request goes out; report the load now, as WebKit does.
    emitState(pending = target)
  }

  /** Loads once, when the view is created, unless a navigation already started. Invalid addresses are ignored. */
  fun loadInitial(address: String?) {
    if (startedLoading || disposed || address.isNullOrEmpty() || !isWebUrl(Uri.parse(address))) return
    pendingInitial = address
    if (tab != null) post { openInitialUrl() }
  }

  private fun openInitialUrl() {
    if (!disposed && !startedLoading && pendingRestore == null && tab != null) pendingInitial?.let(::load)
  }

  fun goBack() {
    if (tab?.canGoBack() != true) return
    monitor?.navigate()
    tab?.goBack()
  }

  fun goForward() {
    if (tab?.canGoForward() != true) return
    monitor?.navigate()
    tab?.goForward()
  }

  fun reload() {
    if (interrupted) {
      tab?.url?.takeIf { isWebUrl(Uri.parse(it)) }?.let(::load)
      return
    }
    monitor?.navigate()
    tab?.reload()
  }

  fun reloadWithoutCache() {
    monitor?.navigate()
    tab?.webContents?.navigationController?.reloadBypassingCache(true)
  }

  /** BayTab forgets grants on document replacement. Refuse unanswered requests first. */
  fun resetPagePermissions() {
    cancelPageRequests()
    reload()
  }

  fun stop() {
    pendingRestore = null
    pendingInitial = null
    gestures.abortRefresh()
    tab?.stop()
    emitState()
  }

  /** Downloads `url` as this page would load it, with its cookies; false without a page to do it. */
  fun download(url: String): Boolean {
    val current = tab ?: return false
    emit(EngineEvent.Download(url))
    current.download(url)
    return true
  }

  // MARK: State (B6) and snapshots

  /** Includes cross-origin entries, even after Chromium rebuilds the back/forward list. */
  val historyIndex: Int get() = tab?.webContents?.navigationController?.lastCommittedEntryIndex ?: -1

  /** Restores the tab's back/forward history before its first load. */
  private fun restoreState() {
    pendingRestore = null
    if (isPrivate) {
      val history = privateHistory
      privateHistory = null
      if (history != null) restoreHistory(history)
      return
    }
    val key = stateKey ?: return
    val request = Any()
    pendingRestore = request
    BayEngineTabStates.load(context, key, profile) { state ->
      // A navigation, profile change or disposal retires the request, even if the tab ID is reused.
      if (pendingRestore !== request) return@load
      pendingRestore = null
      if (state != null) restoreHistory(state)
      openInitialUrl()
    }
  }

  private fun restoreHistory(state: String) {
    if (tab?.restoreState(state) != true) return
    startedLoading = true
    pendingInitial = null
    emitState()
  }

  /** Saves the page state for `stateKey` now; private tabs leave nothing behind. */
  fun saveState() {
    if (disposed || isPrivate || interrupted || pendingRestore != null) return
    val key = stateKey ?: return
    val state = tab?.saveState() ?: return
    BayEngineTabStates.save(context, key, profile, state)
  }

  /** The compositor is about to move to a preview. Keep this frame in memory, including in private tabs. */
  fun previewBackdrop(ready: (android.graphics.Bitmap?) -> Unit) {
    val current = tab
    if (disposed || current == null || !isActive) return ready(null)
    current.captureSnapshot(BaySnapshotWriter.MAX_WIDTH) { ready(it) }
  }

  /** A JPEG of the page in the app cache, as a file URI, or null before the page has drawn. */
  suspend fun snapshot(): String? = suspendCoroutine { snapshot(it.asPromise()) }

  fun checkFrames(done: (Boolean) -> Unit = {}) {
    if (disposed || isLinkPreview) return done(false)
    val observer = monitor ?: return done(false)
    observer.checkFrames({ PageScript.WATCH_ACTIVITY.source(context) }, done)
  }

  /** Runs a page script (the body of an async function) in Bay's isolated world; answers with its result as JSON. */
  suspend fun evaluate(script: String): String = suspendCoroutine { evaluate(script, it.asPromise()) }

  fun snapshot(promise: Promise) {
    val current = tab
    if (disposed || isSuspended || current == null || current.url.isEmpty()) {
      promise.resolve(null)
      return
    }
    current.captureSnapshot(BaySnapshotWriter.MAX_WIDTH) { bitmap ->
      if (bitmap == null) promise.resolve(null) else snapshots.write(bitmap, promise)
    }
  }

  /**
   * The colours the page shows along its top and bottom edges, as drawn ([r, g, b] each), or null before it has drawn.
   * Read from a thumbnail of the page rather than its styles: a video, a picture or a canvas under the edge has no
   * background colour to read, and Shorts' white page behind a dark video read as white.
   */
  suspend fun edgeColors(): Pair<List<Double>, List<Double>>? = suspendCoroutine { done ->
    val current = tab
    if (disposed || isSuspended || current == null || current.url.isEmpty()) {
      done.resumeWith(Result.success(null))
      return@suspendCoroutine
    }
    current.captureSnapshot(EDGE_SAMPLE_WIDTH) { bitmap ->
      val readable = bitmap?.let { if (it.config == android.graphics.Bitmap.Config.HARDWARE) it.copy(android.graphics.Bitmap.Config.ARGB_8888, false) else it }
      // The picture runs to the page's foot, under the room it leaves the sliding bar while that shows (blank there):
      // the page's own bottom edge is that far above it.
      val room = readable?.let { (slidingBar * (1 - barHidden) * it.width / width.coerceAtLeast(1)).toInt() } ?: 0
      val edges = readable?.takeIf { it.height - room >= 4 }?.let { edgeColor(it, 0) to edgeColor(it, it.height - room - 2) }
      if (readable !== bitmap) readable?.recycle()
      bitmap?.recycle()
      done.resumeWith(Result.success(edges))
    }
  }

  // MARK: Page scripts

  /** Runs a page script in Bay's isolated world and resolves with its result as JSON text (see `Tab.evaluate`). */
  fun evaluate(script: String, promise: Promise) {
    val current = tab
    if (disposed || current == null) {
      promise.reject("E_PAGE_CLOSED", "The page is closed.", null)
      return
    }
    current.evaluate(script, object : BayTab.EvaluationCallback {
      override fun onResult(json: String) = promise.resolve(json)

      override fun onError(message: String) = promise.reject("E_PAGE_SCRIPT", message, null)
    })
  }

  // MARK: Page requests (I3)

  private fun newRequestId(kind: String) = "$kind-${++nextRequest}"

  private fun emitPageRequest(id: String, kind: String, message: String = "", defaultValue: String? = null, url: String? = null, realm: String? = null, externalUrl: String? = null, permission: String? = null) {
    emit(EngineEvent.Request(PageRequest(
      id = id, kind = kind, message = message.take(2000), url = url ?: tab?.url ?: "", defaultValue = defaultValue?.take(2000),
      realm = realm?.takeIf { it.isNotEmpty() }?.take(200), externalUrl = externalUrl?.take(2048), permission = permission,
    )))
  }

  fun answerPageRequest(id: String, accepted: Boolean, value: String?, username: String?, password: String?) {
    val current = tab
    pendingExternal.remove(id)?.let { url ->
      if (accepted) openExternalUrl(context, url)
      return
    }
    pendingDialogs.remove(id)?.let { request ->
      current?.answerDialog(request, accepted, value ?: "")
      dialogAnswered()
      return
    }
    pendingAuth.remove(id)?.let { request ->
      current?.answerHttpAuth(request, accepted, username ?: "", password ?: "")
      return
    }
    val permission = pendingPermissions.remove(id) ?: return
    if (!accepted) {
      current?.answerPermission(permission.request, false)
      return
    }
    // The page gets the device only once Android has granted it to Bay too.
    requestSystemPermissions(Engine.host, permission.system, requireAll = permission.requireAll) { granted ->
      if (tab === current) current?.answerPermission(permission.request, granted)
    }
  }

  /** Declines every question the page is waiting on (the person is leaving the page). */
  private fun cancelPageRequests() {
    val current = tab
    pendingDialogs.values.forEach { current?.answerDialog(it, false, "") }
    pendingAuth.values.forEach { current?.answerHttpAuth(it, false, "", "") }
    pendingPermissions.values.forEach { current?.answerPermission(it.request, false) }
    forgetPageRequests()
  }

  private fun forgetPageRequests() {
    if (pendingDialogs.isEmpty() && pendingAuth.isEmpty() && pendingPermissions.isEmpty() && pendingExternal.isEmpty()) return
    pendingDialogs.clear()
    pendingAuth.clear()
    pendingPermissions.clear()
    pendingExternal.clear()
    emit(EngineEvent.RequestsCancelled)
  }

  /** File upload (A1): the system's picker; the chosen files go to the page by their content URIs. */
  private fun showFileChooser(request: Int, acceptTypes: String, multiple: Boolean) {
    val current = tab ?: return
    val activity = activityFor(context) ?: Engine.host?.currentActivity
    if (activity == null || isLinkPreview) {
      current.answerFileChooser(request, "[]")
      return
    }
    BayFileChooser.cancelPending()
    monitor?.filePicker(true)
    BayFileChooser.setPending { uris ->
      if (tab === current) {
        monitor?.filePicker(false)
        current.answerFileChooser(request, filesJson(uris.orEmpty()))
      }
    }
    val types = acceptTypes.split(',').map { it.trim().lowercase() }.mapNotNull { accept ->
      when {
        accept.isEmpty() -> null
        accept.contains('/') -> accept
        else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(accept.removePrefix("."))
      }
    }.distinct()
    val intent = Intent(Intent.ACTION_GET_CONTENT).apply {
      addCategory(Intent.CATEGORY_OPENABLE)
      if (types.size == 1) {
        type = types[0]
      } else {
        type = "*/*"
        if (types.isNotEmpty()) putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
      }
      putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple)
    }
    try {
      activity.startActivityForResult(intent, BayFileChooser.REQUEST_CODE)
    } catch (_: Exception) {
      BayFileChooser.cancelPending()
    }
  }

  /** `[{"uri": "content://…", "name": "photo.jpg"}, …]`, as BayTab.answerFileChooser takes them. */
  private fun filesJson(uris: Array<out Uri>): String {
    val files = JSONArray()
    for (uri in uris) {
      val name = runCatching {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
          if (cursor.moveToFirst()) cursor.getString(0) else null
        }
      }.getOrNull() ?: uri.lastPathSegment ?: "file"
      files.put(JSONObject().put("uri", uri.toString()).put("name", name))
    }
    return files.toString()
  }

  // MARK: Fullscreen (A2)

  private fun showFullscreen() {
    val current = tab ?: return
    val page = current.view
    removeView(page)
    if (!fullscreen.enter(page) { current.exitFullscreen() }) {
      addView(page, 0)
      current.exitFullscreen()
    }
  }

  private fun hideFullscreen() {
    val page = fullscreen.exit() ?: return
    page.translationX = 0f
    page.translationY = 0f
    if (!disposed && tab?.view === page) addView(page, 0)
  }

  // MARK: Events

  // The pinned AAR predates the per-source check. The new BayTabClient declares the same method.
  private interface DownloadPolicy {
    fun canDownload(): Boolean
  }

  private val client = object : BayTabClient, DownloadPolicy {
    override fun canDownload() = !isLinkPreview && !disposed

    override fun onNavigationStateChanged() {
      val loading = tab?.isLoading == true
      gestures.loadingChanged(loading)
      if (wasLoading && !loading) {
        // A finished load is worth keeping, so a relaunch or a remounted tab gets its history back (B6).
        saveState()
        checkFrames()
      }
      wasLoading = loading
      emitState()
    }

    override fun onMainFrameError(url: String, code: String, description: String) {
      gestures.abortRefresh()
      emitState()
      emit(EngineEvent.Failure(url, code, description.ifEmpty { "The page couldn't be loaded." }))
    }

    override fun onDownloadStarted(url: String, blank: Boolean) {
      if (isLinkPreview) {
        // Older engines report the attachment here, before the global callback. That callback can
        // outlive this tab. Keep the refusal with the download owner, independent of the view.
        BayEngineBackend.refusePreviewDownload(url, profile, tabIsPrivate)
        return
      }
      if (!blank) emit(EngineEvent.Download(url))
      // The navigation became a download (BayDownloader shows it). A tab that had no page yet goes back to the
      // start page instead of keeping the file's address and downloading it again when it's restored.
      if (blank) {
        emit(EngineEvent.Navigation(NavigationState.EMPTY.copy(blank = true)))
      } else {
        emitState()
      }
    }

    override fun onPageMessage(json: String) {
      if (disposed) return
      if (json.startsWith("{\"type\":\"activity\"")) monitor?.report(json)
      else emit(EngineEvent.PageMessage(json))
    }

    override fun onNewWindow(url: String, userGesture: Boolean) {
      emit(EngineEvent.NewWindow(url, tabIsPrivate, userGesture))
    }

    override fun onJavaScriptDialog(requestId: Int, type: Int, message: String, defaultText: String, url: String) {
      val kind = when (type) {
        BayTab.DIALOG_CONFIRM -> "confirm"
        BayTab.DIALOG_PROMPT -> "prompt"
        else -> "alert"
      }
      val id = newRequestId("dialog")
      pendingDialogs[id] = requestId
      emitPageRequest(id, kind, message, if (type == BayTab.DIALOG_PROMPT) defaultText else null, url)
    }

    override fun onHttpAuth(requestId: Int, host: String, realm: String) {
      val id = newRequestId("auth")
      pendingAuth[id] = requestId
      emitPageRequest(id, "auth", realm = realm)
    }

    override fun onPermissionRequest(requestId: Int, kind: Int, origin: String) {
      val permission = when (kind) {
        BayTab.PERMISSION_LOCATION -> PendingPermission(requestId, "location", arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION), requireAll = false)
        BayTab.PERMISSION_CAMERA -> PendingPermission(requestId, "camera", arrayOf(Manifest.permission.CAMERA))
        BayTab.PERMISSION_MICROPHONE -> PendingPermission(requestId, "microphone", arrayOf(Manifest.permission.RECORD_AUDIO))
        else -> PendingPermission(requestId, "camera-microphone", arrayOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO))
      }
      val id = newRequestId("permission")
      pendingPermissions[id] = permission
      emitPageRequest(id, "permission", permission = permission.name)
    }

    override fun onFileChooser(requestId: Int, acceptTypes: String, multiple: Boolean, capture: Boolean) =
      showFileChooser(requestId, acceptTypes, multiple)

    override fun onContextMenu(linkUrl: String, linkText: String, imageUrl: String, x: Float, y: Float) {
      // An image's own address (B13) offers image actions; an image inside a link stays a link menu.
      val url = linkUrl.ifEmpty { imageUrl }
      if (url.isEmpty() || !isWebUrl(Uri.parse(url))) return
      val title = linkText.trim().ifEmpty { url }
      emit(EngineEvent.LinkPress(url, title.take(240), x.toDouble(), y.toDouble(), image = linkUrl.isEmpty()))
    }

    override fun onExternalUrl(url: String, userGesture: Boolean) {
      // A link to another app asks first (B5); the page stays where it is either way.
      val id = newRequestId("external")
      pendingExternal[id] = url
      emitPageRequest(id, "external", externalUrl = url)
    }

    override fun onAppLink(url: String): Boolean {
      // A non-browser app only (Android 11 and later can say so); on Android 10 every web link stays in Bay.
      if (appLinks != "app" || disposed || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
      val activity = activityFor(context) ?: Engine.host?.currentActivity ?: return false
      val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url))
        .addCategory(Intent.CATEGORY_BROWSABLE)
        .addFlags(Intent.FLAG_ACTIVITY_REQUIRE_NON_BROWSER)
      return try {
        activity.startActivity(intent)
        true
      } catch (_: ActivityNotFoundException) {
        false
      }
    }

    override fun onBlockedCount(count: Int) {
      if (!disposed) emit(EngineEvent.BlockedCount(count))
    }

    override fun onRequestsCancelled() = forgetPageRequests()

    override fun onFullscreenChanged(fullscreen: Boolean) {
      if (fullscreen && !isLinkPreview) showFullscreen() else hideFullscreen()
    }

    override fun onRendererGone(crashed: Boolean) {
      gestures.abortRefresh()
      monitor?.lost()
    }

    override fun onScroll(offsetY: Float, deltaY: Float) {
      scrollOffset = offsetY.toDouble()
      waitAtEnd()
    }

    override fun onBottomControlsChanged(offset: Int) {
      if (disposed || slidingBar <= 0) return
      val hidden = (offset.toFloat() / slidingBar).coerceIn(0f, 1f)
      // The bar goes only with the person's own scrolling. A new page's first frames report the controls hidden until
      // the engine brings them back, which slid the bar away and in again mid-load; a page scrolling itself is ignored too.
      if (hidden == barHidden || (hidden > barHidden && !touchedLately())) return
      // Chromium's scroll range includes room for the toolbar itself. Compare with the full
      // surface so a short page can't hide its controls by scrolling only that inset.
      if (hidden > barHidden && barHidden == 0f) {
        val page = tab ?: return
        val contentHeight = RenderCoordinates.fromWebContents(page.webContents).contentHeightPixInt
        if (contentHeight - page.view.height < 48 * density) {
          showBar()
          return
        }
      }
      barHidden = hidden
      if (hidden == 0f && liftingEnd) liftEnd()
      emit(EngineEvent.BarMoved(hidden))
      waitAtEnd()
    }
  }

  /** `pending` is the address of a load that hasn't committed yet; the current page's URL and title don't apply. */
  private fun emitState(pending: String? = null) {
    if (disposed) return
    val current = tab
    emit(EngineEvent.Navigation(NavigationState(
      url = pending ?: current?.url ?: "", title = if (pending != null) "" else current?.title ?: "",
      progress = if (pending != null) 0.0 else current?.progress?.toDouble() ?: 0.0,
      isLoading = pending != null || current?.isLoading == true,
      canGoBack = current?.canGoBack() == true, canGoForward = current?.canGoForward() == true,
    )))
  }

  // MARK: Touch

  /** How far the bar is slid away, as last reported. */
  private var barHidden = 0f
  /** A finger is on the page, or when the last one lifted: a fling goes on scrolling for a while after. */
  private var touching = false
  private var lastTouchUp = 0L

  /**
   * Waits a moment at the page's end before saying so, starting over with every scroll and touch. A page that goes on
   * loading grows in that time, and then this isn't its end.
   */
  private fun waitAtEnd() {
    removeCallbacks(restedAtEnd)
    if (barHidden > 0f && !touching) postDelayed(restedAtEnd, END_REST_MS)
  }

  private val restedAtEnd = Runnable {
    if (disposed || touching || barHidden == 0f || !atEnd()) return@Runnable
    emit(EngineEvent.RestedAtEnd)
  }

  private fun atEnd(): Boolean {
    val current = tab ?: return false
    val page = RenderCoordinates.fromWebContents(current.webContents)
    // Its own viewport height is still the last frame's while the bar moves.
    val shown = current.view.height - slidingBar * (1 - barHidden)
    return page.scrollYPixInt + shown >= page.contentHeightPixInt - 4 * density
  }

  private fun touchedLately() = touching || SystemClock.uptimeMillis() - lastTouchUp < FLING_MS

  override fun dispatchTouchEvent(event: MotionEvent): Boolean {
    when (event.actionMasked) {
      MotionEvent.ACTION_DOWN -> {
        touching = true
        liftingEnd = false
        // On Android 15+ Chromium can hand the stream to Viz on DOWN, cancelling this view's
        // gesture before the first MOVE. Keep pull candidates here, leaving normal scrolls on Viz.
        if (Build.VERSION.SDK_INT >= 35) {
          val canPull = pullToRefreshEnabled && scrollOffset <= 0.0 && tab?.isLoading == false
          val handlers = SurfaceInputTransferHandlerMap.getMap()
          synchronized(handlers) {
            handlers.values.forEach { it.setHasActiveTouchInterceptors(canPull) }
          }
        }
      }
      MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
        touching = false
        lastTouchUp = SystemClock.uptimeMillis()
        waitAtEnd()
      }
    }
    return super.dispatchTouchEvent(event)
  }

  override fun onInterceptTouchEvent(event: MotionEvent): Boolean =
    gestures.onInterceptTouchEvent(event) ?: super.onInterceptTouchEvent(event)

  override fun onTouchEvent(event: MotionEvent): Boolean = gestures.onTouchEvent(event) ?: super.onTouchEvent(event)

  override fun dispatchDraw(canvas: Canvas) {
    super.dispatchDraw(canvas)
    gestures.draw(canvas, refreshBackground)
  }

  fun dispose() {
    if (disposed) return
    cancelPageRequests()
    disposed = true
    hideFullscreen()
    destroyTab()
    live.remove(this)
    if (!isActive) {
      if (lastActive === this) lastActive = null
      return
    }
    // A page shown over the tab (a link's preview) gives the window's compositor back to the tab on screen.
    val onScreen = live.lastOrNull { it.isActive && it.tab != null }
    if (lastActive === this) lastActive = onScreen
    onScreen?.takeSurface()
  }

  private class PendingPermission(val request: Int, val name: String, val system: Array<String>, val requireAll: Boolean = true)

  companion object {
    /** The page on screen, which saves images from its menu with its own cookies (BayEngineBackend.saveImage). */
    internal var lastActive: BayEngineView? = null

    private const val DIALOG_SETTLE_MS = 100L

    /** How long a page rests at its end before the bar comes back. */
    private const val END_REST_MS = 300L

    /** How long after a finger lifts the page's fling can still move the bar. */
    private const val FLING_MS = 2_500L

    /** The page views not yet disposed, oldest first. */
    private val live = LinkedHashSet<BayEngineView>()
  }
}

/** How wide the thumbnail is that the page's edge colours are read from, in pixels. */
private const val EDGE_SAMPLE_WIDTH = 48

/**
 * The colour most of two rows of a picture show, from [row]: the pixels are put in coarse bins and the fullest bin's
 * average is the answer, so a line of text or an icon along the edge doesn't tint it.
 */
private fun edgeColor(bitmap: android.graphics.Bitmap, row: Int): List<Double> {
  val pixels = IntArray(bitmap.width * 2)
  bitmap.getPixels(pixels, 0, bitmap.width, 0, row, bitmap.width, 2)
  val bins = pixels.groupBy { (it shr 20 and 0xF shl 8) or (it shr 12 and 0xF shl 4) or (it shr 4 and 0xF) }
  val fullest = bins.values.maxBy { it.size }
  return listOf(16, 8, 0).map { shift -> fullest.sumOf { it shr shift and 0xFF }.toDouble() / fullest.size }
}
