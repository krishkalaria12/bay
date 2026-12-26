package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.dp
import bay.design.BarSize

/** What the bar covers of the page: itself and the room it keeps on both sides. Chromium takes it as its bottom controls. */
internal val BAR_COVER = BarSize.bottom + BarSize.height + BarSize.bottom

/** How far the page scrolls down before the bar is gone, and back up before it returns, as a part of [BAR_COVER]. */
internal val HIDE_TRAVEL = 48.dp / BAR_COVER
internal val SHOW_TRAVEL = 14.dp / BAR_COVER

/** Chromium reports the fraction of [BAR_COVER] scrolled offscreen. */
internal class ReadingBar {
    var progress by mutableFloatStateOf(0f)
        private set
    val hidden get() = progress == 1f
    private var peak = 0f

    fun move(offset: Float) {
        if (!hidden) {
            // After a reversal Chromium keeps reporting the remaining travel back to zero.
            if (progress > 0f || offset > peak) {
                progress = (offset / HIDE_TRAVEL).coerceIn(0f, 1f)
            }
            peak = offset
        } else {
            // Reverse from wherever the finger turned, even if the bar hadn't travelled all the way.
            peak = maxOf(peak, offset)
            if (peak - offset >= SHOW_TRAVEL) {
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
