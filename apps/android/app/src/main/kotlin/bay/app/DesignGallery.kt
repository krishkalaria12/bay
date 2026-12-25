package bay.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import bay.app.browser.sheetWords
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BaySheet
import bay.design.BayText
import bay.design.BayTheme
import bay.design.Choice
import bay.design.ChoiceList
import bay.design.ChoicesRow
import bay.design.Elevation
import bay.design.Haptics
import bay.design.PillButton
import bay.design.PrivateColor
import bay.design.Radius
import bay.design.RowGroup
import bay.design.RowTint
import bay.design.SectionLabel
import bay.design.SheetIconButton
import bay.design.SheetPage
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.ZoomRow
import bay.design.ZoomWords
import bay.design.elevated

/** Every shared part on one screen, in both themes at once and at the usual or double text, to look over after a change to one of them. */
@Composable
fun DesignGallery(strings: Strings, close: () -> Unit) {
    var large by remember { mutableStateOf(false) }
    // The sheet's steps; each is a page behind the last, short and long in turn.
    var depth by remember { mutableIntStateOf(0) }
    var long by remember { mutableStateOf(false) }
    var sheet by remember { mutableStateOf(false) }
    var picked by remember { mutableIntStateOf(0) }
    val open = { tall: Boolean ->
        long = tall
        depth = 0
        sheet = true
    }
    BackHandler(onBack = close)
    val density = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides if (large) Density(density.density, 2f) else density) {
        Box(Modifier.fillMaxSize().background(Theme.colors.background).testTag("design-gallery")) {
            Column(Modifier.fillMaxSize().statusBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(Space.md), horizontalArrangement = Arrangement.SpaceBetween) {
                    PillButton("Done", Modifier.testTag("gallery-done"), onClick = close)
                    PillButton(if (large) "Usual text" else "Large text", Modifier.testTag("gallery-text")) { large = !large }
                }
                Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding()) {
                    listOf(false, true).forEach { dark ->
                        BayTheme(dark) { GalleryParts(strings, open) }
                    }
                }
            }
            val title = "Level ${depth + 1}"
            BaySheet(
                sheet,
                SheetPage(title, "gallery-sheet", strings.sheetWords(title), onBack = if (depth == 0) null else ({ depth -= 1 }), level = depth) {
                    RowGroup { ActionRow("One level in", "gallery-in", icon = BayIcon.FORWARD, chevron = true) { depth += 1 } }
                    ChoiceList(
                        List(if ((depth % 2 == 0) == long) 30 else 3) { at ->
                            Choice("Choice ${at + 1}", "gallery-sheet-choice-$at", selected = at == picked) { picked = at }
                        },
                    )
                },
                onClose = { sheet = false },
            )
        }
    }
}

/** The parts themselves, once for each theme. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GalleryParts(strings: Strings, open: (Boolean) -> Unit) {
    val view = LocalView.current
    val colors = Theme.colors
    var on by remember { mutableStateOf(true) }
    var zoom by remember { mutableIntStateOf(110) }
    var choice by remember { mutableIntStateOf(1) }
    Column(Modifier.fillMaxWidth().background(colors.background).padding(Space.gutter), verticalArrangement = Arrangement.spacedBy(Space.md)) {
        RowGroup("Rows") {
            ActionRow("Opens a page", "gallery-page", icon = BayIcon.SETTINGS, detail = "With a line under it", value = "Value", chevron = true) { open(true) }
            ActionRow("Offers choices", "gallery-choices", icon = BayIcon.FONT, tint = RowTint.display, value = "Original", choice = true) { open(false) }
            ChoicesRow("Acts, and offers others", "gallery-both", BayIcon.TRANSLATE, onChoices = { open(false) }) {}
            ActionRow("Turns on and off", "gallery-switch", icon = BayIcon.SHIELD, toggle = on) { on = !on }
            ActionRow("The other way", "gallery-switch-off", toggle = !on) { on = !on }
            ActionRow("Takes something away", "gallery-danger", icon = BayIcon.DELETE, destructive = true) { Haptics.reject(view) }
            ActionRow("Not now", "gallery-disabled", icon = BayIcon.LOCK, enabled = false) {}
            ZoomRow(
                ZoomWords(
                    strings.t("site.zoom"), strings.percent(zoom), strings.t("site.zoom.out"), strings.t("site.zoom.in"),
                    strings.t("site.zoom.reset", mapOf("size" to "100")),
                ),
                "gallery-zoom-value", "gallery-zoom-smaller", "gallery-zoom-larger",
                onSmaller = { zoom -= 10 }.takeIf { zoom > 80 }, onLarger = { zoom += 10 }.takeIf { zoom < 200 }, onReset = { zoom = 100 }.takeIf { zoom != 100 },
            )
        }
        SectionLabel("Choices")
        ChoiceList(listOf("One", "Two", "Three").mapIndexed { at, name -> Choice(name, "gallery-choice-$at", selected = at == choice) { choice = at } })
        SectionLabel("Buttons")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            PillButton("Pill") {}
            PillButton("Compact", compact = true) {}
            PillButton("Clear", danger = true) {}
            PillButton("Not now", enabled = false) {}
            SheetIconButton(BayIcon.MORE, "More") {}
            SheetIconButton(BayIcon.BACK, "Back", muted = false) {}
        }
        SectionLabel("Text")
        TextVariant.entries.forEach { BayText(it.name.lowercase(), variant = it) }
        TextTone.entries.forEach { BayText(it.name.lowercase(), tone = it) }
        SectionLabel("Shadows")
        Row(Modifier.padding(bottom = Space.lg), horizontalArrangement = Arrangement.spacedBy(Space.xl)) {
            listOf("Floating" to Elevation.floating, "Lifted" to Elevation.lifted).forEach { (name, elevation) ->
                val shape = RoundedCornerShape(Radius.tile)
                Box(
                    Modifier.weight(1f).heightIn(min = 72.dp).elevated(elevation, shape).background(colors.surface, shape),
                    contentAlignment = Alignment.Center,
                ) { BayText(name, variant = TextVariant.FOOTNOTE) }
            }
        }
        SectionLabel("Private")
        Column(Modifier.fillMaxWidth().background(PrivateColor.surface, RoundedCornerShape(Radius.card)).padding(Space.md)) {
            Column(Modifier.fillMaxWidth().background(PrivateColor.fill, RoundedCornerShape(Radius.tile)).padding(Space.lg)) {
                BayText("Ink", color = PrivateColor.ink)
                BayText("Muted", color = PrivateColor.muted)
            }
        }
        SectionLabel("Icons")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.md), verticalArrangement = Arrangement.spacedBy(Space.md)) {
            BayIcon.entries.forEach { BayIconView(it) }
        }
    }
}
