package bay.app.settings

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.R
import bay.core.RowKind
import bay.core.RowStatus
import bay.core.SettingsRow
import bay.core.SettingsTile
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Motion
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme

/** A tile's corners where it meets the next one of its group. */
private val INNER = 6.dp

/** The least height of a row in Settings. */
private val ROW = 56.dp

/** How strongly the colour of a row that was looked for shows. */
private const val LIT = 0.18f

/** A tile's shape by its place in a group: round where the group ends, nearly square where the next tile begins. */
internal fun tileShape(index: Int, count: Int): RoundedCornerShape {
    val top = if (index == 0) Radius.card else INNER
    val foot = if (index == count - 1) Radius.card else INNER
    return RoundedCornerShape(topStart = top, topEnd = top, bottomEnd = foot, bottomStart = foot)
}

/** One tile of a group. [lit] tints it for a moment, [chosen] for as long as it's the one showing beside the index. */
@Composable
internal fun TileBox(index: Int, count: Int, modifier: Modifier = Modifier, lit: Boolean = false, chosen: Boolean = false, content: @Composable () -> Unit) {
    val colors = Theme.colors
    val light by animateColorAsState(colors.accent.copy(alpha = if (lit || chosen) LIT else 0f), Motion.tint(), label = "lit")
    Box(
        modifier.fillMaxWidth().clip(tileShape(index, count)).background(colors.surface).background(light).heightIn(min = ROW),
        contentAlignment = Alignment.CenterStart,
        propagateMinConstraints = true,
    ) { content() }
}

/** A group of tiles: its name over them, what they mean in small print under them. */
@Composable
internal fun SettingsGroup(title: String? = null, footer: String? = null, footerID: String? = null, modifier: Modifier = Modifier, tiles: List<@Composable (index: Int, count: Int) -> Unit>) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        title?.let { GroupTitle(it) }
        if (tiles.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(Space.xxs)) {
                tiles.forEachIndexed { index, tile -> tile(index, tiles.size) }
            }
        }
        footer?.let { SmallPrint(it, footerID) }
    }
}

@Composable
internal fun GroupTitle(text: String, modifier: Modifier = Modifier) {
    BayText(text, modifier.padding(horizontal = Space.lg).semantics { heading() }, variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, tone = TextTone.MUTED)
}

@Composable
internal fun SmallPrint(text: String, testID: String? = null, tone: TextTone = TextTone.MUTED) {
    BayText(text, Modifier.padding(horizontal = Space.lg).then(if (testID == null) Modifier else Modifier.testTag(testID)), variant = TextVariant.FOOTNOTE, tone = tone)
}

/**
 * A row of Settings: its icon, name and value, and at its end what a tap does. How the row's own work goes shows there
 * too. [found] is what a search found inside it.
 */
@Composable
internal fun SettingsRowView(row: SettingsRow, found: String? = null, leading: (@Composable () -> Unit)? = null, onTap: () -> Unit) {
    val kind = row.kind
    val view = LocalView.current
    val busy = row.status == RowStatus.BUSY
    Announce(row)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).heightIn(min = ROW), propagateMinConstraints = true) {
            ActionRow(
                row.label,
                row.testId,
                icon = BayIcon.named(row.icon),
                leading = leading ?: if (row.icon == MARK) ({ BayMark(IconSize.control) }) else null,
                detail = found ?: row.detail,
                detailLines = Int.MAX_VALUE,
                value = row.value,
                chevron = kind is RowKind.Page,
                choice = kind is RowKind.Choices,
                toggle = (kind as? RowKind.Toggle)?.on,
                destructive = row.danger,
                enabled = !row.disabled,
            ) {
                if (kind is RowKind.Toggle) Haptics.tick(view)
                onTap()
            }
        }
        AnimatedContent(
            row.status.takeIf { busy || it == RowStatus.DONE },
            transitionSpec = { fadeIn(Motion.tint()) togetherWith fadeOut(Motion.tint()) },
            label = "row-status",
        ) { status ->
            if (status != null) {
                Box(Modifier.padding(end = Space.lg).testTag("${row.testId}-status").clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                    if (status == RowStatus.BUSY) Spinner() else BayIconView(BayIcon.TICK, size = IconSize.control, color = Theme.colors.success)
                }
            }
        }
    }
}

/** Says aloud, and in the hand, that the row's work ended. */
@Composable
private fun Announce(row: SettingsRow) {
    val view = LocalView.current
    var before by remember { mutableStateOf(row.status) }
    LaunchedEffect(row.status) {
        if (row.status != before) {
            if (row.status == RowStatus.DONE) Haptics.done(view)
            if (row.status == RowStatus.FAILED) Haptics.reject(view)
            if (row.status != null) view.announceForAccessibility(row.detail?.takeIf { row.status != RowStatus.BUSY } ?: row.label)
        }
        before = row.status
    }
}

/** A quarter of a ring going round. */
@Composable
private fun Spinner() {
    val colors = Theme.colors
    val turn by rememberInfiniteTransition(label = "busy").animateFloat(0f, 360f, infiniteRepeatable(tween(900, easing = LinearEasing)), label = "turn")
    Canvas(Modifier.size(IconSize.row)) {
        val line = Stroke(2.dp.toPx(), cap = StrokeCap.Round)
        drawArc(colors.fill, 0f, 360f, useCenter = false, style = line)
        drawArc(colors.muted, turn - 90f, 90f, useCenter = false, style = line)
    }
}

/** The core's name for Bay's own icon among the glyphs. */
private const val MARK = "mark"

@Composable
private fun BayMark(size: Dp) = Image(painterResource(R.drawable.bay_mark), null, Modifier.size(size).clip(RoundedCornerShape(size * 0.26f)))

/** A page's tile on the index: a white glyph on its colour, or Bay's own mark. */
@Composable
internal fun PageTile(tile: SettingsTile, size: Dp = 30.dp) {
    if (tile.icon == MARK) return BayMark(size)
    Box(
        Modifier.size(size).background(tile.tint?.let(::hexColor) ?: Theme.colors.muted, RoundedCornerShape(size * 0.26f)).clearAndSetSemantics {},
        contentAlignment = Alignment.Center,
    ) { BayIconView(BayIcon.named(tile.icon) ?: BayIcon.SETTINGS, size = size * 0.58f, color = Color.White) }
}

/** A colour written as `#RRGGBB`. */
fun hexColor(hex: String): Color = Color(0xFF000000 or hex.removePrefix("#").toLong(16))
