package bay.app.browser

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.CommitPoint
import bay.design.FORESIGHT_S
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback
import java.text.DateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.launch
import bay.core.DayBounds
import bay.core.DayGroupId
import bay.core.groupByDay

private val ROW_HEIGHT = 56.dp

/** As wide as a site's icon, for the rows that show another. */
internal val LEADING = 28.dp

/** How far a row is swiped before letting go takes it off its list. */
private val REMOVE_DISTANCE = 96.dp

/** The text size from which a title gets a second line rather than being cut after a word or two. */
private const val ROOMY_SCALE = 1.5f

/** Takes a row off its list: a swipe to the left, or an action a screen reader finds under [label]. */
internal class RowRemoval(val label: String, val run: () -> Unit)

/** What a row's touches do, and what a screen reader hears of it. */
internal class RowTouch(val testID: String, val label: String, val detail: String?, val enabled: Boolean = true, val onOpen: () -> Unit)

/**
 * A row of History, Downloads or Archive: an icon, a title and a detail line. A tap opens it, holding it starts
 * selecting, and then a tap picks it. [below] stands under the detail line (a download's progress).
 */
@Composable
internal fun LibraryRow(
    library: LibraryState,
    strings: Strings,
    id: String,
    title: String,
    touch: RowTouch,
    removal: RowRemoval?,
    modifier: Modifier = Modifier,
    detailID: String? = null,
    lit: Boolean = false,
    leading: @Composable () -> Unit,
    below: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val colors = Theme.colors
    val selecting = library.selecting
    val picked = id in library.selected
    val selectable = removal != null
    val lines = titleLines()
    SwipeAway(removal?.takeUnless { selecting }, modifier) {
        Row(
            Modifier.fillMaxWidth().background(if (picked || lit) colors.accent.copy(alpha = 0.14f) else colors.surface),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier.weight(1f).heightIn(min = ROW_HEIGHT).testTag(touch.testID)
                    .semantics {
                        contentDescription = touch.label
                        touch.detail?.let { stateDescription = it }
                        if (selecting && selectable) {
                            role = Role.Checkbox
                            toggleableState = ToggleableState(picked)
                        }
                        if (removal != null && !selecting) {
                            customActions = listOf(CustomAccessibilityAction(removal.label) { removal.run(); true })
                        }
                    }
                    .pressFeedback(
                        enabled = if (selecting) selectable else touch.enabled || selectable,
                        onHold = if (selectable && !selecting) ({ library.toggle(id) }) else null,
                        onHoldLabel = strings.t("tabGroup.select"),
                    ) { if (selecting) library.toggle(id) else if (touch.enabled) touch.onOpen() }
                    .padding(horizontal = Space.lg, vertical = Space.sm),
                horizontalArrangement = Arrangement.spacedBy(Space.md),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (selecting) SelectionMark(picked, Modifier.alpha(if (selectable) 1f else 0f))
                leading()
                Column(Modifier.weight(1f)) {
                    BayText(title, Modifier.clearAndSetSemantics {}, variant = TextVariant.CALLOUT, maxLines = lines)
                    if (touch.detail != null) {
                        val said = if (detailID != null) Modifier.testTag(detailID) else Modifier.clearAndSetSemantics {}
                        BayText(touch.detail, said, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = lines)
                    }
                    below?.invoke()
                }
            }
            if (!selecting) trailing?.invoke()
        }
    }
}

/** Two lines for a title once the text is large, one before that. */
@Composable
internal fun titleLines(): Int = if (LocalDensity.current.fontScale >= ROOMY_SCALE) 2 else 1

/** Whether a row is picked, at its start. */
@Composable
internal fun SelectionMark(picked: Boolean, modifier: Modifier = Modifier) {
    BayIconView(if (picked) BayIcon.CHECK else BayIcon.UNSELECTED, modifier.size(IconSize.control), size = IconSize.control, color = if (picked) Theme.colors.accent else Theme.colors.muted)
}

/**
 * A row that a swipe to the left takes away. A finger that sets off to the right is the drawer's. With no [removal] it
 * stays where it is.
 */
@Composable
internal fun SwipeAway(removal: RowRemoval?, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    val offset = remember { Animatable(0f) }
    val current by rememberUpdatedState(removal)
    Box(
        modifier.fillMaxWidth().pointerInput(Unit) {
            val distance = REMOVE_DISTANCE.toPx()
            val point = CommitPoint()
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                if (current == null) return@awaitEachGesture
                val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over -> if (over < 0f) change.consume() } ?: return@awaitEachGesture
                val tracker = VelocityTracker()
                var at = offset.value
                val lifted = horizontalDrag(start.id) { change ->
                    at = (at + change.positionChange().x).coerceAtMost(0f)
                    tracker.addPosition(change.uptimeMillis, Offset(at, 0f))
                    change.consume()
                    val next = at
                    scope.launch { offset.snapTo(next) }
                    if (point.moved(next < -distance)) Haptics.tick(view)
                }
                point.reset()
                val speed = if (lifted) tracker.calculateVelocity().x else 0f
                val goes = lifted && at + speed * FORESIGHT_S < -distance
                val width = size.width.toFloat()
                scope.launch {
                    if (goes) {
                        Haptics.commit(view)
                        offset.animateTo(-width, Motion.exit(), speed)
                        current?.run?.invoke()
                    } else {
                        offset.animateTo(0f, Motion.settle.spec(), speed)
                    }
                }
            }
        },
    ) {
        BayIconView(
            BayIcon.DELETE,
            Modifier.align(Alignment.CenterEnd).padding(end = Space.section).graphicsLayer { alpha = (-offset.value / REMOVE_DISTANCE.toPx()).coerceIn(0f, 1f) },
            size = IconSize.row, color = Theme.colors.danger,
        )
        Box(Modifier.graphicsLayer { translationX = offset.value }) { content() }
    }
}

/** A day over its rows. It stays at the top of the list while they scroll by, so it hides what passes under it. */
@Composable
internal fun DayHeading(day: DayGroupId, strings: Strings) {
    Box(Modifier.fillMaxWidth().background(Theme.colors.surface).padding(horizontal = Space.lg).padding(top = Space.md, bottom = Space.xs)) {
        BayText(
            strings.t("history.group.${day.name.lowercase()}"), Modifier.semantics { heading() },
            variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, tone = TextTone.MUTED,
        )
    }
}

/** Entries (newest first) in the day groups the core picks by the phone's calendar: Today, Yesterday, This week, Earlier. */
internal fun <T> dayGroups(entries: List<T>, at: (T) -> Long): List<Pair<DayGroupId, List<T>>> {
    val day = Calendar.getInstance().apply {
        set(Calendar.HOUR_OF_DAY, 0)
        set(Calendar.MINUTE, 0)
        set(Calendar.SECOND, 0)
        set(Calendar.MILLISECOND, 0)
    }
    val today = day.timeInMillis
    val yesterday = (day.clone() as Calendar).apply { add(Calendar.DAY_OF_MONTH, -1) }.timeInMillis
    val week = (day.clone() as Calendar).apply { add(Calendar.DAY_OF_MONTH, -6) }.timeInMillis
    return groupByDay(entries.map(at), DayBounds(today, yesterday, week)).map { group ->
        group.id to group.entries.map { entries[it.toInt()] }
    }
}

/** "14:05" or "2:05 PM", as the language writes a time. */
internal fun clockTime(millis: Long, locale: String): String =
    DateFormat.getTimeInstance(DateFormat.SHORT, Locale.forLanguageTag(locale)).format(Date(millis))
