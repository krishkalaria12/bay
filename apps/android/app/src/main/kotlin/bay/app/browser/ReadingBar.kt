package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.setValue

/** Chromium reports the fraction of the 64dp bottom controls scrolled offscreen. */
internal class ReadingBar {
    var progress by mutableFloatStateOf(0f)
        private set
    val hidden get() = progress == 1f
    private var peak = 0f

    fun move(offset: Float) {
        if (!hidden) {
            // After a reversal Chromium keeps reporting the remaining travel back to zero.
            if (progress > 0f || offset > peak) {
                progress = (offset / (48f / 64f)).coerceIn(0f, 1f)
            }
            peak = offset
        } else {
            // Reverse from wherever the finger turned, even if the bar hadn't travelled all the way.
            peak = maxOf(peak, offset)
            if (peak - offset >= 14f / 64f) {
                progress = 0f
                peak = offset
            }
        }
    }

    fun show() {
        progress = 0f
        peak = 0f
    }
}
