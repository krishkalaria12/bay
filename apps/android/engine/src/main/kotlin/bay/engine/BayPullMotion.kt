package bay.engine

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.exp

/** How the page answers a pull, and how it moves once the finger lets go. Lengths are in pixels, times in seconds. */
internal object BayPull {
  /** The page follows the finger at this share of its speed, and slower the further it goes past the trigger. */
  private const val FOLLOW = 0.55f

  /** Where the page is when the finger has moved `finger`: never past twice `threshold`, and no hard stop on the way. */
  fun offset(finger: Float, threshold: Float): Float {
    val pull = finger.coerceAtLeast(0f) * FOLLOW
    val over = pull - threshold
    return if (over <= 0f) pull else threshold + threshold * over / (over + threshold)
  }

  /** The finger's travel that puts the page at `offset`: a pull that starts while the page is still down goes on from there. */
  fun finger(offset: Float, threshold: Float): Float {
    val over = (offset - threshold).coerceIn(0f, threshold * 0.98f)
    val pull = if (over <= 0f) offset.coerceAtLeast(0f) else threshold + threshold * over / (threshold - over)
    return pull / FOLLOW
  }

  /** The page's speed when the finger's is `velocity`, at `offset`. */
  fun velocity(velocity: Float, offset: Float, threshold: Float): Float {
    val left = 1f - ((offset - threshold) / threshold).coerceIn(0f, 1f)
    return velocity * FOLLOW * left * left
  }

  /** The spinner's turn in degrees, `seconds` after the release: it gathers speed, then keeps it. */
  fun spin(seconds: Float): Float = 420f * (seconds - 0.16f * (1f - exp(-seconds / 0.16f)))
}

/**
 * A critically damped spring from `from` to `to`, starting at the finger's own speed. It is worked out from the time
 * rather than frame by frame, so a late frame lands where it should be instead of slowing the page down.
 */
internal class BaySettle(private val from: Float, val to: Float, private val velocity: Float, response: Float = 0.36f) {
  private val rate = (2 * PI / response).toFloat()

  fun at(seconds: Float): Float {
    val away = from - to
    return to + (away + (velocity + rate * away) * seconds) * exp(-rate * seconds)
  }

  /** Within half a pixel for good: far enough along that the spring can't swing out again. */
  fun settled(seconds: Float): Boolean = seconds * rate > 4f && abs(at(seconds) - to) < 0.5f
}
