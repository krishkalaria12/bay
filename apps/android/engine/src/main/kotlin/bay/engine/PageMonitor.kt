package bay.engine

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import bay.core.networkSignIn
import bay.core.RendererAction
import bay.core.RendererRecovery
import bay.core.RendererStep
import org.bay.engine.BayTab
import org.chromium.content_public.browser.LifecycleState
import org.chromium.content_public.browser.NavigationHandle
import org.chromium.content_public.browser.WebContentsObserver
import org.chromium.content_public.common.IsolatedWorldIds
import org.json.JSONObject

enum class RendererState { RECOVERING, STOPPED, RECOVERED, NAVIGATED }

/** Current document only. No field values, filenames or form data cross the bridge. */
data class PageWork(
  val draft: Boolean = false,
  val transfer: Boolean = false,
  val call: Boolean = false,
  val pip: Boolean = false,
  val media: Boolean = false,
) {
  operator fun plus(other: PageWork) = PageWork(
    draft || other.draft, transfer || other.transfer, call || other.call, pip || other.pip, media || other.media,
  )

  internal companion object {
    val Empty = PageWork()

    fun read(message: JSONObject) = PageWork(
      draft = message.optBoolean("draft"), transfer = message.optBoolean("transfer"),
      call = message.optBoolean("call"), pip = message.optBoolean("pip"), media = message.optBoolean("media"),
    )
  }
}

/** A pending POST and the previous committed POST both matter until a replacement commits. */
internal class SubmissionGuard {
  private var pending: Long? = null
  // Until the first confirmed commit the request method is unknown. A restored entry can
  // also carry serialized form state that the Java NavigationEntry API doesn't expose.
  private var unsafeEntry = true
  private var submitted = false
  val safe get() = pending == null && !unsafeEntry && !submitted

  fun start(id: Long, post: Boolean) {
    if (post) pending = id
  }

  fun submitted() {
    submitted = true
  }

  fun finish(id: Long, post: Boolean, replaced: Boolean, restored: Boolean = false) {
    if (pending == id) pending = null
    if (replaced) {
      unsafeEntry = post || restored
      submitted = false
    }
  }
}

/**
 * Tied to a single WebContents, including across a renderer restart. Only a fresh main-frame
 * commit followed by Chromium's first nonempty paint counts as a successful recovery.
 */
internal class PageMonitor(
  private val page: BayTab,
  private val active: () -> Boolean,
  private val emit: (EngineEvent) -> Unit,
) : WebContentsObserver(page.webContents) {
  private val main = Handler(Looper.getMainLooper())
  private val recovery = RendererRecovery()
  private val guard = SubmissionGuard()
  private val players = mutableSetOf<Int>()
  private val frames = mutableMapOf<String, PageWork>()
  private var children = PageWork.Empty
  private var probe = 0L
  var document = Any()
    private set
  var picking = false
    private set
  private var token: Long? = null
  private var expectingReload = false
  private var retryId: Long? = null
  private var committed = false
  private var deferred = false
  private var stopped = false
  private var disposed = false
  val interrupted get() = stopped || deferred || token != null
  val work get() = frames.values.fold(children, PageWork::plus) + PageWork(
    media = players.isNotEmpty(), transfer = picking, call = page.webContents.isBeingCaptured,
  )

  fun filePicker(open: Boolean) {
    picking = open
    emit(EngineEvent.WorkChanged)
  }

  fun report(json: String) {
    val message = runCatching { JSONObject(json) }.getOrNull() ?: return
    if (message.optBoolean("submit")) guard.submitted()
    val frame = message.optString("frame").takeIf { it.isNotEmpty() } ?: return
    val next = PageWork.read(message)
    if ((frames[frame] ?: PageWork.Empty) == next) return
    if (next == PageWork.Empty) frames.remove(frame) else frames[frame] = next
    emit(EngineEvent.WorkChanged)
  }

  /**
   * The pinned engine only forwards page messages from the main frame. Install the same observer
   * in live child frames and sample their flags before release. Never retain a frame handle across
   * an asynchronous boundary. A replacement document invalidates every pending callback.
   */
  fun checkFrames(source: () -> String, done: (Boolean) -> Unit) {
    if (disposed || interrupted) return done(false)
    val current = ++probe
    val childrenNow = page.webContents.mainFrame.allRenderFrameHosts.filter {
      !it.isOutermostMainFrame && it.lifecycleState == LifecycleState.ACTIVE
    }
    if (childrenNow.any { !it.isRenderFrameLive }) return done(false)
    var combined = PageWork.Empty
    fun finish() {
      if (children != combined) {
        children = combined
        emit(EngineEvent.WorkChanged)
      }
      done(true)
    }
    if (childrenNow.isEmpty()) return finish()
    val activity = runCatching { source() }.getOrElse { return done(false) }
    val script = """
      (() => {
        if (window.__bayActivity) return window.__bayActivity.read();
        let result;
        const post = flags => { result = flags; };
        $activity
        return result;
      })()
    """.trimIndent()
    var left = childrenNow.size
    var complete = true
    for (frame in childrenNow) {
      // kPageToolsWorldId in bay_isolated_world.h, distinct from the site's JavaScript world.
      frame.executeJavaScriptInIsolatedWorld(script, IsolatedWorldIds.ISOLATED_WORLD_ID_CONTENT_END + 1) { json ->
        if (disposed || probe != current) return@executeJavaScriptInIsolatedWorld
        val message = runCatching { JSONObject(json) }.getOrNull()
        if (message == null || listOf("draft", "transfer", "call", "pip", "media", "submit").any { message.opt(it) !is Boolean }) {
          complete = false
        } else {
          if (message.optBoolean("submit")) guard.submitted()
          combined += PageWork.read(message)
          // Do not let an unresponsive sibling hide the work already reported by another frame.
          val known = children + combined
          if (known != children) {
            children = known
            emit(EngineEvent.WorkChanged)
          }
        }
        if (--left == 0) {
          if (complete) finish() else done(false)
        }
      }
    }
  }

  override fun mediaStartedPlaying(id: Int, hasVideo: Boolean, hasAudio: Boolean) {
    if (players.add(id) && players.size == 1) emit(EngineEvent.WorkChanged)
  }

  override fun mediaStoppedPlaying(id: Int) {
    if (players.remove(id) && players.isEmpty()) emit(EngineEvent.WorkChanged)
  }

  override fun didStartNavigationInPrimaryMainFrame(navigation: NavigationHandle) {
    guard.start(navigation.navigationId, navigation.isPost)
    if (expectingReload && navigation.isReload && !navigation.isRendererInitiated) {
      expectingReload = false
      retryId = navigation.navigationId
    } else if (!navigation.isSameDocument && (interrupted || navigation.hasUserGesture())) {
      navigate()
    }
  }

  override fun didFinishNavigationInPrimaryMainFrame(navigation: NavigationHandle) {
    val replaced = navigation.hasCommitted() && !navigation.isSameDocument
    guard.finish(navigation.navigationId, navigation.isPost, replaced, navigation.isRestore || navigation.isHistory)
    if (!replaced) return
    probe++
    document = Any()
    frames.clear()
    children = PageWork.Empty
    players.clear()
    committed = retryId == navigation.navigationId && !navigation.isErrorPage
    emit(EngineEvent.DocumentChanged)
    if (!navigation.isErrorPage && navigation.httpStatusCode() == 511 && !navigation.isPost) {
      val url = navigation.url.spec
      if (networkSignIn(url, "HTTP_511", false)) emit(EngineEvent.Failure(url, "HTTP_511", "HTTP 511"))
    }
  }

  override fun didFirstVisuallyNonEmptyPaint() {
    val current = token ?: return
    if (committed) apply(recovery.check(current, true, SystemClock.elapsedRealtime()))
  }

  fun navigate() {
    val wasInterrupted = interrupted
    recovery.navigate()
    clear()
    stopped = false
    if (wasInterrupted) emit(EngineEvent.Renderer(RendererState.NAVIGATED))
  }

  private fun clear() {
    main.removeCallbacksAndMessages(null)
    token = null
    retryId = null
    expectingReload = false
    deferred = false
    committed = false
  }

  fun lost() {
    if (disposed) return
    clear()
    val safe = guard.safe && !page.webContents.hasUncommittedNavigationInPrimaryMainFrame()
    if (!active() && safe && !stopped) {
      // An offscreen tab has no compositor and cannot pass the draw check. Wait for selection.
      deferred = true
      emit(EngineEvent.Renderer(RendererState.RECOVERING))
      return
    }
    apply(recovery.lost(safe && page.url.isNotEmpty(), SystemClock.elapsedRealtime()))
  }

  fun activated() {
    if (deferred) main.post { if (deferred && active()) lost() }
  }

  private fun apply(step: RendererStep) {
    when (step.action) {
      RendererAction.IGNORE -> return
      RendererAction.RELOAD -> {
        clear()
        stopped = true
        emit(EngineEvent.Renderer(RendererState.STOPPED))
        main.post { if (stopped) page.stop() }
      }
      RendererAction.RECOVERED -> {
        clear()
        emit(EngineEvent.Renderer(RendererState.RECOVERED))
      }
      RendererAction.RETRY, RendererAction.WAIT -> {
        token = step.token
        main.postDelayed({
          if (token != step.token) return@postDelayed
          if (!active() || !guard.safe) lost()
          else apply(recovery.check(step.token, false, SystemClock.elapsedRealtime()))
        }, step.delayMs)
        if (step.action == RendererAction.RETRY) {
          emit(EngineEvent.Renderer(RendererState.RECOVERING))
          // Leave the process-loss callback before entering Chromium again.
          main.post {
            if (token != step.token) return@post
            if (!active() || !guard.safe) return@post lost()
            retryId = null
            committed = false
            expectingReload = true
            // Never use BayTab.reload() here. Its checkForRepost flag is false.
            page.webContents.navigationController.reload(true)
          }
        }
      }
    }
  }

  fun dispose() {
    disposed = true
    clear()
    observe(null)
    recovery.close()
  }
}
