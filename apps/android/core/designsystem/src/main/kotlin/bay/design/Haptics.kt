package bay.design

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View

/**
 * Bay's haptics. A plain tap has none: the finger already knows it tapped. What it can't see gets one, such as how far
 * a swipe has to go, what a hold picked up, or what's under a finger that slides.
 */
object Haptics {
    /** A swipe has gone far enough to count, or has come back from there. */
    fun tick(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
    }

    /** A hold opened or picked something up. */
    fun hold(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
    }

    /** A swipe or a drop went through: firmer than the tick before it. */
    fun commit(view: View) {
        view.performHapticFeedback(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.GESTURE_END else HapticFeedbackConstants.CONTEXT_CLICK)
    }

    /** A finger slides onto the next choice. */
    fun select(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
    }

    /** What was asked for can't be done. */
    fun reject(view: View) {
        view.performHapticFeedback(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS)
    }

    /** Something that took a while finished: a file saved. */
    fun done(view: View) {
        view.performHapticFeedback(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.CONTEXT_CLICK)
    }
}

/** Ticks as a swipe goes past the point where letting go commits it, and once more when it comes back from there. */
class CommitPoint {
    var passed = false
        private set

    /** Whether [now] is past the point; true when that changed, which is when to tick. */
    fun moved(now: Boolean): Boolean {
        if (now == passed) return false
        passed = now
        return true
    }

    fun reset() {
        passed = false
    }
}
