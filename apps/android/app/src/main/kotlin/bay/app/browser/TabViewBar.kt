package bay.app.browser

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.RowScope
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback

/**
 * One of the bar's round buttons. `bare`, it stands on the bar's own capsule; else it has a surface of its own, as the
 * tab view's have, filled in while it's `on`. `hold` is what holding it does, and `actions` the same for a screen reader.
 */
@Composable
internal fun BarButton(
    id: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, bare: Boolean = false, on: Boolean = false,
    hold: Modifier = Modifier, actions: () -> List<CustomAccessibilityAction> = { emptyList() }, content: @Composable () -> Unit,
) {
    val colors = Theme.colors
    val button = modifier
        .testTag(id)
        .pressFeedback(onClick = onClick).then(hold)
        // The label says what the button does; the icon or text inside it isn't read again.
        .clearAndSetSemantics { contentDescription = label; role = Role.Button; if (on) selected = true; customActions = actions() }
        .size(if (bare) BarSize.button else BarSize.height)
    Box(
        if (bare) button else button.clip(CircleShape).background(if (on) colors.foreground else colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape),
        contentAlignment = Alignment.Center,
    ) { content() }
}

/**
 * The tab view's bar: Private, the spaces and a new tab, or what to do with the picked cards. In Private the way back
 * has the spaces' place. It has the page bar's own place, so a new tab is always under the same spot.
 */
@Composable
internal fun TabViewBar(browser: BrowserModel, strings: Strings) {
    val activity = LocalActivity.current
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Space.md), verticalAlignment = Alignment.CenterVertically) {
        if (browser.organizer.selecting) {
            PickedBar(browser, strings)
            return@Row
        }
        val open = browser.privateCount
        val label = when (open) {
            0 -> strings.t("private.tabs")
            1 -> strings.t("private.one")
            else -> strings.t("private.count", mapOf("count" to "$open"))
        }
        BarButton("bar-private", label, {
            browser.togglePrivate()
            if (browser.tabChoicesLocked) activity?.let(browser::unlock)
        }, on = browser.inPrivate) { Glasses(browser) }
        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            if (browser.inPrivate) BackToSpace(browser, strings) else SpacesRow(browser, strings)
        }
        // A locked Private is opened first, or a tab made in it would hide behind the lock.
        BarButton(
            "bar-new-tab", strings.t(if (browser.inPrivate) "bar.newPrivateTab" else "bar.newTab"),
            { if (browser.tabChoicesLocked) activity?.let(browser::unlock) else browser.searchNewTab() },
        ) { BayIconView(BayIcon.ADD, size = IconSize.control) }
    }
}

/** Out of picking, and on to what can be done with the cards picked: in Private they can only be closed. */
@Composable
private fun RowScope.PickedBar(browser: BrowserModel, strings: Strings) {
    val organizer = browser.organizer
    val ids = organizer.selection
    val picked = strings.t("tabGroup.selected", mapOf("count" to "${ids.size}"))
    val action = strings.t(if (browser.inPrivate) "tabSheet.close" else "tabGroup.menu")
    BarButton("tab-select-cancel", strings.t("tabs.cancel"), organizer::cancel) { BayIconView(BayIcon.CLOSE, size = IconSize.control) }
    Row(
        Modifier.weight(1f).height(BarSize.height).testTag(if (browser.inPrivate) "tab-selection-close" else "tab-select-actions")
            .background(Theme.colors.flatSurface, CircleShape)
            .pressFeedback(enabled = ids.isNotEmpty()) { if (browser.inPrivate) browser.closePrivateCards(ids) else organizer.commands(ids) }
            .clearAndSetSemantics {
                role = Role.Button
                contentDescription = "$action, $picked"
                if (ids.isEmpty()) disabled()
            },
        horizontalArrangement = Arrangement.spacedBy(Space.sm, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayText(if (browser.inPrivate) "$action · $picked" else picked, variant = TextVariant.CALLOUT, maxLines = 1)
        if (!browser.inPrivate) BayIconView(BayIcon.MORE, size = IconSize.small, color = Theme.colors.muted)
    }
}

/** The way out of Private in words, beside the glasses that lead out of it too. */
@Composable
private fun BackToSpace(browser: BrowserModel, strings: Strings) {
    val space = browser.activeSpace ?: return
    val name = spaceName(space, strings)
    Row(
        Modifier.height(BarSize.height).testTag("private-back").pressFeedback(onClick = browser::leavePrivate)
            .background(Theme.colors.flatSurface, CircleShape).padding(horizontal = Space.lg),
        horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically,
    ) {
        SpaceGlyph(space, name, IconSize.control)
        BayText(strings.t("private.back", mapOf("space" to name)), variant = TextVariant.CALLOUT, maxLines = 1)
    }
}
