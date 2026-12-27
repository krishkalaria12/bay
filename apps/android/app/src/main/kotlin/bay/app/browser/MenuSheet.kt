package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.unit.Density
import bay.app.Strings
import bay.core.PageMenuContext
import bay.core.PageMenuEntry
import bay.core.PageMenuItem
import bay.core.PageMenuLayout
import bay.core.isWebUrl
import bay.core.linkDomain
import bay.core.locales
import bay.core.pageMenu
import bay.design.ActionRow
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BaySheet
import bay.design.Choice
import bay.design.ChoiceList
import bay.design.ChoicesRow
import bay.design.IconSize
import bay.design.RowGroup
import bay.design.SheetPage
import bay.design.Space
import bay.design.Theme
import bay.design.pressFeedback

/** How much of the screen the menu may take at first: enough for all of it at the usual text size on a small phone. */
private const val MENU_SHARE = 0.85f

/** From this text size on, a tile's name no longer fits beside three others. */
private const val ROOMY_TEXT = 1.5f

/** Where in the menu's sheet one is: a step in from the menu, or for [SITE] what the sheet opened on. */
internal enum class MenuStep { MORE, OUTLINE, COMPARE, READER, TRANSLATE, SITE, FONT, ROUTES, REPAIR, CLEAR }

/** Closes the menu, then does what was picked. */
internal typealias MenuAct = (() -> Unit) -> () -> Unit

/**
 * The page menu, which grows up out of the bar and keeps the bar's row as its foot: Bay's own lists on top, then this
 * page's reading and its site, then what's done to a page most, nearest the thumb. More, Site settings and every list of
 * choices are a step in, on the same sheet. Site settings opened from the search is the same sheet starting there.
 */
@Composable
fun PageMenu(browser: BrowserModel, strings: Strings, onSettings: () -> Unit) {
    val panel = browser.panel
    val visible = panel == Panel.PAGE || panel == Panel.SITE_SETTINGS
    val tab = browser.activeTab
    var steps by remember(visible, tab?.id) { mutableStateOf(if (panel == Panel.SITE_SETTINGS) listOf(MenuStep.SITE) else emptyList()) }
    // Whether it opened on the menu itself, kept while the sheet slides away.
    var fromBar by remember { mutableStateOf(true) }
    if (visible) fromBar = panel == Panel.PAGE
    val floor = if (fromBar) 0 else 1
    // What was about to be cleared belonged to the page that was there.
    LaunchedEffect(browser.activeUrl) { steps = steps - MenuStep.CLEAR - MenuStep.COMPARE }
    val back = if (steps.size > floor) ({ steps = steps.dropLast(1) }) else null
    val level = steps.size - floor
    val close = { browser.panel = null }
    val open = { step: MenuStep -> steps = steps + step }
    fun act(action: () -> Unit): () -> Unit = {
        close()
        action()
    }
    val outline = rememberPageOutline(browser, visible)
    val page = when (steps.lastOrNull()) {
        MenuStep.MORE -> morePage(browser, strings, outline, ::act, back, level, open)
        MenuStep.OUTLINE -> outlinePage(browser, strings, outline, back, level)
        MenuStep.COMPARE -> key(panel, browser.activeView, browser.activeUrl, browser.activeNavigation.isLoading, browser.inPrivate) {
            comparisonPage(browser, strings, back, level)
        }
        MenuStep.READER -> readerPage(browser, strings, ::act, back, level)
        MenuStep.TRANSLATE -> translatePage(browser, strings, ::act, back, level)
        MenuStep.SITE -> sitePage(browser, strings, ::act, back, level, open, act(onSettings))
        MenuStep.FONT -> siteFontPage(browser, strings, back, level)
        MenuStep.ROUTES -> linkDomain(browser.activeUrl)?.let { spaceRoutesPage(browser.app, strings, it, { back?.invoke() }, level) }
        MenuStep.REPAIR -> repairPage(browser, strings, back, level)
        MenuStep.CLEAR -> clearSitePage(browser, strings, back, level)
        null -> null
    } ?: menuPage(browser, strings, menuLayout(browser, outline != null), ::act, open, onSettings, close)
    BaySheet(visible, page, close, rest = MENU_SHARE, grows = fromBar)
}

/** What the core puts in the menu for the page showing. */
@Composable
private fun menuLayout(browser: BrowserModel, outline: Boolean): PageMenuLayout {
    val navigation = browser.activeNavigation
    val web = isWebUrl(browser.activeUrl)
    val context = PageMenuContext(
        page = browser.hasPage,
        privately = browser.inPrivate,
        canGoBack = navigation.canGoBack || browser.canReturnToFolder,
        canGoForward = navigation.canGoForward,
        loading = navigation.isLoading,
        reader = web,
        translate = web,
        outline = outline,
        hidden = browser.activeHidden.isNotEmpty(),
    )
    return remember(context) { pageMenu(context) }
}

@Composable
private fun menuPage(
    browser: BrowserModel, strings: Strings, menu: PageMenuLayout, act: MenuAct, open: (MenuStep) -> Unit, onSettings: () -> Unit, close: () -> Unit,
): SheetPage {
    val title = strings.t("bar.menu")
    return SheetPage(title, "page-menu", strings.sheetWords(title), foot = { MenuFoot(browser, strings, menu.foot, act, close) }) {
        Tiles(browser, strings, menu.places, act, onSettings, Modifier.padding(top = Space.xs, bottom = Space.sm))
        if (menu.rows.isNotEmpty()) RowGroup { menu.rows.forEach { MenuRow(browser, strings, it, act, open) } }
        if (menu.actions.isNotEmpty()) Tiles(browser, strings, menu.actions, act, onSettings)
    }
}

/** Four tiles side by side, or two and two once their names need the width. */
@Composable
private fun Tiles(browser: BrowserModel, strings: Strings, entries: List<PageMenuEntry>, act: MenuAct, onSettings: () -> Unit, modifier: Modifier = Modifier) {
    val across = if (LocalDensity.current.fontScale >= ROOMY_TEXT) 2 else 4
    Column(modifier, verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        entries.chunked(across).forEach { line ->
            Row(horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
                line.forEach { entry ->
                    when (entry.item) {
                        PageMenuItem.BOOKMARKS -> MenuTile(entry.id, BayIcon.BOOKMARK, strings.t("pageMenu.bookmarks"), onClick = act { browser.openLibrary() })
                        PageMenuItem.HISTORY -> MenuTile(entry.id, BayIcon.HISTORY, strings.t("pageMenu.history"), onClick = act { browser.openLibrary(LibraryPart.HISTORY) })
                        PageMenuItem.DOWNLOADS -> MenuTile(entry.id, BayIcon.DOWNLOAD, strings.t("pageMenu.downloads"), onClick = act { browser.openLibrary(LibraryPart.DOWNLOADS) })
                        PageMenuItem.SETTINGS -> MenuTile(entry.id, BayIcon.SETTINGS, strings.t("pageMenu.settings"), onClick = act(onSettings))
                        PageMenuItem.SHARE -> MenuTile(entry.id, BayIcon.SHARE, strings.t("pageMenu.share"), onClick = act(browser::share))
                        PageMenuItem.SAVE -> {
                            val saved = browser.isBookmarked
                            MenuTile(entry.id, if (saved) BayIcon.BOOKMARKED else BayIcon.BOOKMARK, strings.t("pageMenu.save"), strings.t("pageMenu.bookmark"), saved) { browser.panel = Panel.SAVE }
                        }
                        PageMenuItem.FIND -> MenuTile(entry.id, BayIcon.FIND, strings.t("pageMenu.find"), onClick = act(browser::startFind))
                        PageMenuItem.DESKTOP_SITE -> {
                            val desktop = browser.siteSetting.desktopMode
                            MenuTile(entry.id, BayIcon.DESKTOP, strings.t("pageMenu.desktop"), strings.t("site.desktop"), desktop, act { browser.setDesktop(!desktop) })
                        }
                        else -> {}
                    }
                }
            }
        }
    }
}

/** One of the rows of the menu or of More. */
@Composable
private fun MenuRow(browser: BrowserModel, strings: Strings, entry: PageMenuEntry, act: MenuAct, open: (MenuStep) -> Unit) {
    val id = entry.id
    val on = entry.enabled
    when (entry.item) {
        PageMenuItem.NEW_PRIVATE_TAB -> ActionRow(strings.t("bar.newPrivateTab"), id, icon = BayIcon.PRIVATE, onClick = act { browser.searchNewTab(true) })
        PageMenuItem.READER -> {
            val reading = browser.readerTab == browser.app.activeTabId
            val label = strings.t(if (reading) "pageMenu.readerSettings" else "pageMenu.reader")
            ChoicesRow(label, id, BayIcon.READER, onChoices = { open(MenuStep.READER) }, enabled = on) { browser.openReader() }
        }
        PageMenuItem.TRANSLATE -> {
            val label = when (browser.translations[browser.app.activeTabId]?.status) {
                PageTranslation.Status.RUNNING -> strings.t("translation.original")
                PageTranslation.Status.DOWNLOAD -> strings.t("translation.setup")
                else -> strings.t("pageMenu.translate")
            }
            ChoicesRow(label, id, BayIcon.TRANSLATE, onChoices = { open(MenuStep.TRANSLATE) }, enabled = on, onClick = act(browser::translate))
            TranslationMenuRows(browser, strings)
        }
        PageMenuItem.ZOOM -> SiteZoomRow(browser, strings, "page-zoom-value", "page-zoom-out", "page-zoom-in")
        PageMenuItem.SITE_SETTINGS -> ActionRow(strings.t("pageMenu.siteSettings"), id, icon = BayIcon.TUNE, value = blockedHere(browser, strings), chevron = true) { open(MenuStep.SITE) }
        PageMenuItem.MORE -> ActionRow(strings.t("bar.more"), id, icon = BayIcon.MORE, chevron = true) { open(MenuStep.MORE) }
        PageMenuItem.OUTLINE -> ActionRow(strings.t("pageMenu.outline"), id, icon = BayIcon.FILE, chevron = true) { open(MenuStep.OUTLINE) }
        PageMenuItem.COMPARE_SOURCES -> ActionRow(strings.t("compare.title"), id, icon = BayIcon.GLOBE, chevron = true) { open(MenuStep.COMPARE) }
        PageMenuItem.PIN_TO_START -> {
            val pinned = browser.isPinned
            ActionRow(strings.t(if (pinned) "pageMenu.unpin" else "pageMenu.pinToStart"), id, icon = if (pinned) BayIcon.UNPIN else BayIcon.PIN, onClick = act(browser::togglePin))
        }
        PageMenuItem.HIDE_ELEMENTS -> ActionRow(
            strings.t("pageMenu.hideElements"), id, icon = BayIcon.HIDE, detail = strings.t("pageMenu.hideElements.detail"), onClick = act { browser.startPicking(PickMode.HIDE) },
        )
        PageMenuItem.SHOW_HIDDEN -> {
            val hidden = browser.activeHidden.size
            val label = if (hidden == 1) strings.t("pageMenu.hiddenOne") else strings.t("pageMenu.hiddenMany", mapOf("count" to "$hidden"))
            ActionRow(label, id, icon = BayIcon.VISIBILITY, onClick = act(browser::showHidden))
        }
        PageMenuItem.COPY_MARKDOWN -> ActionRow(
            strings.t("pageMenu.markdown"), id, icon = BayIcon.MARKDOWN, detail = strings.t("pageMenu.markdown.detail"), onClick = act(browser::copyMarkdown),
        )
        PageMenuItem.ARCHIVE_TAB -> ActionRow(strings.t("pageMenu.archiveTab"), id, icon = BayIcon.ARCHIVE, onClick = act { browser.archive(browser.app.activeTabId) })
        PageMenuItem.CLOSE_TAB -> ActionRow(strings.t("pageMenu.closeTab"), id, icon = BayIcon.CLOSE, onClick = act { browser.discard(browser.app.activeTabId) })
        PageMenuItem.INSPECT -> ActionRow(
            strings.t("pageMenu.inspect"), id, icon = BayIcon.INSPECT, detail = strings.t("pageMenu.inspect.detail"), onClick = act { browser.startPicking(PickMode.INSPECT) },
        )
        else -> {}
    }
}

/** What blocking did on this page, the thing its site's settings are most often opened to see; null when nothing. */
internal fun blockedHere(browser: BrowserModel, strings: Strings): String? {
    val count = browser.blocked[browser.app.activeTabId] ?: 0
    return when {
        browser.blocking != PageBlocking.ON || count == 0 -> null
        count == 1 -> strings.t("pageMenu.blockedOne")
        else -> strings.t("pageMenu.blockedCount", mapOf("count" to "$count"))
    }
}

/**
 * The bar's row, where the bar was: the address stays where it stood, × takes the place of the button that opened the
 * menu, and Back and Reload those of the tabs and the new tab. Forward stands in the address's own capsule, so that
 * it doesn't move when there is no page to go forward to.
 */
@Composable
private fun MenuFoot(browser: BrowserModel, strings: Strings, entries: List<PageMenuEntry>, act: MenuAct, close: () -> Unit) {
    val find = { item: PageMenuItem -> entries.firstOrNull { it.item == item } }
    val density = LocalDensity.current
    // Letters here grow as far as they do in the bar.
    CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale.coerceAtMost(BarSize.TEXT_MAX_SCALE))) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = BarSize.margin, vertical = BarSize.bottom).height(BarSize.height).padding(BarSize.padding),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(BarSize.button)) {
                find(PageMenuItem.BACK)?.let { FootButton(it, BayIcon.BACK, strings.t("pageMenu.back")) {
                    // Back to the list the page was opened from, which comes up in the menu's place.
                    if (browser.canReturnToFolder) close()
                    browser.goBack()
                } }
            }
            Row(
                Modifier.padding(start = BarSize.gap).weight(1f).height(BarSize.button).clip(CircleShape)
                    .background(Theme.colors.fill),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                find(PageMenuItem.FORWARD)?.let { FootButton(it, BayIcon.FORWARD, strings.t("pageMenu.forward"), browser::goForward) }
                find(PageMenuItem.ADDRESS)?.let { FootAddress(browser, strings, it, act, Modifier.weight(1f)) }
                find(PageMenuItem.CLOSE)?.let { FootButton(it, BayIcon.CLOSE, strings.t("pageMenu.close"), close) }
            }
            val load = find(PageMenuItem.STOP)?.let { FootAction(it, BayIcon.CLOSE, "pageMenu.stop", browser::stop) }
                ?: find(PageMenuItem.RELOAD)?.let { FootAction(it, BayIcon.RELOAD, "pageMenu.reload", browser::reload) }
            if (load != null) Box(Modifier.padding(start = BarSize.gap)) { FootButton(load.entry, load.icon, strings.t(load.label), act(load.run)) }
        }
    }
}

private class FootAction(val entry: PageMenuEntry, val icon: BayIcon, val label: String, val run: () -> Unit)

@Composable
private fun FootButton(entry: PageMenuEntry, icon: BayIcon, label: String, onClick: () -> Unit) {
    Box(
        Modifier.size(BarSize.button).testTag(entry.id).alpha(if (entry.enabled) 1f else 0.35f)
            .pressFeedback(enabled = entry.enabled, onClick = onClick)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = IconSize.control) }
}

/** The address as the bar writes it: a tap edits it, holding it copies it. A screen reader hears all of it. */
@Composable
private fun FootAddress(browser: BrowserModel, strings: Strings, entry: PageMenuEntry, act: MenuAct, modifier: Modifier) {
    val url = if (browser.hasPage) browser.activeUrl else ""
    val address = rememberBarAddress(browser.app, url, browser.inPrivate)
    val spoken = listOfNotNull(strings.spoken(address, url), url.takeIf { address.searched }).joinToString(", ")
    Row(
        modifier.height(BarSize.button).testTag(entry.id)
            .pressFeedback(
                onHoldLabel = strings.t("pageMenu.copyLink"),
                onHold = act(browser::copyLink).takeIf { url.isNotEmpty() },
                onClick = act { browser.search(inNewTab = false) },
            )
            .clearAndSetSemantics { contentDescription = spoken; role = Role.Button }
            .padding(start = Space.md),
        horizontalArrangement = Arrangement.spacedBy(Space.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PillAddress(browser.app, strings, address, url, barPaint(browser.inPrivate, Theme.colors.surface))
    }
}

/** The page tools nobody reaches for often, and putting the tab away. */
@Composable
private fun morePage(
    browser: BrowserModel, strings: Strings, outline: PageOutline?, act: MenuAct, back: (() -> Unit)?, level: Int, open: (MenuStep) -> Unit,
): SheetPage {
    val title = strings.t("bar.more")
    val entries = menuLayout(browser, outline != null).more
    return SheetPage(title, "page-more", strings.sheetWords(title), back, level) {
        RowGroup { entries.forEach { MenuRow(browser, strings, it, act, open) } }
    }
}

/** The page's headings; null, which shows the menu, once a page without any is there. */
private fun outlinePage(browser: BrowserModel, strings: Strings, outline: PageOutline?, back: (() -> Unit)?, level: Int): SheetPage? {
    if (outline == null) return null
    val title = strings.t("pageMenu.outline")
    return SheetPage(title, "outline-sheet", strings.sheetWords(title), back, level) { RowGroup { HeadingRows(browser, outline) } }
}

/** Reader's other choices: out of it, and always reading this site in it. */
private fun readerPage(browser: BrowserModel, strings: Strings, act: MenuAct, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("pageMenu.reader")
    return SheetPage(title, "reader-choices", strings.sheetWords(title), back, level) {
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
private fun translatePage(browser: BrowserModel, strings: Strings, act: MenuAct, back: (() -> Unit)?, level: Int): SheetPage {
    val title = strings.t("pageMenu.translatePage")
    return SheetPage(title, "translate-choices", strings.sheetWords(title), back, level) {
        val languages = locales().sortedByDescending { it.id == strings.locale }
        ChoiceList(languages.map { language -> Choice(language.name, "translate-to-${language.id}", onPick = act { browser.translate(language.id) }) })
    }
}
