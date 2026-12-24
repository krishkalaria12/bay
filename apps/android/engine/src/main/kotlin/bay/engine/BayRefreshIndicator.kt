package bay.engine

import android.animation.ValueAnimator
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.Build
import android.view.View
import android.view.animation.LinearInterpolator
import kotlin.math.abs
import kotlin.math.min

/** The pull grows out of a centred camera, then breaks free into a spinner. Other screens get a free drop. */
internal class BayRefreshIndicator(private val host: View) {
  private val density = host.resources.displayMetrics.density
  private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeCap = Paint.Cap.ROUND }
  private val bridge = Path()
  private val location = IntArray(2)
  private var anchorY = 0f
  private var anchorRadius = 0f
  private var motion = true
  /** Where the page was when the refresh finished: the bead lifts off with it. */
  private var liftFrom = 0f

  // The page settles first. Keep drawing the highlight until it reaches both edges and fades.
  private val sweep = ValueAnimator.ofFloat(0f, 1f).apply {
    duration = 700
    interpolator = LinearInterpolator()
    addUpdateListener { host.invalidate() }
  }

  val finishing: Boolean get() = sweep.isRunning

  fun finish(offset: Float) {
    liftFrom = offset
    if (offset > 0f && motion && ValueAnimator.areAnimatorsEnabled()) sweep.start()
  }

  fun cancel() {
    sweep.cancel()
    host.invalidate()
  }

  fun begin() {
    cancel()
    motion = ValueAnimator.areAnimatorsEnabled()
    anchorRadius = 0f
    if (!motion || host.paddingTop == 0) return
    host.getLocationInWindow(location)
    val cutout = host.rootWindowInsets?.displayCutout ?: return
    // The reserved rectangle often includes asymmetric status-bar padding. Use the actual lens
    // outline where available, so the bridge meets the camera instead of dangling below it.
    val outline = if (Build.VERSION.SDK_INT >= 31) cutout.cutoutPath else null
    val bounds = if (outline != null) {
      RectF().also { outline.computeBounds(it, true) }
    } else {
      RectF(cutout.boundingRectTop)
    }
    if (bounds.isEmpty || bounds.bottom <= location[1] || bounds.bottom > location[1] + host.paddingTop ||
      abs(bounds.centerX() - location[0] - host.width / 2f) > 2 * density) return
    anchorRadius = min(bounds.width() / 2f, 16 * density)
    anchorY = bounds.bottom - location[1] - min(anchorRadius, bounds.height() / 2f)
  }

  /** `released`: seconds since the finger let go of a refresh, null while it hasn't. */
  fun draw(canvas: Canvas, background: Int, offset: Float, threshold: Float, released: Float?) {
    val top = host.paddingTop.toFloat()
    paint.color = background
    canvas.drawRect(0f, top, host.width.toFloat(), top + offset, paint)
    if (sweep.isRunning) {
      drawSweep(canvas, top, offset, sweep.animatedFraction, released ?: 0f)
      return
    }
    if (offset <= 0f) return
    val progress = min(1f, offset / threshold)
    val detach = when {
      released == null -> 0f
      !motion -> 1f
      else -> ease(released / 0.24f)
    }
    val x = host.width / 2f
    val y = top + offset * 0.5f
    val radius = min(offset * 0.46f, 16 * density)
    paint.color = Color.BLACK
    if (anchorRadius > 0 && detach < 1f) {
      // The middle pinches as the pull stretches. Retract the neck to the lens on release.
      val end = y - (y - anchorY) * detach
      val waist = anchorY + (end - anchorY) * 0.45f
      val shoulder = anchorY + (waist - anchorY) * 0.55f
      val neck = min(anchorRadius, radius) * (1f - 0.56f * progress) * (1f - detach)
      val base = radius * (1f - detach)
      bridge.rewind()
      bridge.moveTo(x - anchorRadius, anchorY)
      bridge.cubicTo(x - anchorRadius, shoulder, x - neck, shoulder, x - neck, waist)
      bridge.cubicTo(x - neck, waist + base * 0.5f, x - base, end - base, x - base, end)
      bridge.lineTo(x + base, end)
      bridge.cubicTo(x + base, end - base, x + neck, waist + base * 0.5f, x + neck, waist)
      bridge.cubicTo(x + neck, shoulder, x + anchorRadius, shoulder, x + anchorRadius, anchorY)
      bridge.close()
      canvas.drawPath(bridge, paint)
    }
    if (detach > 0f) {
      paint.color = Color.argb((36 * detach).toInt(), 0, 0, 0)
      canvas.drawCircle(x, y + density, radius + density, paint)
    }
    val shade = (255 * detach).toInt()
    paint.color = Color.rgb(shade, shade, shade)
    canvas.drawCircle(x, y, radius, paint)
    // Eight spokes fill clockwise to the haptic threshold. After release they pale into the spinner's tail, and turn.
    val ink = 255 - shade
    drawSpokes(canvas, x, y, radius, Color.rgb(ink, ink, ink), if (released != null && motion) BayPull.spin(released) else 0f) { index ->
      val filled = if (released == null) (8 * progress - index).coerceIn(0f, 1f) else 1f
      filled + (0.3f + 0.1f * index - filled) * detach
    }
    if (released != null && motion) host.postInvalidateOnAnimation()
  }

  private inline fun drawSpokes(canvas: Canvas, x: Float, y: Float, radius: Float, color: Int, turn: Float, alpha: (Int) -> Float) {
    paint.color = color
    paint.strokeWidth = radius * 0.12f
    canvas.save()
    canvas.rotate(turn, x, y)
    repeat(8) { index ->
      paint.alpha = (255 * alpha(index)).toInt()
      canvas.drawLine(x, y - radius * 0.24f, x, y - radius * 0.56f, paint)
      canvas.rotate(45f, x, y)
    }
    canvas.restore()
  }

  /** 0 to 1 with no jolt at either end. */
  private fun ease(fraction: Float): Float {
    val t = fraction.coerceIn(0f, 1f)
    return t * t * (3 - 2 * t)
  }

  /** The bead lifts off with the page, its spokes fading, flattens at the page edge, then stretches equally left and right. */
  private fun drawSweep(canvas: Canvas, top: Float, offset: Float, fraction: Float, released: Float) {
    fun phase(start: Float, end: Float) = ease((fraction - start) / (end - start))
    val lift = 1 - (offset / liftFrom).coerceIn(0f, 1f)
    val flatten = phase(0.26f, 0.5f)
    val spread = phase(0.38f, 0.82f)
    val fade = phase(0.7f, 1f)
    val start = min(liftFrom * 0.92f, 32 * density)
    val height = start + (16 * density - start) * lift - (10 * flatten + 4 * fade) * density
    val width = start + (16 * density - start) * lift + 12 * flatten * density
    val span = width + (host.width - width) * spread
    val left = (host.width - span) / 2
    val y = top + (liftFrom * 0.5f - start / 2) * (1 - lift)
    val radius = height / 2
    val opacity = (1 - 0.34f * lift + 0.26f * spread) * (1 - fade)
    paint.color = Color.argb(0.14f * opacity, 0f, 0f, 0f)
    canvas.drawRoundRect(left, y + density, left + span, y + height + density, radius, radius, paint)
    paint.color = Color.argb(opacity, 1f, 1f, 1f)
    canvas.drawRoundRect(left, y, left + span, y + height, radius, radius, paint)
    val spokes = 1 - phase(0f, 0.24f)
    if (spokes > 0f) {
      drawSpokes(canvas, host.width / 2f, y + radius, radius, Color.BLACK, BayPull.spin(released)) { index -> (0.3f + 0.1f * index) * spokes }
    }
  }
}
