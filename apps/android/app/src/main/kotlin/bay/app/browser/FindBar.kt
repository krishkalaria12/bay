package bay.app.browser

import androidx.compose.foundation.border
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.baySurface
import bay.design.elevated
import bay.design.pressFeedback
import bay.design.style
import bay.engine.FindDirection

/** Find on page: in the bar's place and shape, resting on the keyboard. */
@Composable
fun FindBar(browser: BrowserModel, strings: Strings, modifier: Modifier = Modifier) {
    val find = browser.find ?: FindState()
    val colors = Theme.colors
    val matches = (find.count ?: 0) > 0
    val status = when {
        find.query.isEmpty() || find.count == null -> ""
        find.count == 0 -> strings.t("find.noMatches")
        else -> strings.t("find.matchCount", mapOf("index" to "${find.index?.plus(1) ?: 0}", "count" to "${find.count}"))
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    // Going from match to match is for reading, so the keyboard goes with the first step.
    fun step(direction: FindDirection) {
        keyboard?.hide()
        browser.findStep(direction)
    }
    Row(
        modifier.imePadding().fillMaxWidth().height(BarSize.height).elevated(Elevation.floating, CircleShape)
            .background(colors.surface, CircleShape).border(0.5.dp, colors.hairline, CircleShape).padding(BarSize.padding).testTag("find-bar"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).height(BarSize.button).background(colors.fill, CircleShape).padding(end = Space.md),
            horizontalArrangement = Arrangement.spacedBy(Space.xs),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FindOptions(browser, find, strings)
            BasicTextField(
                find.query,
                browser::findChanged,
                Modifier.weight(1f).focusRequester(focus).testTag("find-input").semantics { contentDescription = strings.t("find.placeholder") },
                singleLine = true,
                textStyle = TextVariant.BODY.style(color = colors.foreground),
                cursorBrush = SolidColor(colors.accent),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { step(FindDirection.NEXT) }),
                decorationBox = { inner ->
                    Box {
                        if (find.query.isEmpty()) BayText(strings.t("find.placeholder"), tone = TextTone.MUTED, maxLines = 1)
                        inner()
                    }
                },
            )
            // TalkBack reads each new count as it changes.
            BayText(status, Modifier.testTag("find-count").semantics { liveRegion = LiveRegionMode.Polite }, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 1)
        }
        FindButton("find-previous", BayIcon.UP, strings.t("find.previous"), matches) { step(FindDirection.PREVIOUS) }
        FindButton("find-next", BayIcon.DOWN, strings.t("find.next"), matches) { step(FindDirection.NEXT) }
        FindButton("find-done", BayIcon.CLOSE, strings.t("find.done"), true, browser::endFind)
    }
}

@Composable
private fun FindOptions(browser: BrowserModel, find: FindState, strings: Strings) {
    var open by remember { mutableStateOf(false) }
    val active = find.matchCase || find.wholeWords
    Box {
        Box(
            Modifier.size(BarSize.button).testTag("find-options")
                .semantics { contentDescription = strings.t("find.options"); selected = active }
                .pressFeedback { open = true },
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.TUNE, size = 22.dp, color = if (active) Theme.colors.accent else Theme.colors.muted) }
        if (open) {
            val outline = rememberPageOutline(browser, true)
            var sections by remember { mutableStateOf(false) }
            val height = if (sections) 300.dp else if (outline != null) 160.dp else 112.dp
            val lift = with(androidx.compose.ui.platform.LocalDensity.current) { height.roundToPx() }
            androidx.compose.ui.window.Popup(
                alignment = Alignment.TopStart,
                offset = androidx.compose.ui.unit.IntOffset(0, -lift),
                onDismissRequest = { open = false },
                properties = androidx.compose.ui.window.PopupProperties(focusable = true),
            ) {
                Column(Modifier.width(if (sections) 300.dp else 220.dp).heightIn(max = 300.dp).baySurface(Radius.card)
                    .verticalScroll(rememberScrollState()).padding(vertical = Space.xs)) {
                    if (sections && outline != null) {
                        HeadingRows(browser, outline)
                        return@Column
                    }
                    FindOption("find-match-case", strings.t("find.matchCase"), find.matchCase) {
                        open = false
                        browser.findOptions(!find.matchCase, find.wholeWords)
                    }
                    FindOption("find-whole-words", strings.t("find.wholeWords"), find.wholeWords) {
                        open = false
                        browser.findOptions(find.matchCase, !find.wholeWords)
                    }
                    if (outline != null) {
                        FindOption("find-outline", strings.t("pageMenu.outline"), false) { sections = true }
                    }
                }
            }
        }
    }
}

@Composable
private fun FindOption(id: String, label: String, checked: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag(id)
            .semantics(mergeDescendants = true) { selected = checked }
            .pressFeedback(onClick = onClick).padding(horizontal = Space.lg),
        horizontalArrangement = Arrangement.spacedBy(Space.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayText(label, Modifier.weight(1f))
        if (checked) BayIconView(BayIcon.CHECK, size = IconSize.small, color = Theme.colors.accent)
    }
}

@Composable
private fun FindButton(id: String, icon: BayIcon, label: String, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.size(BarSize.button).alpha(if (enabled) 1f else 0.35f).testTag(id)
            .semantics { contentDescription = label }
            .pressFeedback(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = 22.dp) }
}
