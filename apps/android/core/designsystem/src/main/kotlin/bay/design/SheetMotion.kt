package bay.design

import androidx.compose.animation.core.animate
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
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** How far a slow drag has to bring a sheet from where it stood: down to close it, up to stand it at its full height. */
private val CLOSE_DISTANCE = 80.dp

/** A release faster than this (per second) is a flick: its direction decides, however far the sheet came. */
private val FLICK_SPEED = 400.dp

/** Where a finger leaves a sheet when it lets go. */
enum class SheetStop { CLOSED, REST, FULL }

/**
 * Where a sheet let go [offset] below its first height (above it when negative), moving down at [velocity], goes.
 * [room] is how much taller it can still stand; 0 for a sheet that shows all it holds.
 */
internal fun sheetStop(offset: Float, velocity: Float, room: Float, distance: Float, flick: Float): SheetStop = when {
    offset < 0f && room > 0f -> when {
        velocity <= -flick -> SheetStop.FULL
        velocity >= flick -> SheetStop.REST
        offset < -room / 2 -> SheetStop.FULL
        else -> SheetStop.REST
    }
    velocity <= -flick -> SheetStop.REST
    velocity >= flick -> if (offset > 0f) SheetStop.CLOSED else SheetStop.REST
    offset > distance -> SheetStop.CLOSED
    else -> SheetStop.REST
}

/**
 * Where a sheet is: one value for its slide in, the finger and its slide out, so each goes on from where the last one
 * left it, at the speed it had. One that is [open] already doesn't slide in.
 */
class SheetMotion(open: Boolean = false, private val reduced: Boolean = false) {
    private var speed = 0f
    private var moving: Job? = null

    /** The sheet's height; 0 until it's measured. */
    var height by mutableFloatStateOf(0f)

    private var rest = 0
    private var most = 0
    private var whole: () -> Int = { 0 }

    /** How much taller the sheet can stand than at first. */
    val room get() = (minOf(whole(), most) - rest).coerceAtLeast(0).toFloat()

    /** Laid out: the tallest it may stand at first and at most, and what all it holds would take ([holds]). */
    internal fun stands(first: Int, most: Int, holds: () -> Int) {
        rest = first
        this.most = most
        whole = holds
    }

    /** On screen, or on its way in or out. */
    var present by mutableStateOf(open)
        private set

    /** Pulled up to its full height. */
    var full by mutableStateOf(false)
        private set

    /** Counts the times a finger let go, each of which sends the sheet on. */
    var releases by mutableIntStateOf(0)
        private set

    /** How far below its first height the sheet is; above it when negative. */
    var offset by mutableFloatStateOf(0f)
        private set

    /** What a fade shows of the sheet with reduced motion, which slides nothing. */
    var opacity by mutableFloatStateOf(1f)
        private set

    /** 1 when open, 0 when gone: how much of the backdrop shows. */
    val openness get() = when {
        !present -> 0f
        height == 0f -> opacity
        else -> (1f - offset / height).coerceIn(0f, 1f) * opacity
    }

    /** Goes to where [visible] says, from wherever it is. */
    suspend fun follow(visible: Boolean) {
        if (visible) {
            if (!present) {
                val tall = snapshotFlow { height }.first { it > 0f }
                full = false
                offset = if (reduced) 0f else tall
                opacity = if (reduced) 0f else 1f
                present = true
            }
            if (reduced && opacity < 1f) move { fade(opacity, 1f) { opacity = it } }
            // Flung up, it stops at its place: over that there is no sheet to show.
            else glide(if (full) -room else 0f)
        } else {
            val gone = if (reduced) move { fade(opacity, 0f) { opacity = it } } else glide(height)
            if (!gone) return
            present = false
            full = false
            height = 0f
        }
    }

    /** Springs to [target] at the speed the finger or the last move left it; false when a finger took hold on the way. */
    private suspend fun glide(target: Float): Boolean = move {
        val above = target.coerceAtMost(offset)
        animate(offset, target, speed, Motion.settle.spec(0.5f)) { value, velocity ->
            offset = value.coerceAtLeast(above)
            speed = velocity
        }
    }

    private suspend fun move(block: suspend () -> Unit): Boolean = coroutineScope {
        var arrived = false
        val job = launch {
            block()
            speed = 0f
            arrived = true
        }
        moving = job
        job.join()
        arrived
    }

    /** A finger took hold: whatever was moving the sheet stops there. */
    internal fun grab() {
        moving?.cancel()
        speed = 0f
        offset = offset.coerceAtLeast(-room)
    }

    internal fun dragTo(next: Float) {
        moving?.cancel()
        offset = next
    }

    /** A back gesture lowers it from where it stood, by a part of its height. */
    internal fun sink(from: Float, part: Float) = dragTo(from + part * height)

    /** Back to where it stands, with nothing to say about it. */
    internal fun settle() {
        releases++
    }

    /** The finger let go, moving down at [velocity]. */
    internal fun release(velocity: Float, stop: SheetStop) {
        speed = velocity
        full = stop == SheetStop.FULL
        releases++
    }

    /** Stands it at its full height, or back at its first. */
    fun toggleFull() {
        if (room <= 0f) return
        full = !full
        releases++
    }
}

/**
 * One finger on a sheet: how far it pulls it and what letting go does. [liftRoom] is given when the sheet opens
 * something once lifted that far ([onLift]).
 */
internal class SheetFinger(
    private val sheet: SheetMotion, private val density: Density, private val onClose: () -> Unit, private val onLift: (() -> Unit)? = null,
) {
    private val highest get() = if (onLift == null) -sheet.room else -with(density) { LIFT_ROOM.toPx() }

    /** The sheet stands somewhere it wouldn't rest, so the finger is what holds it. */
    var holding = false
        private set

    fun grab() {
        if (holding) return
        holding = true
        sheet.grab()
    }

    /** Pulls by [amount]; returns how much of it the sheet took. */
    fun pull(amount: Float): Float {
        val from = sheet.offset
        val next = (from + amount).coerceAtLeast(minOf(from, highest))
        if (next == from) return 0f
        grab()
        sheet.dragTo(next)
        return next - from
    }

    fun release(velocity: Float) = with(density) {
        if (!holding) return@with
        holding = false
        val stop = sheetStop(sheet.offset, velocity, if (onLift == null) sheet.room else 0f, CLOSE_DISTANCE.toPx(), FLICK_SPEED.toPx())
        val lifted = onLift != null && sheet.offset < -LIFT_DISTANCE.toPx()
        sheet.release(velocity, stop)
        if (stop == SheetStop.CLOSED) onClose() else if (lifted) onLift?.invoke()
    }

    private companion object {
        /** How far a sheet with something above it can be lifted, and how much of that opens it. */
        val LIFT_ROOM = 80.dp
        val LIFT_DISTANCE = 52.dp
    }
}

/** Moves the sheet with a finger on its top, from where the sheet is, even on its way in. */
suspend fun PointerInputScope.sheetDrag(sheet: SheetMotion, onClose: () -> Unit) = sheetDrag(SheetFinger(sheet, this, onClose))

internal suspend fun PointerInputScope.sheetDrag(finger: SheetFinger) {
    var travelled = 0f
    val tracker = VelocityTracker()
    detectVerticalDragGestures(
        onDragStart = {
            travelled = 0f
            tracker.resetTracking()
            finger.grab()
        },
        onDragEnd = { finger.release(tracker.calculateVelocity().y) },
        onDragCancel = { finger.release(0f) },
        onVerticalDrag = { change, amount ->
            travelled += amount
            // The sheet moves under the finger, so its speed is measured on the distance travelled.
            tracker.addPosition(change.uptimeMillis, Offset(0f, travelled))
            finger.pull(amount)
            change.consume()
        },
    )
}
