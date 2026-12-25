package bay.design

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.design.Row as BayRow
import kotlin.math.roundToInt

/** A round button in a sheet's header: close, back, or one of the sheet's own. */
@Composable
fun SheetIconButton(icon: BayIcon, label: String, modifier: Modifier = Modifier, muted: Boolean = true, enabled: Boolean = true, onClick: () -> Unit) {
    val colors = Theme.colors
    Box(
        modifier.size(36.dp).alpha(if (enabled) 1f else 0.4f)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button }
            .pressFeedback(enabled = enabled, onClick = onClick)
            .background(colors.fill, CircleShape),
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = IconSize.small, color = if (muted) colors.muted else colors.foreground) }
}

/** A section's heading: small and quiet, stepped in to the rows' inset over a group. */
@Composable
fun SectionLabel(text: String, inset: Boolean = false) {
    BayText(
        text,
        Modifier.padding(top = Space.section, bottom = Space.sm).padding(horizontal = if (inset) ROW_INSET else 0.dp).semantics { heading() },
        variant = TextVariant.FOOTNOTE,
        weight = FontWeight.SemiBold,
        tone = TextTone.MUTED,
    )
}

private val ROW_INSET = Space.lg
private val ROW_GAP = 14.dp

/**
 * A section of rows, as Android lists them: flat on the sheet, after a full-width hairline, under its label when it
 * has one. (iPhone puts a section on a rounded card instead.)
 */
@Composable
fun RowGroup(label: String? = null, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Theme.colors.hairline))
        if (label != null) SectionLabel(label, inset = true)
        Column(Modifier.fillMaxWidth().padding(vertical = Space.xs), content = content)
    }
}

/** Between rows in a section: Android lists them without lines, so it only keeps the call sites the same as iPhone's. */
@Suppress("UNUSED_PARAMETER")
@Composable
fun RowDivider(afterIcon: Boolean = true) {
}

/**
 * One tappable row: an icon (or a tinted square), a label with a detail line, its value, and at its end what a tap does.
 * A chevron goes to a page, two small arrows bring a list of choices, a switch turns, a tick is the choice made; a row
 * with none of them does its thing at once.
 */
@Composable
fun ActionRow(
    label: String,
    testID: String,
    icon: BayIcon? = null,
    tint: Color? = null,
    detail: String? = null,
    value: String? = null,
    chevron: Boolean = false,
    choice: Boolean = false,
    toggle: Boolean? = null,
    selected: Boolean = false,
    destructive: Boolean = false,
    enabled: Boolean = true,
    /** The most lines [detail] takes before it is cut. */
    detailLines: Int = 2,
    /** Takes the icon's place: another app's own icon, say. */
    leading: (@Composable () -> Unit)? = null,
    /** Its sides and the space after the icon: a card's by default, a list's own where it sits under list rows. */
    inset: Dp = ROW_INSET,
    gap: Dp = ROW_GAP,
    onClick: () -> Unit,
) {
    val colors = Theme.colors
    Row(
        Modifier.fillMaxWidth().alpha(if (enabled) 1f else 0.4f)
            .testTag(testID)
            .semantics(mergeDescendants = true) {
                role = if (toggle == null) Role.Button else Role.Switch
                if (toggle != null) toggleableState = ToggleableState(toggle)
                // Only a chosen row says so; a row that can't be chosen isn't "checkable".
                if (selected) this.selected = true
            }
            .pressFeedback(enabled = enabled, onClick = onClick)
            .heightIn(min = BayRow.height)
            .padding(horizontal = inset, vertical = Space.md),
        horizontalArrangement = Arrangement.spacedBy(gap),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leading != null) {
            leading()
        } else if (icon != null && tint != null) {
            Box(Modifier.size(29.dp).background(tint, RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) {
                BayIconView(icon, size = IconSize.small, color = Color.White)
            }
        } else if (icon != null) {
            BayIconView(icon, size = IconSize.control, color = if (destructive) colors.danger else colors.foreground)
        }
        // With a large font the value goes under the label, as iOS does at its accessibility sizes: beside it, the two
        // squeezed the label into a word (or part of one) a line.
        val stacked = value != null && LocalDensity.current.fontScale >= STACK_SCALE
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            BayText(label, tone = if (destructive) TextTone.DANGER else TextTone.DEFAULT)
            if (detail != null) BayText(detail, Modifier.testTag("$testID-detail"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, maxLines = detailLines)
            if (stacked) BayText(value, Modifier.testTag("$testID-value"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
        }
        // Beside the label, at most this part of the row: a long translation wraps itself rather than the label.
        if (value != null && !stacked) {
            BayText(
                value, Modifier.partOfRow(VALUE_PART).testTag("$testID-value"),
                variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, maxLines = 2, textAlign = TextAlign.End,
            )
        }
        if (choice) BayIconView(BayIcon.UNFOLD, size = IconSize.small, color = colors.muted)
        if (chevron) BayIconView(BayIcon.CHEVRON, size = IconSize.small, color = colors.muted)
        if (toggle != null) BayToggle(toggle, enabled = enabled)
        if (selected) BayIconView(BayIcon.TICK, size = IconSize.row, color = colors.accent)
    }
}

/** No wider than this part of what the row still has for it. */
private fun Modifier.partOfRow(part: Float) = layout { measurable, constraints ->
    val most = if (constraints.hasBoundedWidth) (constraints.maxWidth * part).roundToInt() else constraints.maxWidth
    val placed = measurable.measure(constraints.copy(minWidth = 0, maxWidth = most))
    layout(placed.width, placed.height) { placed.place(0, 0) }
}

private const val VALUE_PART = 0.45f

/** A row that does its usual thing when tapped and has the other ways to do it behind its two arrows, a button of their own. */
@Composable
fun ChoicesRow(label: String, testID: String, icon: BayIcon, onChoices: () -> Unit, choicesLabel: String = label, enabled: Boolean = true, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { ActionRow(label, testID, icon = icon, enabled = enabled, onClick = onClick) }
        Box(
            Modifier.size(52.dp, BayRow.height).alpha(if (enabled) 1f else 0.4f).testTag("$testID-choices")
                .clearAndSetSemantics { contentDescription = choicesLabel; role = Role.DropdownList }
                .pressFeedback(enabled = enabled, onClick = onChoices),
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.UNFOLD, size = IconSize.small, color = Theme.colors.muted) }
    }
}

/** One of a list where a tap picks: a font, a language, a space, a folder. */
class Choice(val label: String, val testID: String, val icon: BayIcon? = null, val selected: Boolean = false, val leading: (@Composable () -> Unit)? = null, val onPick: () -> Unit)

/** The choices of a sheet, or of a page of one: what a row with two small arrows opens. The one made is ticked. */
@Composable
fun ChoiceList(choices: List<Choice>) {
    RowGroup {
        choices.forEach { choice -> ActionRow(choice.label, choice.testID, icon = choice.icon, selected = choice.selected, leading = choice.leading, onClick = choice.onPick) }
    }
}

/** What a zoom control's parts are called. */
class ZoomWords(val label: String, val value: String, val smaller: String, val larger: String, val reset: String)

/**
 * Bay's one zoom control: smaller, the size it is, larger. A tap on the size goes back to the usual one ([onReset], null
 * when it's that already).
 */
@Composable
fun ZoomRow(words: ZoomWords, testID: String, smallerID: String, largerID: String, onSmaller: (() -> Unit)?, onLarger: (() -> Unit)?, onReset: (() -> Unit)?) {
    val colors = Theme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = BayRow.height).padding(start = ROW_INSET, end = Space.sm, top = Space.xs, bottom = Space.xs),
        horizontalArrangement = Arrangement.spacedBy(ROW_GAP),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.TEXT_SIZE, size = IconSize.control)
        BayText(words.label, Modifier.weight(1f))
        Row(Modifier.background(colors.fill, CircleShape), verticalAlignment = Alignment.CenterVertically) {
            ZoomStep("−", smallerID, words.smaller, onSmaller)
            Box(
                Modifier.widthIn(min = 56.dp).heightIn(min = BarSize.target).testTag(testID)
                    .pressFeedback(enabled = onReset != null, onClickLabel = words.reset) { onReset?.invoke() },
                contentAlignment = Alignment.Center,
            ) { BayText(words.value, variant = TextVariant.CALLOUT, weight = FontWeight.Medium, maxLines = 1) }
            ZoomStep("+", largerID, words.larger, onLarger)
        }
    }
}

@Composable
private fun ZoomStep(glyph: String, testID: String, label: String, onClick: (() -> Unit)?) {
    Box(
        Modifier.size(BarSize.target).alpha(if (onClick != null) 1f else 0.35f).testTag(testID)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button }
            .pressFeedback(enabled = onClick != null) { onClick?.invoke() },
        contentAlignment = Alignment.Center,
    ) { BayText(glyph, variant = TextVariant.HEADLINE) }
}

/** The font scale from which a row's value goes under its label. */
private const val STACK_SCALE = 1.5f
