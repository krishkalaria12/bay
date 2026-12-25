package bay.app.browser

import android.content.Context
import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.Action
import bay.core.TipId
import bay.design.BarSize
import bay.design.BayText
import bay.design.Elevation
import bay.design.FORESIGHT_S
import bay.design.Motion
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.pressFeedback
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** How long a message stays: to read it, or to change your mind with Undo. */
private const val READ_MS = 2_500L
private const val UNDO_MS = 8_000L

/** A screen reader first finishes what it was saying, and its user then has to find the button. */
private const val SPOKEN_READ_MS = 8_000L
private const val SPOKEN_UNDO_MS = 30_000L

internal fun messageTime(withAction: Boolean, spoken: Boolean): Long = when {
    spoken -> if (withAction) SPOKEN_UNDO_MS else SPOKEN_READ_MS
    else -> if (withAction) UNDO_MS else READ_MS
}

/** [messageTime] on this phone, and never less than its own setting for how long to leave messages up. */
internal fun Context.messageTime(withAction: Boolean): Long {
    val accessibility = getSystemService(AccessibilityManager::class.java)
    val time = messageTime(withAction, accessibility?.isTouchExplorationEnabled == true)
    if (accessibility == null) return time
    val content = AccessibilityManager.FLAG_CONTENT_TEXT or if (withAction) AccessibilityManager.FLAG_CONTENT_CONTROLS else 0
    return maxOf(time, accessibility.getRecommendedTimeoutMillis(time.toInt(), content).toLong())
}

/** What can stand over the bar. */
internal sealed interface BarMessage {
    val key: Any

    data class Said(val toast: ToastMessage) : BarMessage {
        override val key get() = toast.id
    }

    data class Selected(val selection: BrowserModel.PageSelection) : BarMessage {
        override val key get() = "selection"
    }

    data class Download(val id: String) : BarMessage {
        override val key get() = id
    }

    data class Tip(val tip: TipId) : BarMessage {
        override val key get() = tip
    }
}

/** The one message over the bar; the rest wait. What was just said goes first, then what the person is doing. */
internal fun barMessage(toast: ToastMessage?, selection: BrowserModel.PageSelection?, download: String?, tip: TipId?): BarMessage? = when {
    toast != null -> BarMessage.Said(toast)
    selection != null -> BarMessage.Selected(selection)
    download != null -> BarMessage.Download(download)
    tip != null -> BarMessage.Tip(tip)
    else -> null
}

/** Where messages show, one at a time: each rises in, and a newer one takes the older one's place. */
@Composable
internal fun MessageSlot(browser: BrowserModel, strings: Strings, message: BarMessage?) {
    val rise = with(LocalDensity.current) { Space.md.roundToPx() }
    AnimatedContent(
        message, contentKey = { it?.key }, contentAlignment = Alignment.BottomCenter, label = "message",
        transitionSpec = {
            (fadeIn(Motion.tint()) + slideInVertically(Motion.snap.spec()) { rise } + scaleIn(Motion.snap.spec(), 0.96f))
                .togetherWith(fadeOut(Motion.exit()) + scaleOut(Motion.exit(), 0.96f)).using(SizeTransform(clip = false) { _, _ -> Motion.snap.spec() })
        },
    ) { shown ->
        if (shown == null) return@AnimatedContent Box(Modifier.fillMaxWidth())
        Box(Modifier.padding(bottom = Space.md)) {
            when (shown) {
                is BarMessage.Said -> Toast(shown.toast, browser::dismissToast)
                is BarMessage.Selected -> SelectionActions(browser, strings, shown.selection)
                is BarMessage.Download -> browser.app.downloads.firstOrNull { it.id == shown.id }?.let {
                    Box(Modifier.dismissDown(browser::dismissDownload)) { DownloadToast(browser, strings, it) }
                }
                is BarMessage.Tip -> TipMessage(browser, strings, shown.tip)
            }
        }
    }
}

@Composable
private fun TipMessage(browser: BrowserModel, strings: Strings, tip: TipId) {
    val key = if (tip == TipId.BLOCKING) "tip.blocking" else "tip.bar"
    val seen = { browser.app.dispatch(Action.TipSeen(tip)); Unit }
    Box(Modifier.dismissDown(seen)) { TipCard(strings.t("$key.title"), strings.t("$key.body"), strings.t("tip.gotIt"), seen) }
    // An unanswered tip goes after a while; it has been seen.
    LaunchedEffect(tip) {
        delay(12_000)
        seen()
    }
}

private val CORNER = 18.dp

/** One short message above the bar, with its action (Undo) when it has one. TalkBack reads it as it appears. */
@Composable
fun Toast(toast: ToastMessage, onDone: () -> Unit) {
    val view = LocalView.current
    LaunchedEffect(toast.id) { view.announceForAccessibility(toast.actionLabel?.let { "${toast.text}. $it" } ?: toast.text) }
    val colors = Theme.colors
    val shape = RoundedCornerShape(CORNER)
    val label = toast.actionLabel
    val action = toast.action
    Row(
        // The theme's ink turned round, so a message stands out from the page and from the bar under it.
        Modifier.fillMaxWidth().dismissDown(onDone).elevated(Elevation.floating, shape).background(colors.foreground, shape)
            .heightIn(min = 50.dp).padding(start = 18.dp, end = if (action == null) 18.dp else Space.xs),
        horizontalArrangement = Arrangement.spacedBy(Space.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayText(
            toast.text, Modifier.weight(1f).padding(vertical = Space.sm).testTag(if (toast.notice) "reading-notice" else "toast").semantics { liveRegion = LiveRegionMode.Polite },
            variant = TextVariant.CALLOUT, color = colors.background, maxLines = 2,
        )
        if (label != null && action != null) {
            Box(
                Modifier.heightIn(min = BarSize.target).testTag("toast-action")
                    .pressFeedback {
                        onDone()
                        action()
                    }
                    .clearAndSetSemantics { contentDescription = label; role = Role.Button }
                    .padding(horizontal = Space.lg),
                contentAlignment = Alignment.Center,
            ) { BayText(label, variant = TextVariant.CALLOUT, weight = FontWeight.SemiBold, color = colors.background) }
        }
    }
}

/** Drags down to be put away, following the finger; the other way it hardly gives. A screen reader has Dismiss. */
internal fun Modifier.dismissDown(onDismiss: () -> Unit): Modifier = composed {
    val scope = rememberCoroutineScope()
    val offset = remember { Animatable(0f) }
    val height = remember { intArrayOf(1) }
    onSizeChanged { height[0] = it.height.coerceAtLeast(1) }
        .semantics { dismiss { onDismiss(); true } }
        .graphicsLayer {
            translationY = if (offset.value > 0) offset.value else offset.value * 0.18f
            alpha = 1f - (offset.value / (height[0] * 1.5f)).coerceIn(0f, 1f)
        }
        .draggable(
            rememberDraggableState { amount -> scope.launch { offset.snapTo(offset.value + amount) } },
            Orientation.Vertical,
            startDragImmediately = offset.isRunning,
            onDragStopped = { velocity ->
                if (offset.value + velocity * FORESIGHT_S > height[0] / 2) {
                    offset.animateTo(height[0] * 1.5f, Motion.snap.spec(), velocity)
                    onDismiss()
                } else {
                    offset.animateTo(0f, Motion.snap.spec(), velocity)
                }
            },
        )
}
