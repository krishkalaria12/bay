package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserTab
import bay.core.PinKind
import bay.core.pageTitle
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText

import bay.design.IconSize
import bay.design.BaySheet
import bay.design.SheetPage
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme

import bay.design.pressFeedback

/** Where in a held tab's sheet one is: a step in from its list, or [PIN] when the sheet opened on it. */
private enum class HeldStep { PIN, PAIR, SPACE, MORE, LIFE }

/**
 * What to do with a tab whose card was held: pin, group or pair it, move it to another space, copy its link, the rest
 * under More, and Close nearest the thumb; whether it sleeps is the last line. Pinning a page from its menu opens the
 * same sheet straight on the pin.
 */
@Composable
fun PinPanel(browser: BrowserModel, strings: Strings, visible: Boolean) {
    val tab: BrowserTab = browser.pinTab ?: return
    val inTabs = remember(visible, tab.id) { browser.overlay == Overlay.TABS }
    var steps by remember(visible, tab.id) { mutableStateOf(if (inTabs) emptyList() else listOf(HeldStep.PIN)) }
    val floor = if (inTabs) 0 else 1
    val back = if (steps.size > floor) ({ steps = steps.dropLast(1) }) else null
    val level = steps.size - floor
    val close = { browser.panel = null }
    fun act(action: () -> Unit): () -> Unit = {
        close()
        action()
    }
    val page = when (steps.lastOrNull()) {
        HeldStep.PIN -> pinPage(browser, strings, tab, back, level)
        HeldStep.PAIR -> pairPage(browser, strings, tab, ::act, back, level)
        HeldStep.SPACE -> movePage(browser, strings, tab, ::act, back, level)
        HeldStep.MORE -> heldMorePage(browser, strings, tab, ::act, back, level)
        HeldStep.LIFE -> lifePage(browser, strings, tab, back, level)
        null -> heldPage(browser, strings, tab, ::act) { steps = steps + it }
    }
    BaySheet(visible, page, close)
}

@Composable
private fun heldPage(browser: BrowserModel, strings: Strings, tab: BrowserTab, act: MenuAct, open: (HeldStep) -> Unit): SheetPage {
    val app = browser.app
    val title = tab.title.ifEmpty { displayUrl(tab.url) }
    val wide = widePairs()
    return SheetPage(title, "pin-menu", strings.sheetWords(title), header = { HeldTab(browser, tab, title) }) {
        val offers = heldOffers(
            private = tab.private,
            pinned = browser.pinFor(tab) != null,
            organizable = tab.organizable,
            pairable = wide && pairChoices(tab.id, browser.organizer.eligible, app.tabPairs).any(),
            spaces = app.spaces.size,
        )
        RowGroup {
            offers.forEach { offer ->
                when (offer) {
                    HeldOffer.PIN -> ActionRow(
                        strings.t("pin.pinAs"), "tab-sheet-pin", icon = BayIcon.PIN, chevron = true,
                        value = when (browser.pinFor(tab)?.kind) {
                            null -> null
                            PinKind.ESSENTIAL -> strings.t("pin.essentialShort")
                            PinKind.ROW -> strings.t("pin.pinned")
                        },
                    ) { open(HeldStep.PIN) }
                    HeldOffer.GROUP -> ActionRow(
                        strings.t("tabGroup.group"), "tab-sheet-group", icon = BayIcon.TABS, chevron = true,
                        onClick = act { browser.organizer.present(TabTask(listOf(tab.id), TabTool.GROUP)) },
                    )
                    HeldOffer.PAIR -> ActionRow(strings.t("tabPair.create"), "tab-sheet-pair", icon = BayIcon.UNFOLD, chevron = true) { open(HeldStep.PAIR) }
                    HeldOffer.SPACE -> ActionRow(strings.t("tabSheet.moveToSpace"), "tab-sheet-space", icon = BayIcon.GLOBE, chevron = true) { open(HeldStep.SPACE) }
                    HeldOffer.COPY -> ActionRow(strings.t("pageMenu.copyLink"), "tab-sheet-copy", icon = BayIcon.LINK, onClick = act { browser.copyAddress(tab.url) })
                    HeldOffer.MORE -> ActionRow(strings.t("bar.more"), "tab-sheet-more", icon = BayIcon.MORE, chevron = true) { open(HeldStep.MORE) }
                    HeldOffer.CLOSE -> ActionRow(strings.t("pin.close"), "pin-menu-close-tab", icon = BayIcon.CLOSE, onClick = act { browser.discard(tab.id) })
                }
            }
        }
        RowGroup(modifier = Modifier.padding(top = Space.sm)) {
            ActionRow(lifeStatus(browser.lifecycle, strings, tab.id), "tab-life", icon = BayIcon.DARK, chevron = true) { open(HeldStep.LIFE) }
        }
    }
}

/** What a held tab's sheet offers, from the top. */
internal enum class HeldOffer { PIN, GROUP, PAIR, SPACE, COPY, MORE, CLOSE }

/** A pinned tab stays out of groups, a private one out of everything that would be kept. */
internal fun heldOffers(private: Boolean, pinned: Boolean, organizable: Boolean, pairable: Boolean, spaces: Int): List<HeldOffer> = buildList {
    if (!private) {
        add(HeldOffer.PIN)
        if (organizable && !pinned) add(HeldOffer.GROUP)
        if (pairable) add(HeldOffer.PAIR)
        if (spaces > 1) add(HeldOffer.SPACE)
    }
    add(HeldOffer.COPY)
    add(HeldOffer.MORE)
    add(HeldOffer.CLOSE)
}

/** The tab's site, title and address over its sheet's rows. */
@Composable
private fun RowScope.HeldTab(browser: BrowserModel, tab: BrowserTab, title: String) {
    Row(
        Modifier.weight(1f).semantics(mergeDescendants = true) { heading() },
        horizontalArrangement = Arrangement.spacedBy(Space.md), verticalAlignment = Alignment.CenterVertically,
    ) {
        SiteIcon(browser.app, tab.url, 32.dp)
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            BayText(title, variant = TextVariant.HEADLINE, weight = FontWeight.SemiBold, maxLines = 1)
            BayText(displayUrl(tab.url), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 1)
        }
    }
}

/** How the tab is pinned, with the space's folders under Pinned and a new one made there. Choices keep the sheet open. */
@Composable
private fun pinPage(browser: BrowserModel, strings: Strings, tab: BrowserTab, back: (() -> Unit)?, level: Int): SheetPage {
    val app = browser.app
    val title = strings.t("pin.pinAs")
    val pin = browser.pinFor(tab)
    var naming by remember(tab.id) { mutableStateOf(false) }
    val name = tab.title.ifEmpty { displayUrl(tab.url) }
    return SheetPage(title, "tab-pin", strings.sheetWords(title), back, level, header = { HeldTab(browser, tab, name) }) {
        Column(verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            PinKindPicker(strings, pin?.kind) { kind -> browser.setPin(tab, kind, if (kind == PinKind.ROW) pin?.folderId else null) }
            if (pin?.kind == PinKind.ROW) {
                BayText(strings.t("pin.folder"), Modifier.padding(top = Space.sm), variant = TextVariant.FOOTNOTE, weight = FontWeight.Medium, tone = TextTone.MUTED)
                if (naming) {
                    // A folder named here takes the tab straight in.
                    FolderNameField("", strings.t("tabs.folderName")) { folder ->
                        naming = false
                        if (folder != null) browser.setPin(tab, PinKind.ROW, browser.newFolder(folder))
                    }
                } else {
                    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically) {
                        FolderChip(strings.t("pin.noFolder"), null, pin.folderId == null, "pin-menu-folder-none") { browser.setPin(tab, PinKind.ROW, null) }
                        app.folders.forEach { folder ->
                            FolderChip(folder.name, BayIcon.FOLDER, pin.folderId == folder.id, "pin-menu-folder-${folder.id}") { browser.setPin(tab, PinKind.ROW, folder.id) }
                        }
                        Box(
                            Modifier.size(TOUCH).testTag("pin-menu-new-folder").background(Theme.colors.fill, CircleShape)
                                .pressFeedback { naming = true }
                                .clearAndSetSemantics { contentDescription = strings.t("tabs.newFolder"); role = Role.Button },
                            contentAlignment = Alignment.Center,
                        ) { BayIconView(BayIcon.ADD, size = IconSize.small, color = Theme.colors.muted) }
                    }
                }
            }
            browser.toast?.takeIf { it.editor == Panel.PIN }?.let { Toast(it, browser::dismissToast) }
        }
    }
}

/** The tabs it can stand beside, on a screen wide enough for two. */
@Composable
private fun pairPage(browser: BrowserModel, strings: Strings, tab: BrowserTab, act: MenuAct, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("tabPair.create")
    return SheetPage(title, "tab-pair", strings.sheetWords(title), back, level) {
        RowGroup {
            pairChoices(tab.id, browser.organizer.eligible, browser.app.tabPairs).forEach { other ->
                ActionRow(
                    pageTitle(other.title, other.url), "tab-pair-with-${other.id}", detail = displayUrl(other.url),
                    leading = { SiteIcon(browser.app, other.url, 22.dp) }, onClick = act { browser.pairTabs(tab.id, other.id) },
                )
            }
        }
    }
}

@Composable
private fun movePage(browser: BrowserModel, strings: Strings, tab: BrowserTab, act: MenuAct, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("tabSheet.moveToSpace")
    return SheetPage(title, "tab-move", strings.sheetWords(title), back, level) {
        RowGroup {
            browser.app.spaces.filter { it.id != tab.spaceId }.forEach { space ->
                val name = spaceName(space, strings)
                ActionRow(name, "tab-move-${space.id}", leading = { SpaceGlyph(space, name, 24.dp) }, onClick = act { browser.moveTab(tab, space.id) })
            }
        }
    }
}

/** What's done to a tab less often: sent, copied, or put elsewhere among the others by hand. */
@Composable
private fun heldMorePage(browser: BrowserModel, strings: Strings, tab: BrowserTab, act: MenuAct, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("bar.more")
    return SheetPage(title, "tab-more", strings.sheetWords(title), back, level) {
        val tabs = browser.switcherTabs
        val index = tabs.indexOfFirst { it.id == tab.id }
        RowGroup {
            ActionRow(strings.t("pageMenu.share"), "tab-sheet-share", icon = BayIcon.SHARE, onClick = act { browser.share(tab.url) })
            ActionRow(strings.t("tabSheet.duplicate"), "tab-sheet-duplicate", icon = BayIcon.COPY, onClick = act { browser.duplicate(tab) })
            if (!tab.private && tab.organizable && browser.pinFor(tab) == null) {
                ActionRow(strings.t("tabGroup.select"), "tab-sheet-select", icon = BayIcon.CHECK, onClick = act { browser.organizer.begin(listOf(tab.id)) })
            }
            if (!tab.private && tabs.size > 1 && index >= 0) {
                ActionRow(strings.t("pin.earlier"), "tab-earlier", icon = BayIcon.BACK, enabled = index > 0, onClick = act { browser.reorderTab(tab.id, tabs[index - 1].id, after = false) })
                ActionRow(strings.t("pin.later"), "tab-later", icon = BayIcon.FORWARD, enabled = index < tabs.lastIndex, onClick = act { browser.reorderTab(tab.id, tabs[index + 1].id, after = true) })
            }
        }
    }
}

@Composable
private fun lifePage(browser: BrowserModel, strings: Strings, tab: BrowserTab, back: (() -> Unit)?, level: Int): SheetPage {
    val title = pageTitle(tab.title, tab.url)
    return SheetPage(title, "tab-life-page", strings.sheetWords(title), back, level) { TabLifeActions(browser.lifecycle, strings, tab.id) }
}

/** Whether the tab sleeps, and what keeps it awake: the live reason, including a change while the sheet is open. */
private fun lifeStatus(lifecycle: TabLifecycle, strings: Strings, id: String): String {
    val reason = lifecycle.reason(id)
    val status = strings.t("tabLife.$reason")
    return if (reason in KEEPS_AWAKE) strings.t("tabLife.protected") + " · " + status else status
}

private val KEEPS_AWAKE = listOf("draft", "transfer", "call", "media", "pip", "kept")

/** The smallest a chip's target may be. */
private val TOUCH = 48.dp

@Composable
internal fun TabLifeActions(lifecycle: TabLifecycle, strings: Strings, id: String) {
    val reason = lifecycle.reason(id)
    val kept = lifecycle.kept(id)
    RowGroup(modifier = Modifier.padding(top = Space.md)) {
        BayText(
            lifeStatus(lifecycle, strings, id),
            Modifier.testTag("tab-life-status").padding(horizontal = Space.md, vertical = Space.xs),
            variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, tone = TextTone.MUTED,
        )
        if (reason == "sleeping") {
            ActionRow(strings.t("tabLife.wake"), "tab-life-wake", BayIcon.PLAY) { lifecycle.wake(id) }
        } else if (reason == "warm") {
            ActionRow(strings.t("tabLife.sleep"), "tab-life-sleep", BayIcon.DARK) { lifecycle.sleep(id) }
        }
        ActionRow(
            strings.t(if (kept) "tabLife.allowSleep" else "tabLife.keep"),
            if (kept) "tab-life-allow" else "tab-life-keep", BayIcon.SHIELD,
        ) { lifecycle.keep(id, !kept) }
        BayText(
            strings.t("tabLife.help"), Modifier.testTag("tab-life-help").padding(horizontal = Space.md),
            variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED,
        )
    }
}

/** Off, Essential or Pinned in one control, the way the tab is pinned now filled. */
@Composable
private fun PinKindPicker(strings: Strings, kind: PinKind?, choose: (PinKind?) -> Unit) {
    val colors = Theme.colors
    Row(Modifier.fillMaxWidth().background(colors.fill, CircleShape).padding(3.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        listOf(Triple(strings.t("pin.off"), null, "pin-menu-off"), Triple(strings.t("pin.essentialShort"), PinKind.ESSENTIAL, "pin-menu-essential"), Triple(strings.t("pin.pinned"), PinKind.ROW, "pin-menu-row"))
            .forEach { (label, value, id) ->
                val chosen = kind == value
                Box(
                    Modifier.weight(1f).heightIn(min = TOUCH).testTag(id)
                        .then(if (chosen) Modifier.shadow(2.dp, CircleShape).background(colors.surface, CircleShape) else Modifier)
                        .pressFeedback(role = Role.Tab) { choose(value) }
                        .clearAndSetSemantics { contentDescription = label; selected = chosen },
                    contentAlignment = Alignment.Center,
                ) { BayText(label, variant = TextVariant.SUBHEAD, weight = if (chosen) FontWeight.SemiBold else FontWeight.Medium, maxLines = 1) }
            }
    }
}

/** One of the folders a pinned row can sit in, as a chip; the chosen one filled in the accent. */
@Composable
private fun FolderChip(label: String, icon: BayIcon?, chosen: Boolean, id: String, onClick: () -> Unit) {
    val colors = Theme.colors
    val ink = if (chosen) colors.accentForeground else colors.foreground
    Row(
        Modifier.heightIn(min = TOUCH).testTag(id).background(if (chosen) colors.accentFill else colors.fill, CircleShape)
            .pressFeedback(onClick = onClick)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button; selected = chosen }.padding(horizontal = Space.md),
        horizontalArrangement = Arrangement.spacedBy(Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) BayIconView(icon, size = IconSize.inline, color = ink)
        BayText(label, variant = TextVariant.SUBHEAD, weight = FontWeight.Medium, color = ink, maxLines = 1)
    }
}
