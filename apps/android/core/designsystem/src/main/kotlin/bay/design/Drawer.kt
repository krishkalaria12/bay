package bay.design

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.coroutines.cancellation.CancellationException

/** How much of the screen the drawer covers; the rest is a sliver of what it lies over. */
private const val WIDTH = 0.86f
private val MAX_WIDTH = 420.dp

/** How dark the sliver gets. */
private const val DIM = 0.55f

/** How far a back gesture held to its end takes the drawer along, as a part of its width. */
private const val PEEK = 0.2f

/**
 * Bay's drawer: a panel along the screen's right edge, as tall as the screen, over a sliver of what is behind it. A
 * drag to the right, a tap on the sliver or Back puts it away. Like a sheet it has one value for its slide in, the
 * finger and its slide out ([SheetMotion]), so each goes on from where the last one left it.
 */
@Composable
fun BayDrawer(
    visible: Boolean, title: String, testID: String, closeID: String, close: String, onClose: () -> Unit, modifier: Modifier = Modifier,
    content: @Composable BoxScope.() -> Unit,
) {
    val reduced = reducedMotion()
    val drawer = remember { SheetMotion(reduced = reduced) }
    if (!visible && !drawer.present) return
    LaunchedEffect(visible, drawer.releases) { drawer.follow(visible) }
    PredictiveBackHandler(enabled = visible) { events ->
        val from = drawer.offset
        try {
            events.collect { drawer.sink(from, it.progress * PEEK) }
            onClose()
        } catch (cancelled: CancellationException) {
            drawer.settle()
            throw cancelled
        }
    }
    val away by rememberUpdatedState(onClose)
    val density = LocalDensity.current
    val finger = remember(density) { SheetFinger(drawer, density, { away() }) }
    BoxWithConstraints(modifier.fillMaxSize().testTag(testID)) {
        // The whole screen behind is dimmed, status bar included, and the panel starts below it.
        val width = minOf(maxWidth * WIDTH, MAX_WIDTH)
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = drawer.openness }.background(Color.Black.copy(alpha = DIM)))
        Box(
            Modifier.fillMaxHeight().width(maxWidth - width).testTag(closeID)
                .semantics { contentDescription = close; role = Role.Button }
                .clickable(remember { MutableInteractionSource() }, null, enabled = visible, onClick = onClose),
        )
        Box(
            Modifier.align(Alignment.CenterEnd).width(width).fillMaxHeight().statusBarsPadding()
                .onSizeChanged { drawer.height = it.width.toFloat() }
                .graphicsLayer {
                    translationX = drawer.offset
                    // Measured but not yet at its starting place, beside the screen.
                    alpha = if (drawer.present) drawer.opacity else 0f
                }
                .clip(RoundedCornerShape(topStart = Radius.panel)).background(Theme.colors.surface)
                .pointerInput(finger, visible) { if (visible) drawerDrag(finger) }
                .pane(title),
            content = content,
        )
    }
}

/** A finger that sets off to the right takes the drawer along. Any other way is for its lists and their rows. */
private suspend fun PointerInputScope.drawerDrag(finger: SheetFinger) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false)
    val tracker = VelocityTracker()
    var travelled = 0f
    val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over -> if (over > 0f) change.consume() } ?: return@awaitEachGesture
    finger.grab()
    val lifted = horizontalDrag(start.id) { change ->
        val amount = change.positionChange().x
        travelled += amount
        // The drawer moves under the finger, so its speed is measured on the distance travelled.
        tracker.addPosition(change.uptimeMillis, Offset(travelled, 0f))
        finger.pull(amount)
        change.consume()
    }
    finger.release(if (lifted) tracker.calculateVelocity().x else 0f)
}
