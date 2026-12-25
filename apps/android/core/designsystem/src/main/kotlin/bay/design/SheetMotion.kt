package bay.design

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** How far down a slow drag has to bring a sheet to close it. */
private val CLOSE_DISTANCE = 80.dp

/** A release faster than this (per second) is a flick: its direction decides, however far the sheet came. */
private val FLICK_SPEED = 400.dp

/** How far a sheet with something above it can be lifted, and how much of that opens it. */
private val LIFT_ROOM = 80.dp
private val LIFT_DISTANCE = 52.dp

/** Whether letting go of a sheet [offset] below its place, moving down at [velocity], closes it. */
internal fun sheetCloses(offset: Float, velocity: Float, distance: Float, flick: Float): Boolean = when {
    velocity <= -flick -> false
    velocity >= flick -> offset > 0f
    else -> offset > distance
}

/**
 * Where a sheet is: one value for its slide in, the finger and its slide out, so each goes on from where the last one
 * left it, at the speed it had. One that is [open] already doesn't slide in.
 */
class SheetMotion(open: Boolean = false) {
    private val position = Animatable(0f)
    private var speed = 0f

    /** The sheet's height; 0 until it's measured. */
    var height by mutableFloatStateOf(0f)

    /** On screen, or on its way in or out. */
    var present by mutableStateOf(open)
        private set

    /** Counts the times a finger let go, each of which sends the sheet on. */
    var releases by mutableIntStateOf(0)
        private set

    /** How far below its open place the sheet is. */
    val offset get() = position.value

    /** 1 when open, 0 when gone: how much of the backdrop shows. */
    val openness get() = when {
        !present -> 0f
        height == 0f -> 1f
        else -> (1f - position.value / height).coerceIn(0f, 1f)
    }

    /** Goes to where [visible] says, from wherever it is. */
    suspend fun follow(visible: Boolean) {
        val velocity = speed
        speed = 0f
        if (visible) {
            if (!present) {
                position.snapTo(snapshotFlow { height }.first { it > 0f })
                present = true
            }
            // Flung up, it stops at its place: over that there is no sheet to show.
            position.updateBounds(lowerBound = minOf(0f, offset))
            position.animateTo(0f, Motion.settle.spec(), velocity)
        } else {
            position.animateTo(height, Motion.settle.spec(), velocity)
            present = false
            height = 0f
        }
    }

    internal suspend fun dragTo(offset: Float) {
        position.updateBounds(lowerBound = null)
        position.snapTo(offset)
    }

    /** The finger let go, moving down at [velocity]. */
    internal fun release(velocity: Float) {
        speed = velocity
        releases++
    }
}

/** Moves the sheet with a finger on its top, from where the sheet is, even on its way in. */
suspend fun PointerInputScope.sheetDrag(sheet: SheetMotion, onClose: () -> Unit, onSwipeUp: (() -> Unit)? = null) = coroutineScope {
    val highest = if (onSwipeUp == null) 0f else -LIFT_ROOM.toPx()
    var finger = 0f
    val tracker = VelocityTracker()
    detectVerticalDragGestures(
        onDragStart = {
            finger = sheet.offset
            tracker.resetTracking()
        },
        onDragEnd = {
            val velocity = tracker.calculateVelocity().y
            val offset = sheet.offset
            sheet.release(velocity)
            if (sheetCloses(offset, velocity, CLOSE_DISTANCE.toPx(), FLICK_SPEED.toPx())) onClose()
            else if (offset < -LIFT_DISTANCE.toPx()) onSwipeUp?.invoke()
        },
        onDragCancel = { sheet.release(0f) },
        onVerticalDrag = { change, amount ->
            finger += amount
            // The sheet moves under the finger, so its speed is measured on the distance travelled.
            tracker.addPosition(change.uptimeMillis, Offset(0f, finger))
            launch { sheet.dragTo(finger.coerceAtLeast(highest)) }
        },
    )
}
