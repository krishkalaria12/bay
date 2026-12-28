package bay.engine

import android.animation.ValueAnimator
import android.graphics.Canvas
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.animation.AnimationUtils
import android.view.animation.DecelerateInterpolator
import kotlin.math.abs
import kotlin.math.hypot

/**
 * Pull to refresh, and edge swipe back/forward (A4), over a page view: the gestures iOS's WebKit view has, for both
 * Android engines. The host view forwards its touch interception, touch events and drawing here.
 */
internal class BayPageGestures(private val host: ViewGroup, private val page: Page) {
  /** The page the gestures act on. */
  interface Page {
    /** The view that follows the finger. */
    val view: View
    /** False while there's no page yet: the gestures stay out of the way. */
    val hasPage: Boolean
    val isLoading: Boolean
    val pullToRefreshEnabled: Boolean
    /** Scrolled all the way up, where a pull down means refresh. */
    val isAtTop: Boolean
    fun canGoBack(): Boolean
    fun canGoForward(): Boolean
    fun goBack()
    fun goForward()
    fun reload()
    /** Swipe to navigate (C5): "anywhere", "edges" or "off". */
    val swipeMode: String
    /** A swipe went past the first page (`back`) or the last of the history (C6). */
    fun pastHistory(back: Boolean)
  }

  private val density = host.resources.displayMetrics.density
  private val touchSlop = ViewConfiguration.get(host.context).scaledTouchSlop
  private val threshold = 64 * density
  private val indicator = BayRefreshIndicator(host)
  private var pullStartX = 0f
  private var pullStartY = 0f
  private var pulling = false
  /** The finger's y with the page in its place. A pull that starts while the page is still down counts from further up. */
  private var pullFrom = 0f
  /** The finger's speed, for the page to go on at when it lets go. */
  private var tracker: VelocityTracker? = null
  /** The spring taking the page to its place after a pull, and when it started. */
  private var settle: BaySettle? = null
  private var settleStartedAt = 0L
  private val settleStep = Runnable { stepSettle() }
  /** Past the trigger point in the current pull (one haptic tick when it's crossed). */
  private var pullArmed = false
  /** Released past the trigger: the page stays down with the detached spinner until the reload has started and finished. */
  private var refreshing = false
  private var refreshStartedAt = 0L
  private var refreshSawLoading = false
  /** Where the finger went down for an edge swipe, which edge, and whether it is being dragged. */
  private var edgeStartX = 0f
  private var edgeStartY = 0f
  /**
   * -1: swipe right to go back; 1: swipe left to go forward; 2: anywhere on the page, the way the finger moves
   * decides; 0: no swipe.
   */
  private var edgeDirection = 0
  private var edgeSwiping = false
  /**
   * The finger has moved far enough for the page to have its scroll, and neither the pull nor the swipe took it: the
   * page keeps the gesture to the end. Deciding again on later moves took a diagonal scroll already under way and
   * jerked the page sideways.
   */
  private var pageOwns = false
  /** Past the trigger point in the current edge swipe (one haptic tick when it's crossed). */
  private var edgeArmed = false
  private val checkTimeout = Runnable { checkRefresh() }

  /** True to take the gesture from the page; null to let the host's default decide. */
  fun onInterceptTouchEvent(event: MotionEvent): Boolean? {
    if (!page.hasPage) return null
    // A second finger is a pinch, never a pull or an edge swipe.
    if (event.pointerCount > 1) {
      cancelEdge()
      return null
    }
    when (event.actionMasked) {
      MotionEvent.ACTION_DOWN -> {
        pullStartX = event.x
        pullStartY = event.y
        pulling = false
        pullArmed = false
        edgeStartX = event.x
        edgeStartY = event.y
        edgeSwiping = false
        edgeArmed = false
        pageOwns = false
        // The first 24dp at each side, as iOS's edge swipe, or anywhere on the page (C5). Past the first page a
        // swipe back archives the tab, past the last one forward brings it back (C6), so the edges always swipe.
        val edgeWidth = 24 * density
        edgeDirection = when {
          page.swipeMode == "off" -> 0
          event.x < edgeWidth -> -1
          event.x > host.width - edgeWidth -> 1
          page.swipeMode == "anywhere" -> 2
          else -> 0
        }
      }
      MotionEvent.ACTION_MOVE -> {
        if (pageOwns) return null
        // Pull to refresh and edge swipe each take the gesture once the movement is clearly theirs, and only if the
        // other hasn't started first.
        if (!pulling && !edgeSwiping && page.pullToRefreshEnabled && !page.isLoading && !refreshing) {
          val distance = event.y - pullStartY
          if (page.isAtTop && distance > touchSlop * 2 && distance > abs(event.x - pullStartX) * 1.5) {
            page.view.animate().cancel()
            page.view.translationX = 0f
            stopSettle()
            refreshStartedAt = 0L
            indicator.begin()
            pulling = true
            // From the end of the slop: from where the finger went down, the page would jump by it, and from here a fast
            // pull would lose all it had moved before this event.
            pullFrom = pullStartY + touchSlop * 2 - BayPull.finger(page.view.translationY, threshold)
            tracker = VelocityTracker.obtain().apply { addMovement(event) }
            host.parent?.requestDisallowInterceptTouchEvent(true)
            return true
          }
        }
        if (!edgeSwiping && !pulling && edgeDirection != 0) {
          val dx = event.x - edgeStartX
          val dy = event.y - edgeStartY
          // Anywhere on the page, a clearly sideways drag picks its way; anything else stays the page's.
          if (edgeDirection == 2 && abs(dx) > touchSlop * 2 && abs(dx) > abs(dy) * 2) edgeDirection = if (dx > 0) -1 else 1
          val towardHistory = if (edgeDirection == -1) dx > 0 else edgeDirection == 1 && dx < 0
          if (towardHistory && abs(dx) > touchSlop * 2 && abs(dx) > abs(dy) * 1.5) {
            edgeSwiping = true
            host.parent?.requestDisallowInterceptTouchEvent(true)
            return true
          }
        }
        if (!pulling && !edgeSwiping && hypot(event.x - edgeStartX, event.y - edgeStartY) > touchSlop * 2) pageOwns = true
      }
      MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
        if (pulling || edgeSwiping) return true
      }
    }
    return null
  }

  private fun cancelEdge() {
    edgeDirection = 0
    if (!edgeSwiping) return
    edgeSwiping = false
    edgeArmed = false
    host.parent?.requestDisallowInterceptTouchEvent(false)
    settleEdge()
  }

  /** True when the event was a gesture's; null to let the host's default handle it. */
  fun onTouchEvent(event: MotionEvent): Boolean? {
    if (edgeSwiping) {
      // Once intercepted, subsequent pointer changes come straight here.
      if (event.pointerCount > 1) {
        cancelEdge()
        return true
      }
      when (event.actionMasked) {
        MotionEvent.ACTION_MOVE -> {
          val dx = event.x - edgeStartX
          // The page follows the finger a little, like WebKit's edge preview. Capped so the edge stays put.
          val follow = (dx * 0.4f).coerceIn(-56 * density, 56 * density)
          val distance = if (edgeDirection == -1) dx else -dx
          page.view.translationX = follow
          val armed = distance >= threshold
          if (armed && !edgeArmed) host.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
          edgeArmed = armed
          host.invalidate()
        }
        MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
          val dx = event.x - edgeStartX
          val distance = if (edgeDirection == -1) dx else -dx
          val navigate = event.actionMasked == MotionEvent.ACTION_UP && distance >= threshold
          val direction = edgeDirection
          edgeSwiping = false
          edgeArmed = false
          host.parent?.requestDisallowInterceptTouchEvent(false)
          if (navigate) {
            when {
              direction == -1 && page.canGoBack() -> page.goBack()
              direction == 1 && page.canGoForward() -> page.goForward()
              else -> page.pastHistory(direction == -1)
            }
          }
          settleEdge()
        }
      }
      return true
    }
    if (!pulling) return null
    val view = page.view
    tracker?.addMovement(event)
    when (event.actionMasked) {
      MotionEvent.ACTION_MOVE -> {
        view.translationY = BayPull.offset(event.y - pullFrom, threshold)
        val armed = view.translationY >= threshold
        if (armed && !pullArmed) host.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        pullArmed = armed
        host.invalidate()
      }
      MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
        // Where the finger left, which on a busy phone is well past the last move it sent.
        if (event.actionMasked == MotionEvent.ACTION_UP) view.translationY = BayPull.offset(event.y - pullFrom, threshold)
        val shouldReload = event.actionMasked == MotionEvent.ACTION_UP && view.translationY >= threshold
        pulling = false
        pullArmed = false
        host.parent?.requestDisallowInterceptTouchEvent(false)
        val speed = releaseSpeed(event)
        if (shouldReload) {
          // Hold the page just below the spinner while it reloads, as iOS does.
          refreshing = true
          refreshSawLoading = false
          refreshStartedAt = SystemClock.uptimeMillis()
          settlePage(threshold, speed)
          host.postDelayed(checkTimeout, MIN_REFRESH_MS)
          host.postDelayed(checkTimeout, START_TIMEOUT_MS)
          host.postDelayed(checkTimeout, LOAD_TIMEOUT_MS)
          page.reload()
        } else {
          settlePage(velocity = speed)
        }
      }
    }
    return true
  }

  /** Even an entire cached reload between two frames should count. */
  fun loadingChanged(loading: Boolean) {
    if (!refreshing) return
    if (loading) refreshSawLoading = true else checkRefresh()
  }

  // Completion must not depend on animation frames. System animations may be disabled.
  private fun checkRefresh() {
    if (!refreshing) return
    val shown = SystemClock.uptimeMillis() - refreshStartedAt
    val finished = refreshSawLoading && !page.isLoading && shown >= MIN_REFRESH_MS
    val stalled = !refreshSawLoading && shown >= START_TIMEOUT_MS
    if (finished || stalled || shown >= LOAD_TIMEOUT_MS) {
      refreshing = false
      host.removeCallbacks(checkTimeout)
      if (finished) indicator.finish(page.view.translationY)
      settlePage()
    }
  }

  fun abortRefresh() {
    indicator.cancel()
    if (!refreshing) return
    refreshing = false
    host.removeCallbacks(checkTimeout)
    settlePage()
  }

  fun draw(canvas: Canvas, background: Int) {
    val offset = page.view.translationY
    if (offset <= 0f && !indicator.finishing) return
    val released = if (refreshStartedAt == 0L) null else (AnimationUtils.currentAnimationTimeMillis() - refreshStartedAt).coerceAtLeast(0) / 1000f
    indicator.draw(canvas, background, offset, threshold, released)
  }

  /** Stops everything at once (the view is going, or its page is being replaced). */
  fun cancel() {
    indicator.cancel()
    refreshing = false
    host.removeCallbacks(checkTimeout)
    edgeSwiping = false
    pulling = false
    dropTracker()
    stopSettle()
    page.view.animate().cancel()
    page.view.translationY = 0f
  }

  /** The page's speed as the finger leaves it, within what a flick should add. */
  private fun releaseSpeed(event: MotionEvent): Float {
    val finger = tracker?.run {
      computeCurrentVelocity(1000)
      yVelocity
    } ?: 0f
    dropTracker()
    if (event.actionMasked == MotionEvent.ACTION_CANCEL) return 0f
    val limit = 2_000 * density
    return BayPull.velocity(finger.coerceIn(-limit, limit), page.view.translationY, threshold)
  }

  private fun dropTracker() {
    tracker?.recycle()
    tracker = null
  }

  /** Lets the page go to `to` from where it is, at `velocity`. */
  private fun settlePage(to: Float = 0f, velocity: Float = 0f) {
    stopSettle()
    if (!ValueAnimator.areAnimatorsEnabled()) {
      page.view.translationY = to
      host.invalidate()
      return
    }
    settle = BaySettle(page.view.translationY, to, velocity)
    settleStartedAt = AnimationUtils.currentAnimationTimeMillis()
    stepSettle()
  }

  private fun stepSettle() {
    val spring = settle ?: return
    val seconds = (AnimationUtils.currentAnimationTimeMillis() - settleStartedAt) / 1000f
    val done = spring.settled(seconds)
    // Never above its place: that would show a gap under the page.
    page.view.translationY = if (done) spring.to else spring.at(seconds).coerceAtLeast(0f)
    host.invalidate()
    if (done) settle = null else host.postOnAnimation(settleStep)
  }

  private fun stopSettle() {
    settle = null
    host.removeCallbacks(settleStep)
  }

  private fun settleEdge() {
    page.view.animate().translationX(0f).setDuration(240).setInterpolator(DecelerateInterpolator()).withEndAction { host.invalidate() }.start()
  }

  private companion object {
    const val MIN_REFRESH_MS = 450L
    const val START_TIMEOUT_MS = 4_000L
    const val LOAD_TIMEOUT_MS = 20_000L
  }
}
