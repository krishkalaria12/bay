package bay.app.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import bay.app.R
import bay.app.Strings
import bay.app.browser.sheetWords
import bay.core.ChoicePreview
import bay.core.CustomChoice
import bay.core.RowKind
import bay.core.SettingsAction
import bay.core.SettingsOption
import bay.core.SettingsRow
import bay.core.customEngineAction
import bay.core.settingsPage
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.Inter
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.Radius
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.ZoomRow
import bay.design.ZoomWords
import bay.design.style

/** The sheet a row opens: its options, or the things to do with it. It keeps its last row while it slides away. */
@Composable
internal fun RowSheet(settings: SettingsModel) {
    val open = settings.sheet
    val wanted = open?.let { sheet -> settingsPage(sheet.page, settings.context).sections.firstNotNullOfOrNull { section -> section.rows.firstOrNull { it.id == sheet.row } } }
    val kept = remember { arrayOfNulls<SettingsRow>(1) }
    if (wanted != null) kept[0] = wanted
    val row = wanted ?: kept[0] ?: return
    val close = { settings.sheet = null }
    val strings = settings.strings
    PanelSheet(wanted != null, row.label, "${row.testId}-sheet", strings.sheetWords(row.label), onClose = close, key = row.id) {
        when (val kind = row.kind) {
            is RowKind.Choices -> when (kind.preview) {
                ChoicePreview.ZOOM -> ZoomChoice(kind.options, row.label, kind.note.orEmpty(), strings) { settings.perform(it, row.id) }
                // It stays open: one font after the other can be tried.
                ChoicePreview.FONT -> FontChoices(kind.options) { settings.perform(it, row.id) }
                else -> Options(kind.options) {
                    close()
                    settings.perform(it, row.id)
                }
            }
            is RowKind.Sheet -> RowGroup {
                row.detail?.let { BayText(it, Modifier.padding(horizontal = Space.lg, vertical = Space.sm), tone = TextTone.MUTED) }
                kind.actions.forEach { action ->
                    ActionRow(
                        action.label, action.testId, icon = BayIcon.named(action.icon), detail = action.detail, detailLines = Int.MAX_VALUE, destructive = action.danger,
                    ) { settings.choose(action, row.id) }
                }
            }
            else -> {}
        }
        (row.kind as? RowKind.Choices)?.let { kind ->
            kind.custom?.let { custom ->
                CustomChoiceField(custom) {
                    close()
                    settings.perform(it, row.id)
                }
            }
            kind.note?.takeIf { kind.preview != ChoicePreview.ZOOM }?.let { Box(Modifier.padding(top = Space.md)) { SmallPrint(it) } }
        }
    }
}

@Composable
private fun Options(options: List<SettingsOption>, choose: (SettingsAction) -> Unit) {
    RowGroup { options.forEach { ActionRow(it.label, it.testId, detail = it.detail, selected = it.selected) { choose(it.action) } } }
}

/** The fonts for websites, each with two letters of its own. */
@Composable
private fun FontChoices(options: List<SettingsOption>, choose: (SettingsAction) -> Unit) {
    val colors = Theme.colors
    RowGroup {
        options.forEach { option ->
            val sample: @Composable () -> Unit = {
                Box(Modifier.widthIn(min = 34.dp).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                    // Original is each site's own, so it has no letters to show.
                    fontSample(option.id)?.let { BasicText("Aa", style = TextVariant.TITLE.style(FontWeight.Normal, colors.foreground).copy(fontFamily = it)) }
                }
            }
            ActionRow(option.label, option.testId, detail = option.detail, selected = option.selected, leading = sample) { choose(option.action) }
        }
    }
}

/** A website font as the app can draw it: the bundled files are for pages, so these hold only the letters of the sample. */
private fun fontSample(id: String): FontFamily? = when (id) {
    "system" -> FontFamily.Default
    "inter" -> Inter
    "literata" -> FontFamily(Font(R.font.sample_literata))
    "nunito" -> FontFamily(Font(R.font.sample_nunito))
    "charis" -> FontFamily(Font(R.font.sample_charis))
    "lora" -> FontFamily(Font(R.font.sample_lora))
    else -> null
}

/** The page zoom: what it changes ([note]), written as big as a page would be, over Bay's zoom control. */
@Composable
private fun ZoomChoice(options: List<SettingsOption>, label: String, note: String, strings: Strings, choose: (SettingsAction) -> Unit) {
    val at = options.indexOfFirst { it.selected }
    val zoom = options.getOrNull(at)?.id?.toIntOrNull() ?: 100
    val scale = zoom / 100f
    val colors = Theme.colors
    Column(
        Modifier.fillMaxWidth().background(colors.surfaceSecondary, RoundedCornerShape(Radius.card)).padding(Space.lg).testTag("text-size-preview"),
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        BayText("example.com", variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
        BasicText(strings.t("settings.zoom.previewTitle"), style = TextVariant.TITLE.style(FontWeight.SemiBold, colors.foreground).copy(fontSize = (20 * scale).sp, lineHeight = (26 * scale).sp))
        BasicText(note, style = TextVariant.BODY.style(color = colors.foreground).copy(fontSize = (16 * scale).sp, lineHeight = (23 * scale).sp))
    }
    val usual = options.firstOrNull { it.id == "100" }
    fun step(by: Int): (() -> Unit)? = options.getOrNull(at + by)?.takeIf { at >= 0 }?.let { { choose(it.action) } }
    ZoomRow(
        ZoomWords(label, strings.percent(zoom), strings.t("settings.zoom.out"), strings.t("settings.zoom.in"), strings.t("settings.zoom.reset")),
        "text-size-value", "text-size-smaller", "text-size-larger",
        onSmaller = step(-1), onLarger = step(1), onReset = usual?.takeIf { zoom != 100 }?.let { { choose(it.action) } },
    )
}

/** The option the user types: a field, what it has to hold, and the button that uses it. */
@Composable
private fun CustomChoiceField(custom: CustomChoice, choose: (SettingsAction) -> Unit) {
    val colors = Theme.colors
    var text by rememberSaveable { mutableStateOf(custom.text) }
    val action = customEngineAction(text)
    val use = { action?.let(choose) ?: Unit }
    RowGroup(custom.label) {
        Column(Modifier.padding(horizontal = Space.lg), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            BayText(custom.detail, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
            BasicTextField(
                text, { text = it },
                Modifier.fillMaxWidth().background(colors.fill, RoundedCornerShape(Radius.control)).heightIn(min = 48.dp).padding(horizontal = Space.md, vertical = Space.md)
                    .testTag(custom.testId).semantics { contentDescription = custom.label },
                singleLine = true,
                textStyle = TextVariant.BODY.style(color = colors.foreground),
                cursorBrush = SolidColor(colors.accent),
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { use() }),
            )
            BayText(custom.note, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            PillButton(custom.action, Modifier.testTag("${custom.testId}-use").heightIn(min = 48.dp), enabled = action != null, onClick = use)
        }
    }
}
