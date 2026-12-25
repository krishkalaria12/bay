package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.core.isWebUrl
import bay.core.SiteBlockGroup
import bay.core.SwipeMode
import bay.core.siteFontLabel
import bay.core.siteFonts
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BaySheet
import bay.design.BayText
import bay.design.Choice
import bay.design.ChoiceList
import bay.design.IconSize
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.SheetPage
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme

/** The page zoom a site can pick, in percent (the core's `TEXT_SIZE_*`). */

private val ROW_HEIGHT = bay.design.Row.height

/**
 * This site's own choices, as Settings draws its pages: what blocking did here first, then how Bay behaves here (the
 * desktop site leading), its font and zoom, which kinds of blocking run here, what was downloaded from it, the
 * connection, and Bay's Settings at the foot.
 */
@Composable
fun SiteSettingsPanel(browser: BrowserModel, strings: Strings, visible: Boolean, onSettings: () -> Unit) {
    val close = { browser.panel = null }
    val url = browser.activeUrl
    val domain = if (browser.activeTab?.private == false) bay.core.linkDomain(url) else null
    var font by remember(visible) { mutableStateOf(false) }
    var routes by remember(visible, domain) { mutableStateOf(false) }
    var repair by remember(visible, browser.activeTab?.id, browser.activeTab?.spaceId, url) { mutableStateOf<RepairStep?>(null) }
    val repairPage = repair?.let { step -> repairPage(browser, strings, step, close) { repair = it } }
    BaySheet(
        visible,
        when {
            routes && domain != null -> spaceRoutesPage(browser.app, strings, domain, { routes = false })
            repairPage != null -> repairPage
            font -> fontPage(browser, strings) { font = false }
            else -> sitePage(browser, strings, domain, onSettings, { font = true }, { routes = true }) { repair = RepairStep.CHOICES }
        },
        close,
    )
}

/** The typefaces a site can be read in, one step away so the sheet's first page stays short. */
@Composable
private fun fontPage(browser: BrowserModel, strings: Strings, back: () -> Unit): SheetPage {
    val title = strings.t("site.font")
    return SheetPage(title, "site-settings", strings.sheetWords(title), back) {
        val chosen = browser.siteSetting.font
        val global = strings.t("site.font.sameAs", mapOf("font" to strings.t(siteFontLabel(browser.app.preferences.siteFont))))
        ChoiceList(
            listOf(Choice(global, "site-font-same", selected = chosen == null) { browser.setSiteFont(null) }) + siteFonts().map { font ->
                Choice(strings.t(siteFontLabel(font)), "site-font-${font.name.lowercase()}", selected = chosen == font) { browser.setSiteFont(font) }
            },
        )
        BayText(
            strings.t("settings.siteFont.note"),
            Modifier.padding(horizontal = Space.lg).padding(top = Space.sm).testTag("site-font-note"),
            variant = TextVariant.FOOTNOTE,
            tone = TextTone.MUTED,
        )
    }
}

@Composable
private fun sitePage(
    browser: BrowserModel, strings: Strings, domain: String?, onSettings: () -> Unit, onFont: () -> Unit, onRoutes: () -> Unit, onRepair: () -> Unit,
): SheetPage {
    val app = browser.app
    val url = browser.activeUrl
    val setting = browser.siteSetting
    val title = strings.t("site.title")
    val blocking = browser.blocking
    val changed = setting.textSize != null || setting.reader || setting.desktopMode || setting.swipe != null ||
        setting.font != null || setting.fullscreen || setting.forceDark || !setting.miniPlayer || setting.hideUnread
    val downloaded = app.store.downloadsFrom(url)
    val swipe = setting.swipe ?: app.preferences.swipeToNavigate
    return SheetPage(
        title, "site-settings", strings.sheetWords(title),
        header = {
            // In line with the rows below: the site's icon centred over their icons, its name over their labels.
            Row(Modifier.weight(1f).padding(start = Space.lg - 2.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                if (url.isNotEmpty()) SiteIcon(app, url, size = 28.dp)
                BayText(
                    siteName(url),
                    Modifier.weight(1f).testTag("site-settings-host").semantics { heading() },
                    variant = TextVariant.HEADLINE,
                    maxLines = 1,
                )
            }
        },
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(Space.md)) {
            // What blocking did on this page, and a way to see it as the site made it: moved here from the page menu.
            if (blocking != PageBlocking.OFF) {
                BlockingCard(browser, strings, blocking) {
                    browser.panel = null
                    browser.restoreOriginal()
                }
            }
            if (isWebUrl(url)) {
                RowGroup {
                    if (domain != null) {
                        val target = app.store.spaceRoute(url, false)?.spaceId
                        val name = app.spaces.firstOrNull { it.id == target }?.let { spaceName(it, strings) }
                        ActionRow(strings.t("routes.title"), "site-routes", icon = BayIcon.TABS,
                            value = name ?: strings.t("routes.current"), chevron = true, onClick = onRoutes)
                        RowDivider()
                    }
                    ActionRow(strings.t("site.repair"), "site-repair", icon = BayIcon.RELOAD, chevron = true, onClick = onRepair)
                }
            }
            RowGroup(strings.t("site.bayHere")) {
                ActionRow(strings.t("site.desktop"), "site-desktop", icon = BayIcon.DESKTOP, toggle = setting.desktopMode) {
                    browser.setDesktop(!setting.desktopMode)
                }
                RowDivider()
                ActionRow(strings.t("site.forceDark"), "site-force-dark", icon = BayIcon.DARK, toggle = setting.forceDark) {
                    browser.changeSiteSetting { it.copy(forceDark = !setting.forceDark) }
                }
                RowDivider()
                ActionRow(strings.t("site.fullscreen"), "site-fullscreen", icon = BayIcon.FULLSCREEN, toggle = setting.fullscreen) {
                    browser.changeSiteSetting { it.copy(fullscreen = !setting.fullscreen) }
                }
                RowDivider()
                // Settings keeps the whole choice, Off included; here it's anywhere or from the edges.
                ActionRow(
                    strings.t("site.swipeAnywhere"), "site-swipe", icon = BayIcon.SWIPE, toggle = swipe == SwipeMode.ANYWHERE,
                ) {
                    // Back on the global choice, the site keeps none of its own (and has nothing to reset).
                    val next = if (swipe == SwipeMode.ANYWHERE) SwipeMode.EDGES else SwipeMode.ANYWHERE
                    browser.changeSiteSetting { it.copy(swipe = next.takeIf { mode -> mode != app.preferences.swipeToNavigate }) }
                }
                RowDivider()
                ActionRow(strings.t("site.miniPlayer"), "site-mini-player", icon = BayIcon.PIP, toggle = setting.miniPlayer) {
                    browser.changeSiteSetting { it.copy(miniPlayer = !setting.miniPlayer) }
                }
                RowDivider()
                ActionRow(strings.t("site.reader"), "site-reader", icon = BayIcon.READER, toggle = setting.reader) {
                    browser.changeSiteSetting { it.copy(reader = !setting.reader) }
                }
                if (browser.isPinned || setting.hideUnread) {
                    RowDivider()
                    ActionRow(strings.t("pin.showUnread"), "site-pin-badges", icon = BayIcon.PIN, toggle = !setting.hideUnread) {
                        browser.changeSiteSetting { it.copy(hideUnread = !setting.hideUnread) }
                    }
                }
            }
            // The page wouldn't take the font chosen: said here rather than failing without a word.
            if (app.activeTabId in browser.fontBlocked) {
                BayText(
                    strings.t("site.font.blocked"),
                    Modifier.padding(horizontal = Space.lg).testTag("site-font-blocked"),
                    variant = TextVariant.FOOTNOTE,
                    tone = TextTone.MUTED,
                )
            }
            RowGroup {
                ActionRow(
                    strings.t("site.font"), "site-font", icon = BayIcon.FONT,
                    value = setting.font?.let { strings.t(siteFontLabel(it)) } ?: strings.t("site.font.same"),
                    choice = true, onClick = onFont,
                )
                RowDivider()
                SiteZoomRow(browser, strings, "site-zoom-value", "site-zoom-smaller", "site-zoom-larger")
            }
            if (blocking == PageBlocking.ON) {
                RowGroup(strings.t("site.blockingHere")) {
                    listOf(SiteBlockGroup.ADS, SiteBlockGroup.TRACKERS, SiteBlockGroup.COOKIES).forEachIndexed { index, group ->
                        val name = group.name.lowercase()
                        val off = group in setting.blockOff
                        if (index > 0) RowDivider(afterIcon = false)
                        ActionRow(strings.t("site.block.$name"), "site-block-$name", toggle = !off) {
                            browser.changeSiteSetting { it.copy(blockOff = if (off) it.blockOff - group else it.blockOff + group) }
                        }
                    }
                }
            }
            if (downloaded > 0u) {
                RowGroup {
                    ActionRow(
                        strings.t("site.downloaded"), "site-downloaded", icon = BayIcon.DOWNLOAD,
                        value = "$downloaded", chevron = true,
                    ) { browser.panel = Panel.DOWNLOADS }
                }
            }
            if (url.isNotEmpty()) RowGroup { Connection(strings, url.startsWith("https://")) }
            if (changed) {
                RowGroup {
                    ActionRow(strings.t("site.reset"), "site-reset", icon = BayIcon.DELETE, destructive = true) {
                        browser.changeSiteSetting {
                            it.copy(
                                textSize = null, reader = false, desktopMode = false, swipe = null,
                                font = null, fullscreen = false, forceDark = false, miniPlayer = true, hideUnread = false,
                            )
                        }
                    }
                }
            }
            RowGroup {
                ActionRow(strings.t("site.settings"), "site-bay-settings", icon = BayIcon.SETTINGS, chevron = true) {
                    browser.panel = null
                    onSettings()
                }
            }
        }
    }
}

/** Repairing the site: what can be done, then the one that clears its data asking first. */
private enum class RepairStep { CHOICES, CLEAR }

@Composable
private fun repairPage(browser: BrowserModel, strings: Strings, step: RepairStep, close: () -> Unit, go: (RepairStep?) -> Unit): SheetPage? {
    val tab = browser.activeTab ?: return null
    val url = browser.activeUrl
    val host = android.net.Uri.parse(url).host ?: return null
    fun repair(action: BrowserAction, perform: () -> Unit) {
        if (browser.activeTab?.id != tab.id || browser.activeTab?.spaceId != tab.spaceId || browser.activeUrl != url) return
        if (!tab.private) browser.app.telemetry.browserAction(action, AppModel.now())
        close()
        perform()
    }
    val title = strings.t("site.repair")
    val confirming = step == RepairStep.CLEAR
    return SheetPage(
        title, "site-repair-sheet", strings.sheetWords(title),
        onBack = { go(if (confirming) RepairStep.CHOICES else null) }, level = if (confirming) 2 else 1,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(Space.md)) {
            if (confirming) {
                BayText(strings.t("site.repair.confirm", mapOf("host" to host)), variant = TextVariant.HEADLINE)
                BayText(strings.t("site.repair.clear.android"), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
                RowGroup {
                    ActionRow(strings.t("site.repair.clear"), "site-repair-confirm", icon = BayIcon.DELETE, destructive = true) {
                        repair(BrowserAction.REPAIR_CLEAR) { browser.clearSiteData(url, tab.id, tab.spaceId) }
                    }
                    RowDivider()
                    ActionRow(strings.t("pageRequest.cancel"), "site-repair-cancel") { go(RepairStep.CHOICES) }
                }
            } else {
                BayText(host, variant = TextVariant.HEADLINE)
                RowGroup {
                    ActionRow(strings.t("site.repair.reload"), "site-repair-reload", icon = BayIcon.RELOAD) {
                        repair(BrowserAction.REPAIR_RELOAD) { browser.repairReload() }
                    }
                    if (browser.blocking == PageBlocking.ON) {
                        RowDivider()
                        ActionRow(strings.t("site.repair.blocking"), "site-repair-blocking", icon = BayIcon.SHIELD) {
                            repair(BrowserAction.REPAIR_BLOCKER) { browser.restoreOriginal() }
                        }
                    }
                }
                RowGroup {
                    ActionRow(strings.t("site.repair.display"), "site-repair-display", icon = BayIcon.FONT) {
                        repair(BrowserAction.REPAIR_DISPLAY) {
                            browser.changeSiteSetting {
                                it.copy(textSize = null, reader = false, desktopMode = false, font = null, fullscreen = false, forceDark = false)
                            }
                        }
                    }
                    RowDivider()
                    ActionRow(
                        strings.t("site.repair.permissions"), "site-repair-permissions", icon = BayIcon.SETTINGS,
                        detail = strings.t("site.repair.permissions.note"),
                    ) { repair(BrowserAction.REPAIR_PERMISSIONS) { browser.resetPagePermissions() } }
                }
                RowGroup {
                    ActionRow(strings.t("site.repair.clear"), "site-repair-clear", icon = BayIcon.DELETE, chevron = true, destructive = true) {
                        go(RepairStep.CLEAR)
                    }
                }
            }
        }
    }
}

/** Whether pages from here travel encrypted: said, not tapped. */
@Composable
private fun Connection(strings: Strings, secure: Boolean) {
    val label = if (secure) strings.t("site.secure") else strings.t("site.notSecure")
    val detail = if (secure) strings.t("site.secure.detail") else strings.t("site.notSecure.detail")
    Row(
        Modifier.fillMaxWidth().heightIn(min = ROW_HEIGHT).padding(horizontal = Space.lg, vertical = Space.md).testTag("site-connection")
            .clearAndSetSemantics {
                contentDescription = label
                stateDescription = detail
            },
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.LOCK, size = IconSize.control, color = if (secure) Theme.colors.foreground else Theme.colors.danger)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            BayText(label, tone = if (secure) TextTone.DEFAULT else TextTone.DANGER)
            BayText(detail, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
        }
    }
}
