package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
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
import bay.core.BrowserTab
import bay.core.isWebUrl
import bay.core.linkDomain
import bay.core.SiteBlockGroup
import bay.core.SiteSetting
import bay.core.SiteSettingInput
import bay.core.SwipeMode
import bay.core.siteFontLabel
import bay.core.siteFonts
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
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

/**
 * This site's own choices, in the order they are reached for: whether the connection is safe and what blocking did,
 * then how the page looks, how Bay behaves here, what the site may use, and last what puts a broken site right.
 */
@Composable
internal fun sitePage(
    browser: BrowserModel, strings: Strings, act: MenuAct, back: (() -> Unit)?, level: Int, open: (MenuStep) -> Unit, onSettings: () -> Unit,
): SheetPage {
    val url = browser.activeUrl
    val title = strings.t("pageMenu.siteSettings")
    return SheetPage(
        title, "site-settings", strings.sheetWords(title), back, level,
        header = {
            // In line with the rows below: the site's icon centred over their icons, its name over their labels.
            Row(Modifier.weight(1f).padding(start = Space.lg - 2.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                if (url.isNotEmpty()) SiteIcon(browser.app, url, size = 28.dp)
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
            Safety(browser, strings, url, act)
            Looks(browser, strings, open)
            Habits(browser, strings)
            if (isWebUrl(url)) Permissions(browser, strings)
            Upkeep(browser, strings, url, open)
            RowGroup {
                if (browser.siteSetting.changed) {
                    ActionRow(strings.t("site.reset"), "site-reset", icon = BayIcon.DELETE, destructive = true) { browser.changeSiteSetting { it.usual() } }
                    RowDivider()
                }
                ActionRow(strings.t("site.settings"), "site-bay-settings", icon = BayIcon.SETTINGS, chevron = true, onClick = onSettings)
            }
        }
    }
}

/** Whether what's sent here can be read on the way, then what blocking did and which kinds of it run here. */
@Composable
private fun Safety(browser: BrowserModel, strings: Strings, url: String, act: MenuAct) {
    val blocking = browser.blocking
    if (url.isNotEmpty() || blocking != PageBlocking.OFF) {
        RowGroup {
            if (url.isNotEmpty()) Connection(strings, url.startsWith("https://"))
            if (blocking != PageBlocking.OFF) {
                val label = blockedHere(browser, strings) ?: strings.t("pageMenu.blocking")
                val detail = when (blocking) {
                    PageBlocking.PAUSED -> strings.t("pageMenu.blocking.paused")
                    PageBlocking.RESTORED -> strings.t("pageMenu.blocking.restored")
                    else -> strings.t("pageMenu.blocking.on")
                }
                RowDivider()
                ActionRow(label, "page-blocking", icon = BayIcon.SHIELD, detail = detail, toggle = blocking == PageBlocking.ON, onClick = browser::toggleBlocking)
            }
            if (blocking == PageBlocking.ON) {
                RowDivider()
                ActionRow(strings.t("pageMenu.restore"), "page-restore", icon = BayIcon.RELOAD, onClick = act(browser::restoreOriginal))
            }
        }
    }
    if (blocking == PageBlocking.ON) {
        RowGroup(strings.t("site.blockingHere")) {
            listOf(SiteBlockGroup.ADS, SiteBlockGroup.TRACKERS, SiteBlockGroup.COOKIES).forEachIndexed { index, group ->
                val name = group.name.lowercase()
                val off = group in browser.siteSetting.blockOff
                if (index > 0) RowDivider(afterIcon = false)
                ActionRow(strings.t("site.block.$name"), "site-block-$name", toggle = !off) {
                    browser.changeSiteSetting { it.copy(blockOff = if (off) it.blockOff - group else it.blockOff + group) }
                }
            }
        }
    }
}

/** How big, in which letters and how dark the site's pages are. */
@Composable
private fun Looks(browser: BrowserModel, strings: Strings, open: (MenuStep) -> Unit) {
    val setting = browser.siteSetting
    RowGroup {
        SiteZoomRow(browser, strings, "site-zoom-value", "site-zoom-smaller", "site-zoom-larger")
        RowDivider()
        ActionRow(
            strings.t("site.font"), "site-font", icon = BayIcon.FONT,
            value = setting.font?.let { strings.t(siteFontLabel(it)) } ?: strings.t("site.font.same"),
            choice = true,
        ) { open(MenuStep.FONT) }
        // The page wouldn't take the font chosen: said here rather than failing without a word.
        if (browser.app.activeTabId in browser.fontBlocked) {
            BayText(
                strings.t("site.font.blocked"),
                Modifier.padding(horizontal = Space.lg).padding(bottom = Space.sm).testTag("site-font-blocked"),
                variant = TextVariant.FOOTNOTE,
                tone = TextTone.MUTED,
            )
        }
        RowDivider()
        ActionRow(strings.t("site.forceDark"), "site-force-dark", icon = BayIcon.DARK, toggle = setting.forceDark) {
            browser.changeSiteSetting { it.copy(forceDark = !setting.forceDark) }
        }
    }
}

/** How Bay behaves on this site. */
@Composable
private fun Habits(browser: BrowserModel, strings: Strings) {
    val setting = browser.siteSetting
    val usual = browser.app.preferences.swipeToNavigate
    val swipe = setting.swipe ?: usual
    RowGroup(strings.t("site.bayHere")) {
        ActionRow(strings.t("site.desktop"), "site-desktop", icon = BayIcon.DESKTOP, toggle = setting.desktopMode) {
            browser.setDesktop(!setting.desktopMode)
        }
        RowDivider()
        ActionRow(strings.t("site.reader"), "site-reader", icon = BayIcon.READER, toggle = setting.reader) {
            browser.changeSiteSetting { it.copy(reader = !setting.reader) }
        }
        RowDivider()
        ActionRow(strings.t("site.fullscreen"), "site-fullscreen", icon = BayIcon.FULLSCREEN, toggle = setting.fullscreen) {
            browser.changeSiteSetting { it.copy(fullscreen = !setting.fullscreen) }
        }
        RowDivider()
        // Settings keeps the whole choice, Off included; here it's anywhere or from the edges.
        ActionRow(strings.t("site.swipeAnywhere"), "site-swipe", icon = BayIcon.SWIPE, toggle = swipe == SwipeMode.ANYWHERE) {
            // Back on the global choice, the site keeps none of its own (and has nothing to reset).
            val next = if (swipe == SwipeMode.ANYWHERE) SwipeMode.EDGES else SwipeMode.ANYWHERE
            browser.changeSiteSetting { it.copy(swipe = next.takeIf { mode -> mode != usual }) }
        }
        RowDivider()
        ActionRow(strings.t("site.miniPlayer"), "site-mini-player", icon = BayIcon.PIP, toggle = setting.miniPlayer) {
            browser.changeSiteSetting { it.copy(miniPlayer = !setting.miniPlayer) }
        }
        if (browser.isPinned || setting.hideUnread) {
            RowDivider()
            ActionRow(strings.t("pin.showUnread"), "site-pin-badges", icon = BayIcon.PIN, toggle = !setting.hideUnread) {
                browser.changeSiteSetting { it.copy(hideUnread = !setting.hideUnread) }
            }
        }
    }
}

/** What the page was let use: asked for again from the start. */
@Composable
private fun Permissions(browser: BrowserModel, strings: Strings) {
    val repairs = siteRepairs(browser) ?: return
    RowGroup {
        ActionRow(
            strings.t("site.repair.permissions"), "site-repair-permissions", icon = BayIcon.TUNE,
            detail = strings.t("site.repair.permissions.note"),
        ) { repairs.run(BrowserAction.REPAIR_PERMISSIONS) { browser.resetPagePermissions() } }
    }
}

/** What came from the site, where its links open, and putting it right. */
@Composable
private fun Upkeep(browser: BrowserModel, strings: Strings, url: String, open: (MenuStep) -> Unit) {
    val app = browser.app
    val domain = if (!browser.inPrivate) linkDomain(url) else null
    val downloaded = app.store.downloadsFrom(url)
    if (!isWebUrl(url) && downloaded == 0u) return
    RowGroup {
        if (downloaded > 0u) {
            ActionRow(strings.t("site.downloaded"), "site-downloaded", icon = BayIcon.DOWNLOAD, value = "$downloaded", chevron = true) {
                browser.openLibrary(LibraryPart.DOWNLOADS)
            }
            RowDivider()
        }
        if (!isWebUrl(url)) return@RowGroup
        if (domain != null) {
            val target = app.store.spaceRoute(url, false)?.spaceId
            val name = app.spaces.firstOrNull { it.id == target }?.let { spaceName(it, strings) }
            ActionRow(strings.t("routes.title"), "site-routes", icon = BayIcon.TABS, value = name ?: strings.t("routes.current"), chevron = true) { open(MenuStep.ROUTES) }
            RowDivider()
        }
        ActionRow(strings.t("site.repair"), "site-repair", icon = BayIcon.RELOAD, chevron = true) { open(MenuStep.REPAIR) }
        RowDivider()
        ActionRow(strings.t("site.repair.clear"), "site-repair-clear", icon = BayIcon.DELETE, chevron = true, destructive = true) { open(MenuStep.CLEAR) }
    }
}

/** The typefaces a site can be read in, one step away so the page itself stays short. */
@Composable
internal fun siteFontPage(browser: BrowserModel, strings: Strings, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("site.font")
    return SheetPage(title, "site-settings", strings.sheetWords(title), back, level) {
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

/** What puts a site right when it doesn't work, from the least it costs to the most. */
@Composable
internal fun repairPage(browser: BrowserModel, strings: Strings, back: (() -> Unit)?, level: Int): SheetPage? {
    val repairs = siteRepairs(browser) ?: return null
    val title = strings.t("site.repair")
    return SheetPage(title, "site-repair-sheet", strings.sheetWords(title), back, level) {
        BayText(repairs.host, Modifier.padding(horizontal = Space.lg).padding(bottom = Space.sm), variant = TextVariant.HEADLINE)
        RowGroup {
            ActionRow(strings.t("site.repair.reload"), "site-repair-reload", icon = BayIcon.RELOAD) {
                repairs.run(BrowserAction.REPAIR_RELOAD) { browser.repairReload() }
            }
            if (browser.blocking == PageBlocking.ON) {
                RowDivider()
                ActionRow(strings.t("site.repair.blocking"), "site-repair-blocking", icon = BayIcon.SHIELD) {
                    repairs.run(BrowserAction.REPAIR_BLOCKER) { browser.restoreOriginal() }
                }
            }
            RowDivider()
            ActionRow(strings.t("site.repair.display"), "site-repair-display", icon = BayIcon.FONT) {
                repairs.run(BrowserAction.REPAIR_DISPLAY) {
                    browser.changeSiteSetting {
                        it.copy(textSize = null, reader = false, desktopMode = false, font = null, fullscreen = false, forceDark = false)
                    }
                }
            }
        }
    }
}

/** Clearing the site's data asks first: it can sign one out, and nothing brings it back. */
@Composable
internal fun clearSitePage(browser: BrowserModel, strings: Strings, back: (() -> Unit)?, level: Int): SheetPage? {
    val repairs = siteRepairs(browser) ?: return null
    val title = strings.t("site.repair.clear")
    return SheetPage(title, "site-clear", strings.sheetWords(title), back, level) {
        Column(Modifier.padding(horizontal = Space.lg).padding(bottom = Space.md), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            BayText(strings.t("site.repair.confirm", mapOf("host" to repairs.host)), variant = TextVariant.HEADLINE)
            BayText(strings.t("site.repair.clear.android"), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
        }
        RowGroup {
            ActionRow(title, "site-repair-confirm", icon = BayIcon.DELETE, destructive = true) {
                repairs.run(BrowserAction.REPAIR_CLEAR) { browser.clearSiteData(repairs.url, repairs.tab.id, repairs.tab.spaceId) }
            }
            RowDivider()
            ActionRow(strings.t("pageRequest.cancel"), "site-repair-cancel", icon = BayIcon.CLOSE) { back?.invoke() }
        }
    }
}

/** Repairs meant for one page of one tab: once another is showing there, they do nothing. */
private class SiteRepairs(private val browser: BrowserModel, val tab: BrowserTab, val url: String, val host: String) {
    fun run(action: BrowserAction, perform: () -> Unit) {
        val now = browser.activeTab
        if (now?.id != tab.id || now.spaceId != tab.spaceId || browser.activeUrl != url) return
        if (!tab.private) browser.app.telemetry.browserAction(action, AppModel.now())
        browser.panel = null
        perform()
    }
}

private fun siteRepairs(browser: BrowserModel): SiteRepairs? {
    val tab = browser.activeTab ?: return null
    val host = hostOf(browser.activeUrl).ifEmpty { return null }
    return SiteRepairs(browser, tab, browser.activeUrl, host)
}

/** What "Reset this site" puts back; which kinds of blocking run here have their own switches. */
private fun SiteSettingInput.usual() = copy(
    textSize = null, reader = false, desktopMode = false, swipe = null, font = null, fullscreen = false, forceDark = false, miniPlayer = true, hideUnread = false,
)

internal val SiteSetting.changed: Boolean
    get() = textSize != null || reader || desktopMode || swipe != null || font != null || fullscreen || forceDark || !miniPlayer || hideUnread

/** Whether pages from here travel encrypted: said, not tapped. */
@Composable
private fun Connection(strings: Strings, secure: Boolean) {
    val label = if (secure) strings.t("site.secure") else strings.t("site.notSecure")
    val detail = if (secure) strings.t("site.secure.detail") else strings.t("site.notSecure.detail")
    Row(
        Modifier.fillMaxWidth().heightIn(min = bay.design.Row.height).padding(horizontal = Space.lg, vertical = Space.md).testTag("site-connection")
            .clearAndSetSemantics {
                contentDescription = label
                stateDescription = detail
            },
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(if (secure) BayIcon.LOCK else BayIcon.LOCK_OPEN, size = IconSize.control, color = if (secure) Theme.colors.foreground else Theme.colors.danger)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            BayText(label, tone = if (secure) TextTone.DEFAULT else TextTone.DANGER)
            BayText(detail, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
        }
    }
}
