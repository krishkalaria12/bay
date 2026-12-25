package bay.app.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.browser.IconButton
import bay.core.IndexRow
import bay.core.RowKind
import bay.core.SettingsResultGroup
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.IconSize
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.pressFeedback
import bay.design.style

/** The search over Settings, where the browser's bar is. */
@Composable
internal fun SettingsSearchField(settings: SettingsModel, modifier: Modifier = Modifier) {
    val colors = Theme.colors
    val strings = settings.strings
    val focus = LocalFocusManager.current
    val placeholder = strings.t("settings.search.placeholder")
    Row(
        modifier.widthIn(max = BarSize.maxWidth).fillMaxWidth().heightIn(min = BarSize.height)
            .elevated(Elevation.floating, CircleShape).background(colors.surface, CircleShape).border(0.5.dp, colors.hairline, CircleShape)
            .padding(start = Space.lg, end = BarSize.padding),
        horizontalArrangement = Arrangement.spacedBy(Space.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.SEARCH, size = IconSize.row, color = colors.muted)
        BasicTextField(
            settings.query, { settings.query = it },
            Modifier.weight(1f).testTag("settings-search-field").semantics { contentDescription = placeholder },
            singleLine = true,
            textStyle = TextVariant.BODY.style(color = colors.foreground),
            cursorBrush = SolidColor(colors.accent),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { focus.clearFocus() }),
            decorationBox = { inner ->
                Box(Modifier.heightIn(min = BarSize.target), contentAlignment = Alignment.CenterStart) {
                    if (settings.query.isEmpty()) BayText(placeholder, tone = TextTone.MUTED, maxLines = 1)
                    inner()
                }
            },
        )
        if (settings.query.isNotEmpty()) IconButton("settings-search-clear", strings.t("settings.search.clear"), BayIcon.CLOSE) { settings.query = "" }
    }
}

/**
 * The rows a search found, as their pages have them, under the way to each page. [index] gives a page's own row the tile
 * it has on the index.
 */
@Composable
internal fun SettingsResults(settings: SettingsModel, groups: List<SettingsResultGroup>, index: List<IndexRow>) {
    val strings = settings.strings
    val focus = LocalFocusManager.current
    if (groups.isEmpty()) {
        BayText(
            strings.t("settings.search.empty"),
            Modifier.fillMaxWidth().padding(vertical = Space.xxl).testTag("settings-search-empty").semantics { liveRegion = LiveRegionMode.Polite },
            tone = TextTone.MUTED, textAlign = TextAlign.Center,
        )
        return
    }
    Column(Modifier.testTag("settings-search-results"), verticalArrangement = Arrangement.spacedBy(Space.section)) {
        groups.forEach { group ->
            Column {
                ResultPath(group) {
                    focus.clearFocus()
                    settings.stack.show(group.pages)
                }
                SettingsGroup(tiles = group.results.map { found ->
                    { at, count ->
                        TileBox(at, count) {
                            val page = index.firstOrNull { "settings-page-${it.id}" == found.row.testId }
                            SettingsRowView(found.row, found = found.option, leading = page?.let { { PageTile(it.tile) } }) {
                                // More switches may be wanted of the same search.
                                if (found.row.kind !is RowKind.Toggle) focus.clearFocus()
                                settings.open(group, found)
                            }
                        }
                    }
                })
            }
        }
    }
}

/** Where the rows under it are, which a tap opens. The index's own pages and another device's tabs lead nowhere else. */
@Composable
private fun ResultPath(group: SettingsResultGroup, onOpen: () -> Unit) {
    val opens = group.pages.isNotEmpty()
    Row(
        Modifier.fillMaxWidth().heightIn(min = BarSize.target).testTag("settings-path-${group.id}")
            .semantics(mergeDescendants = true) { heading(); if (opens) role = Role.Button }
            .then(if (opens) Modifier.pressFeedback(onClick = onOpen) else Modifier)
            .padding(horizontal = Space.lg),
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayText(group.title, Modifier.weight(1f, fill = false), variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, tone = TextTone.MUTED)
        if (opens) BayIconView(BayIcon.CHEVRON, size = IconSize.inline, color = Theme.colors.muted)
    }
}
