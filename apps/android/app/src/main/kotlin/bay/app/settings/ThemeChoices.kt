package bay.app.settings

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.core.SettingsAction
import bay.core.SettingsOption
import bay.design.BayColors
import bay.design.BayText
import bay.design.DarkColors
import bay.design.LightColors
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback

/** Light, dark or the phone's: three small drawings of a page in Bay with its bar, one of which is chosen. */
@Composable
internal fun ThemeChoices(options: List<SettingsOption>, onChoose: (SettingsAction) -> Unit) {
    val colors = Theme.colors
    Row(Modifier.fillMaxWidth().selectableGroup().padding(Space.lg), horizontalArrangement = Arrangement.spacedBy(Space.md)) {
        options.forEach { option ->
            Column(
                Modifier.weight(1f).testTag(option.testId)
                    .clearAndSetSemantics { contentDescription = option.label; role = Role.RadioButton; selected = option.selected }
                    .pressFeedback { onChoose(option.action) },
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(Space.sm),
            ) {
                val shape = RoundedCornerShape(Radius.control)
                Canvas(
                    Modifier.fillMaxWidth().aspectRatio(0.62f).clip(shape)
                        .border(if (option.selected) 2.dp else 1.dp, if (option.selected) colors.accent else colors.border, shape),
                ) {
                    when (option.id) {
                        "light" -> browser(LightColors)
                        "dark" -> browser(DarkColors)
                        // The phone's own is either: half of each, parted from corner to corner.
                        else -> {
                            browser(LightColors)
                            val half = Path().apply { moveTo(size.width, 0f); lineTo(size.width, size.height); lineTo(0f, size.height); close() }
                            clipPath(half) { browser(DarkColors) }
                        }
                    }
                }
                BayText(
                    option.label, variant = TextVariant.SUBHEAD, weight = if (option.selected) FontWeight.SemiBold else null,
                    tone = if (option.selected) TextTone.ACCENT else TextTone.DEFAULT, textAlign = TextAlign.Center,
                )
            }
        }
    }
}

/** A page with a picture and a few lines over Bay's bar: the tabs, the address and a new tab. */
private fun DrawScope.browser(colors: BayColors) {
    val unit = size.width / 20
    fun bar(x: Float, y: Float, width: Float, height: Float, round: Float, color: Color) =
        drawRoundRect(color, Offset(x * unit, y * unit), Size(width * unit, height * unit), CornerRadius(round * unit))
    drawRect(colors.background)
    bar(2f, 4f, 16f, 7f, 1.5f, colors.surfaceSecondary)
    bar(2f, 13f, 12f, 1.4f, 0.7f, colors.foreground.copy(alpha = 0.75f))
    bar(2f, 15.8f, 16f, 1f, 0.5f, colors.muted.copy(alpha = 0.5f))
    bar(2f, 17.8f, 14f, 1f, 0.5f, colors.muted.copy(alpha = 0.5f))
    // The bar stands on the foot of the page, whatever the drawing's height.
    val top = size.height / unit - 6.4f
    bar(1.2f, top, 17.6f, 5f, 2.5f, colors.border)
    bar(1.35f, top + 0.15f, 17.3f, 4.7f, 2.35f, colors.surface)
    bar(2.6f, top + 1.6f, 1.8f, 1.8f, 0.5f, colors.foreground)
    bar(5.6f, top + 0.8f, 8.8f, 3.4f, 1.7f, colors.surfaceSecondary)
    bar(6.8f, top + 2.1f, 5f, 0.8f, 0.4f, colors.muted)
    bar(15.6f, top + 2.2f, 1.9f, 0.6f, 0.3f, colors.foreground)
    bar(16.25f, top + 1.55f, 0.6f, 1.9f, 0.3f, colors.foreground)
}
