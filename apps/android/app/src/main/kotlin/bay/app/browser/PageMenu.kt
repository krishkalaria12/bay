package bay.app.browser

import androidx.compose.ui.semantics.role
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BaySheet
import bay.design.BayText
import bay.design.Choice
import bay.design.ChoiceList
import bay.design.ChoicesRow
import bay.design.IconSize
import bay.design.Radius
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.SheetPage
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.ZoomRow
import bay.design.ZoomWords
import bay.design.pressFeedback

private val ADDRESS_HEIGHT = 48.dp
private val TILE_HEIGHT = 76.dp
private val ROW_HEIGHT = 52.dp
private const val ZOOM_MIN = 80
private const val ZOOM_MAX = 200

/**
 * What to do with the page showing (bar-more), as one floating sheet: the address with back, forward, copy and reload on
 * top; Share, Pin, Save and Find; this site's settings and Developer tools a step away; Reader, Hide elements, Translate
 * and the page's zoom; Bookmarks, History, Downloads and Settings.
 */
@Composable
internal fun rememberPageOutline(browser: BrowserModel, visible: Boolean): BrowserModel.Outline? {
    if (!visible) return null
    var outline by remember(browser.activeTab?.id, browser.activeUrl, browser.readerTab, browser.activeNavigation.isLoading) {
        mutableStateOf<BrowserModel.Outline?>(null)
    }
    LaunchedEffect(browser.activeTab?.id, browser.activeUrl, browser.readerTab, browser.activeNavigation.isLoading) {
        outline = browser.pageOutline()
    }
    return outline
}

@Composable
internal fun HeadingRows(browser: BrowserModel, outline: BrowserModel.Outline) {
    outline.rows.forEachIndexed { index, row ->
        ActionRow(row.label, "outline-$index", inset = Space.lg + Space.md * row.depth) {
            browser.jumpToHeading(outline, index)
        }
    }
}

@Composable
fun PageMenu(browser: BrowserModel, strings: Strings, visible: Boolean, onSettings: () -> Unit) {
    var level by remember { mutableStateOf<MenuLevel?>(null) }
    LaunchedEffect(visible) { if (visible) level = null }
    val back = { level = null }
    val close = { browser.panel = null }
    // Closes the menu, then does what was picked.
    fun act(action: () -> Unit): () -> Unit = {
        close()
        action()
    }
    val outline = rememberPageOutline(browser, visible)
    BaySheet(
        visible,
        when (level) {
            MenuLevel.OUTLINE -> if (outline != null) outlinePage(browser, strings, outline, back) else menuPage(browser, strings, null, ::act, onSettings) { level = it }
            MenuLevel.TOOLS -> toolsPage(browser, strings, ::act, back)
            MenuLevel.READER -> readerPage(browser, strings, ::act, back)
            MenuLevel.TRANSLATE -> translatePage(browser, strings, ::act, back)
            null -> if (browser.hasPage) menuPage(browser, strings, outline, ::act, onSettings) { level = it } else startPageMenu(browser, strings, ::act, onSettings)
        },
        onClose = close,
    )
}

/** What the page menu shows a step in. */
private enum class MenuLevel { OUTLINE, TOOLS, READER, TRANSLATE }

private typealias Act = (() -> Unit) -> () -> Unit

@Composable
private fun menuPage(
    browser: BrowserModel, strings: Strings, outline: BrowserModel.Outline?, act: Act, onSettings: () -> Unit, open: (MenuLevel) -> Unit,
): SheetPage {
    val title = strings.t("pageMenu.title")
    val app = browser.app
    // In order of use: what's done to a page most (share, save, find, its desktop look) as tiles; then reading it
    // (Reader, translation, zoom) and keeping it (the start page); then the site and a private tab; then Bay's own lists
    // and Settings; the page tools nobody reaches for often, last, a step away.
    return SheetPage(title, "page-menu", strings.sheetWords(title), header = { AddressRow(browser, strings, act) }) {
        Row(horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
            MenuTile("page-share", BayIcon.SHARE, strings.t("pageMenu.share"), onClick = act(browser::share))
            val bookmarked = browser.isBookmarked
            MenuTile(
                "page-bookmark", if (bookmarked) BayIcon.BOOKMARKED else BayIcon.BOOKMARK, strings.t("pageMenu.save"),
                strings.t("pageMenu.bookmark"), bookmarked,
            ) { browser.panel = Panel.SAVE }
            MenuTile("page-find", BayIcon.FIND, strings.t("pageMenu.find"), onClick = act(browser::startFind))
            val desktop = browser.siteSetting.desktopMode
            MenuTile("page-desktop", BayIcon.DESKTOP, strings.t("pageMenu.desktop"), strings.t("site.desktop"), desktop, act { browser.setDesktop(!desktop) })
        }
        Column(Modifier.padding(top = Space.md)) {
            RowGroup {
                val reading = browser.readerTab == app.activeTabId
                val readerLabel = strings.t(if (reading) "pageMenu.readerSettings" else "pageMenu.showReader")
                ChoicesRow(readerLabel, "page-reader", BayIcon.READER, onChoices = { open(MenuLevel.READER) }) { browser.openReader() }
                RowDivider()
                ChoicesRow(translateLabel(browser, strings), "page-translate", BayIcon.TRANSLATE, onChoices = { open(MenuLevel.TRANSLATE) }, onClick = act(browser::translate))
                if (outline != null) {
                    RowDivider()
                    ActionRow(strings.t("pageMenu.outline"), "page-outline", icon = BayIcon.FILE, chevron = true) { open(MenuLevel.OUTLINE) }
                }
                RowDivider()
                SiteZoomRow(browser, strings, "page-zoom-value", "page-zoom-out", "page-zoom-in")
                if (browser.activeTab?.private != true) {
                    RowDivider()
                    val pinned = browser.isPinned
                    ActionRow(
                        strings.t(if (pinned) "pageMenu.unpin" else "pageMenu.pinToStart"), "page-pin", icon = if (pinned) BayIcon.UNPIN else BayIcon.PIN,
                        onClick = act(browser::togglePin),
                    )
                }
            }
            RowGroup {
                // The site's row says what blocking did here, the thing its sheet is most often opened to see.
                val blocked = browser.blocked[app.activeTabId] ?: 0
                val detail = when {
                    browser.blocking != PageBlocking.ON || blocked == 0 -> null
                    blocked == 1 -> strings.t("pageMenu.blockedOne")
                    else -> strings.t("pageMenu.blockedCount", mapOf("count" to "$blocked"))
                }
                ActionRow(strings.t("pageMenu.siteSettings"), "page-site-settings", icon = BayIcon.TUNE, detail = detail, chevron = true) { browser.panel = Panel.SITE_SETTINGS }
                ActionRow(strings.t("pageMenu.privateTab"), "page-new-private", icon = BayIcon.PRIVATE, onClick = act { browser.searchNewTab(true) })
            }
            PlaceRows(browser, strings, act, onSettings)
            RowGroup {
                ActionRow(strings.t("pageMenu.tools"), "page-more-tools", icon = BayIcon.TOOLS, chevron = true) { open(MenuLevel.TOOLS) }
            }
        }
    }
}

/** The start page has nothing to do things to, so its menu is Bay's own places and a private tab. */
@Composable
private fun startPageMenu(browser: BrowserModel, strings: Strings, act: Act, onSettings: () -> Unit): SheetPage {
    val title = strings.t("bar.menu")
    return SheetPage(title, "page-menu", strings.sheetWords(title), key = "start") {
        Column {
            PlaceRows(browser, strings, act, onSettings)
            RowGroup {
                ActionRow(strings.t("pageMenu.privateTab"), "page-new-private", icon = BayIcon.PRIVATE, onClick = act { browser.searchNewTab(true) })
            }
        }
    }
}

/** Bay's own lists and Settings. */
@Composable
private fun PlaceRows(browser: BrowserModel, strings: Strings, act: Act, onSettings: () -> Unit) {
    RowGroup {
        ActionRow(strings.t("pageMenu.bookmarks"), "page-bookmarks", icon = BayIcon.BOOKMARK, chevron = true) { browser.openDrawer() }
        ActionRow(strings.t("pageMenu.history"), "page-history", icon = BayIcon.HISTORY, chevron = true) { browser.panel = Panel.HISTORY }
        ActionRow(strings.t("pageMenu.downloads"), "page-downloads", icon = BayIcon.DOWNLOAD, chevron = true) { browser.panel = Panel.DOWNLOADS }
        ActionRow(strings.t("pageMenu.settings"), "page-settings", icon = BayIcon.SETTINGS, chevron = true, onClick = act(onSettings))
    }
}

private fun translateLabel(browser: BrowserModel, strings: Strings) =
    strings.t(if (browser.translations[browser.app.activeTabId]?.running == true) "translation.original" else "pageMenu.translatePage")

private fun outlinePage(browser: BrowserModel, strings: Strings, outline: BrowserModel.Outline, back: () -> Unit): SheetPage {
    val title = strings.t("pageMenu.outline")
    return SheetPage(title, "outline-sheet", strings.sheetWords(title), back) { RowGroup { HeadingRows(browser, outline) } }
}

private fun toolsPage(browser: BrowserModel, strings: Strings, act: Act, back: () -> Unit): SheetPage {
    val title = strings.t("pageMenu.tools")
    return SheetPage(title, "page-menu", strings.sheetWords(title), back) { ToolsRows(browser, strings, act) }
}

/** Reader's other choices: out of it, and always reading this site in it. */
@Composable
private fun readerPage(browser: BrowserModel, strings: Strings, act: Act, back: () -> Unit): SheetPage {
    val title = strings.t("pageMenu.reader")
    return SheetPage(title, "reader-choices", strings.sheetWords(title), back) {
        val reading = browser.readerTab == browser.app.activeTabId
        val here = browser.siteSetting.reader
        RowGroup {
            ActionRow(strings.t(if (reading) "pageMenu.readerSettings" else "pageMenu.showReader"), "reader-open", icon = BayIcon.READER) { browser.openReader() }
            if (reading) ActionRow(strings.t("reader.exit"), "reader-exit", icon = BayIcon.CLOSE, onClick = act(browser::exitReader))
            ActionRow(strings.t("site.reader"), "reader-here", toggle = here) { browser.changeSiteSetting { it.copy(reader = !here) } }
        }
    }
}

/** The languages to read the page in, the app's own first. */
private fun translatePage(browser: BrowserModel, strings: Strings, act: Act, back: () -> Unit): SheetPage {
    val title = strings.t("pageMenu.translatePage")
    return SheetPage(title, "translate-choices", strings.sheetWords(title), back) {
        val languages = bay.core.locales().sortedByDescending { it.id == strings.locale }
        ChoiceList(languages.map { language -> Choice(language.name, "translate-to-${language.id}", onPick = act { browser.translate(language.id) }) })
    }
}

/** The page tools a step away: hiding things, Inspect, the page as Markdown, and archiving the tab. */
@Composable
private fun ToolsRows(browser: BrowserModel, strings: Strings, act: (() -> Unit) -> () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Space.md)) {
        RowGroup {
            ActionRow(
                strings.t("pageMenu.hideElements"), "page-hide-elements", icon = BayIcon.HIDE, detail = strings.t("pageMenu.hideElements.detail"),
                onClick = act { browser.startPicking(PickMode.HIDE) },
            )
            val hidden = browser.activeHidden.size
            if (hidden > 0) {
                RowDivider()
                ActionRow(
                    if (hidden == 1) strings.t("pageMenu.hiddenOne") else strings.t("pageMenu.hiddenMany", mapOf("count" to "$hidden")),
                    "page-show-hidden",
                    icon = BayIcon.VISIBILITY,
                    onClick = act(browser::showHidden),
                )
            }
            RowDivider()
            ActionRow(
                strings.t("pageMenu.markdown"), "page-markdown", icon = BayIcon.MARKDOWN, detail = strings.t("pageMenu.markdown.detail"),
                onClick = act(browser::copyMarkdown),
            )
            RowDivider()
            ActionRow(
                strings.t("pageMenu.inspect"), "page-inspect", icon = BayIcon.INSPECT, detail = strings.t("pageMenu.inspect.detail"),
                onClick = act { browser.startPicking(PickMode.INSPECT) },
            )
        }
        RowGroup {
            ActionRow(strings.t("pageMenu.archiveTab"), "page-close-tab", icon = BayIcon.ARCHIVE, onClick = act { browser.archive(browser.app.activeTabId) })
        }
    }
}

/**
 * The page's address in one capsule: back and forward at its left, the lock (or a warning) and the address cut short at
 * its end, and copy and reload (or stop) at its right. Tapping the address opens search with it filled in.
 */
@Composable
private fun RowScope.AddressRow(browser: BrowserModel, strings: Strings, act: (() -> Unit) -> () -> Unit) {
    val navigation = browser.activeNavigation
    val url = browser.activeUrl
    val insecure = url.startsWith("http:")
    val colors = Theme.colors
    Row(
        Modifier.weight(1f).height(ADDRESS_HEIGHT).background(colors.fill, CircleShape).padding(horizontal = Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AddressIcon("page-back", BayIcon.BACK, strings.t("pageMenu.back"), navigation.canGoBack || browser.canReturnToFolder, act(browser::goBack))
        AddressIcon("page-forward", BayIcon.FORWARD, strings.t("pageMenu.forward"), navigation.canGoForward, act(browser::goForward))
        Row(
            Modifier.weight(1f).height(ADDRESS_HEIGHT).testTag("page-menu-url")
                .clearAndSetSemantics {
                    contentDescription = "${strings.t(if (insecure) "pageMenu.notSecure" else "pageMenu.secure")}, $url"
                    role = androidx.compose.ui.semantics.Role.Button
                }
                .pressFeedback(onClick = act { browser.search(inNewTab = false) }),
            horizontalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // As Arc Search writes it: the words searched on a results page, else just the site, with its lock. The
            // whole address is what's read out, copied, and edited on a tap.
            val prefs = browser.app.preferences
            val label = bay.core.addressLabel(url, prefs.customSearchUrl.takeIf { prefs.searchEngineId == "custom" })
            val searched = label != siteName(url)
            if (!searched || insecure) {
                BayIconView(if (insecure) BayIcon.ERROR else BayIcon.LOCK, size = IconSize.inline, color = if (insecure) colors.danger else colors.muted)
            }
            BayText(label, variant = TextVariant.CALLOUT, maxLines = 1)
        }
        AddressIcon("page-copy", BayIcon.LINK, strings.t("pageMenu.copyLink"), true, act(browser::copyLink))
        if (navigation.isLoading) {
            AddressIcon("page-stop", BayIcon.CLOSE, strings.t("pageMenu.stop"), true, act(browser::stop))
        } else {
            AddressIcon("page-reload", BayIcon.RELOAD, strings.t("pageMenu.reload"), true, act(browser::reload))
        }
    }
}

@Composable
private fun AddressIcon(id: String, icon: BayIcon, label: String, enabled: Boolean, onClick: () -> Unit) {
    val colors = Theme.colors
    Box(
        Modifier.size(40.dp, ADDRESS_HEIGHT).testTag(id)
            .clearAndSetSemantics { contentDescription = label; role = androidx.compose.ui.semantics.Role.Button }
            .pressFeedback(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = IconSize.row, color = if (enabled) colors.foreground else colors.muted.copy(alpha = 0.5f)) }
}

/** A rounded square with an icon over its label, four to a row: the page menu's and the tab sheet's. */
@Composable
fun RowScope.MenuTile(id: String, icon: BayIcon, label: String, description: String = label, active: Boolean = false, onClick: () -> Unit) {
    val colors = Theme.colors
    Column(
        Modifier.weight(1f).height(TILE_HEIGHT).testTag(id)
            .clearAndSetSemantics {
                contentDescription = description
                role = androidx.compose.ui.semantics.Role.Button
                if (active) selected = true
            }
            .pressFeedback(onClick = onClick)
            .background(if (active) colors.accent.copy(alpha = 0.15f) else colors.fill, RoundedCornerShape(Radius.tile)),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterVertically),
    ) {
        BayIconView(icon, size = IconSize.control, color = if (active) colors.accent else colors.foreground)
        BayText(label, variant = TextVariant.CAPTION, weight = FontWeight.Medium, tone = if (active) TextTone.ACCENT else TextTone.DEFAULT, maxLines = 1)
    }
}

/** Page zoom, a tenth at a time, kept for this site; the size goes back to Bay's own. */
@Composable
internal fun SiteZoomRow(browser: BrowserModel, strings: Strings, valueID: String, smallerID: String, largerID: String) {
    val zoom = browser.pageZoom
    val usual = browser.app.preferences.textSize.toInt()
    fun step(by: Int): () -> Unit = { browser.setZoom((Math.round(zoom / 10.0).toInt() * 10 + by).coerceIn(ZOOM_MIN, ZOOM_MAX)) }
    ZoomRow(
        ZoomWords(
            strings.t("site.zoom"), strings.percent(zoom), strings.t("site.zoom.out"), strings.t("site.zoom.in"),
            strings.t("site.zoom.reset", mapOf("size" to "$usual")),
        ),
        valueID, smallerID, largerID,
        onSmaller = step(-10).takeIf { zoom > ZOOM_MIN }, onLarger = step(10).takeIf { zoom < ZOOM_MAX },
        onReset = { browser.setZoom(usual) }.takeIf { zoom != usual },
    )
}

/**
 * What blocking did on this page: the count where the engine has one, the switch for this site, and a way to see the
 * page as the site made it when blocking broke something.
 */
@Composable
fun BlockingCard(browser: BrowserModel, strings: Strings, blocking: PageBlocking, onRestore: () -> Unit) {
    val count = browser.blocked[browser.app.activeTabId] ?: 0
    val counted = blocking == PageBlocking.ON && count > 0
    val label = when {
        !counted -> strings.t("pageMenu.blocking")
        count == 1 -> strings.t("pageMenu.blockedOne")
        else -> strings.t("pageMenu.blockedCount", mapOf("count" to "$count"))
    }
    val detail = when (blocking) {
        PageBlocking.PAUSED -> strings.t("pageMenu.blocking.paused")
        PageBlocking.RESTORED -> strings.t("pageMenu.blocking.restored")
        else -> strings.t("pageMenu.blocking.on")
    }
    RowGroup {
        ActionRow(label, "page-blocking", icon = BayIcon.SHIELD, detail = detail, toggle = blocking == PageBlocking.ON, onClick = browser::toggleBlocking)
        if (blocking == PageBlocking.ON) {
            RowDivider()
            Row(
                Modifier.fillMaxWidth().testTag("page-restore").semantics(mergeDescendants = true) {}.pressFeedback(onClick = onRestore)
                    .heightIn(min = ROW_HEIGHT - 4.dp).padding(horizontal = Space.lg),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BayIconView(BayIcon.RELOAD, size = IconSize.control)
                BayText(strings.t("pageMenu.restore"), Modifier.weight(1f), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
            }
        }
    }
}
