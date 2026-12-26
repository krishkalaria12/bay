package bay.design

import android.provider.Settings
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ExperimentalComposeApi
import androidx.compose.runtime.MonotonicFrameClock
import androidx.compose.runtime.monotonicFrameClock
import androidx.compose.runtime.remember
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.withContext

/** With reduced motion a move becomes a fade this long; following a finger stays. */
const val FADE_MS = 150

/** Where a finger letting go is headed: its place plus this many seconds of its speed. */
const val FORESIGHT_S = 0.15f

/** Whether the system asks for less motion (animations off): every animation in Bay is then a fade or nothing. */
@Composable
fun reducedMotion(): Boolean {
    val resolver = LocalContext.current.contentResolver
    return remember(resolver) { Settings.Global.getFloat(resolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
}

/** Animations off scales every Compose animation to no time at all, fades with it. This gives a fade its time back. */
private object FadeTime : MotionDurationScale {
    override val scaleFactor = 1f
}

/** The fade that stands in for a move with reduced motion. */
suspend fun fade(from: Float, to: Float, onValue: (Float) -> Unit) = withContext(FadeTime) {
    animate(from, to, animationSpec = tween(FADE_MS, easing = LinearEasing)) { value, _ -> onValue(value) }
}

/** Frames further apart than this are late: two of a 60 Hz screen's. */
private const val LATE_NS = 34_000_000L

/** A clock that stands still while a frame is late. */
internal class SteadyClock(private val frames: MonotonicFrameClock) : MonotonicFrameClock {
    private var last: Long? = null
    private var late = 0L

    override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R = frames.withFrameNanos { now ->
        last?.let { late += (now - it - LATE_NS).coerceAtLeast(0) }
        last = now
        onFrame(now - late)
    }
}

/**
 * Runs animations that start as something large is first built. Its first frames are late, and by the time they show a
 * plain animation has covered most of its way, which looks like a jump; here it goes on from where it was last seen.
 */
@OptIn(ExperimentalComposeApi::class)
suspend fun <T> steadily(block: suspend CoroutineScope.() -> T): T =
    withContext(SteadyClock(currentCoroutineContext().monotonicFrameClock), block)
