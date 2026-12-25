package bay.app.browser

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import bay.app.AppModel
import bay.app.Strings
import bay.core.Action
import bay.core.BrowserAction
import bay.core.PageOffer
import bay.core.PreferencesUpdate
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.PanelSheet
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme

/** How much of the screen Customize covers, so the page it changes stays in sight above it. */
internal const val CUSTOMIZE_SHARE = 0.48f

/** How many pages Add offers. */
private const val OFFERED = 12u

/** What the start page shows: a switch for each of its parts, on a sheet that leaves the page in sight above it. */
@Composable
internal fun StartCustomize(browser: BrowserModel, strings: Strings, visible: Boolean) {
    val app = browser.app
    val title = strings.t("start.customize")
    val view = LocalView.current
    PanelSheet(visible, title, "start-customize-sheet", strings.sheetWords(title), { browser.panel = null }, rest = CUSTOMIZE_SHARE) {
        RowGroup {
            StartPart.entries.forEach { part ->
                val parts = app.preferences.startPage
                ActionRow(strings.t(part.label), "start-show-${part.id}", icon = part.icon, toggle = part.shown(parts)) {
                    Haptics.tick(view)
                    app.dispatch(Action.Preferences(PreferencesUpdate(startPage = part.switched(parts))))
                }
            }
        }
    }
}

private val StartPart.icon get() = when (this) {
    StartPart.ESSENTIALS -> BayIcon.PIN
    StartPart.RECENT -> BayIcon.HISTORY
    StartPart.BOOKMARKS -> BayIcon.BOOKMARK
    StartPart.DEVICES -> BayIcon.LAPTOP
}

private val StartPart.label get() = when (this) {
    StartPart.ESSENTIALS -> "settings.start.essentials"
    StartPart.RECENT -> "settings.start.recent"
    StartPart.BOOKMARKS -> "bookmarks.title"
    StartPart.DEVICES -> "settings.start.devices"
}

/** Adds an Essential: an address typed, or a page open in a tab or visited often. */
@Composable
internal fun StartAdd(browser: BrowserModel, strings: Strings, visible: Boolean) {
    val app = browser.app
    var text by remember { mutableStateOf("") }
    LaunchedEffect(visible) { if (visible) text = "" }
    val typed = text.trim()
    val space = app.activeSpaceId
    val address = remember(typed, app.pins) { app.store.essentialAddress(space, typed, browser.engine) }
    val offers = remember(typed, app.pins, visible) { if (visible) app.store.essentialOffers(space, typed, OFFERED) else emptyList() }
    val add = { url: String, name: String ->
        browser.panel = null
        browser.addEssential(url, name)
    }
    val title = strings.t("start.addTitle")
    PanelSheet(visible, title, "start-add-sheet", strings.sheetWords(title), { browser.panel = null }) {
        Column(Modifier.padding(bottom = Space.md)) {
            Field(
                text, { text = it }, strings.t("start.addField"), "start-add-field", address = true,
                leading = { BayIconView(BayIcon.SEARCH, size = IconSize.row, color = Theme.colors.muted) },
                onDone = {
                    if (address != null) add(address, "") else if (typed.isNotEmpty()) offers.firstOrNull()?.let { add(it.url, it.title) }
                },
            )
        }
        if (address == null && offers.isEmpty()) {
            BayText(strings.t("start.addNothing"), Modifier.fillMaxWidth().padding(Space.lg).testTag("start-add-nothing"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
        } else {
            RowGroup {
                if (address != null) OfferRow(browser, strings, PageOffer(address, siteName(address)), "start-add-address") { add(address, "") }
                offers.forEachIndexed { index, page -> OfferRow(browser, strings, page, "start-add-$index") { add(page.url, page.title) } }
            }
        }
    }
}

@Composable
private fun OfferRow(browser: BrowserModel, strings: Strings, page: PageOffer, testID: String, onAdd: () -> Unit) {
    val spoken = strings.t("start.addSite", mapOf("name" to page.title))
    Column(Modifier.semantics(mergeDescendants = true) { contentDescription = spoken }) {
        ActionRow(page.title, testID, detail = siteName(page.url), leading = { SiteIcon(browser.app, page.url) }, onClick = onAdd)
    }
}

/** Puts a page on the start page, with a message to take it off again. */
internal fun BrowserModel.addEssential(url: String, title: String) {
    val edit = app.addEssential(url, title) ?: return
    app.telemetry.browserAction(BrowserAction.ESSENTIAL_ADDED, AppModel.now())
    showToast(strings.t("toast.pinned"), strings.t("toast.undo")) { app.undoTabEdit(edit) }
}
