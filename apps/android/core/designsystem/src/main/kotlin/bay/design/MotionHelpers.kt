package bay.design

import android.provider.Settings
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.platform.LocalContext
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
