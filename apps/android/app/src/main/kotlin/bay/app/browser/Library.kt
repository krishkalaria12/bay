package bay.app.browser

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import bay.app.Strings
import bay.core.ArchivedTab
import bay.core.BookmarkTreeRow
import bay.design.BarSize
import bay.design.BayDrawer
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Motion
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.besideScreen
import bay.design.outOfReach
import bay.design.pressFeedback
import bay.design.style

/** How much of the space's colour washes over the Library's top. */
private const val WASH = 0.16f

/**
 * The Library: Bookmarks, History, Downloads and Archive in one drawer. The spaces are on top, and in reach at its foot
 * are the search field, the one thing the list can do as a whole, and the four lists. While rows are being selected
 * the foot holds what can be done with them.
 */
@Composable
internal fun Library(browser: BrowserModel, strings: Strings) {
    LaunchedEffect(browser.downloadsShow) { if (browser.downloadsShow) browser.downloadsSeen() }
    BayDrawer(
        browser.drawerOpen, strings.t("library.title"), "library", "drawer-close", strings.t("library.close"), browser::closeDrawer,
        // Under one of its own sheets.
        Modifier.outOfReach(browser.sheetOpen),
    ) {
        LibraryPanel(browser, strings)
    }
    LibraryEdits(browser, strings)
}

@Composable
private fun BoxScope.LibraryPanel(browser: BrowserModel, strings: Strings) {
    val app = browser.app
    val library = browser.library
    val space = app.spaces.firstOrNull { it.id == app.activeSpaceId }
    // The list, Select All and the selection buttons share one read, even as the selection changes.
    val bookmarks = if (library.part == LibraryPart.BOOKMARKS) {
        val id = app.activeSpaceId
        remember(app.revisions.bookmarks, id, library.folders(id), library.query) { browser.bookmarksShown() }
    } else emptyList()
    // Archive filtering is local. Keep one store read for the rows, Clear and Select All
    // across keystrokes, and discard it when the drawer leaves this list.
    val archive = if (library.part == LibraryPart.ARCHIVE) {
        val entries = remember(app.revisions.archive, app.activeSpaceId) { app.store.archive(app.activeSpaceId) }
        remember(entries, library.query) { entries.matchingArchive(library.query) }
    } else emptyList()
    val focus = LocalFocusManager.current
    val typing = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    BackHandler(browser.drawerOpen && library.query.isNotEmpty()) { library.search("") }
    BackHandler(browser.drawerOpen && library.selecting) { library.stopSelecting() }
    // Downloads are the same in every space.
    val spaces = app.spaces.size > 1 && library.part != LibraryPart.DOWNLOADS
    val wash by animateColorAsState(if (spaces && space != null) spaceColor(space.color) else Color.Transparent, Motion.tint(), label = "library-wash")
    val under = WindowInsets.navigationBars.union(WindowInsets.ime).only(WindowInsetsSides.Bottom)
    val beside = WindowInsets.besideScreen.only(WindowInsetsSides.End)
    Column(Modifier.fillMaxSize().windowInsetsPadding(under).windowInsetsPadding(beside)) {
        Column(
            Modifier.fillMaxWidth().background(Brush.verticalGradient(listOf(wash.copy(alpha = wash.alpha * WASH), Color.Transparent)))
                .padding(top = Space.md),
            verticalArrangement = Arrangement.spacedBy(Space.xs),
        ) {
            // Typing needs the room more.
            if (spaces && !typing) {
                Box(Modifier.padding(horizontal = Space.lg)) {
                    SpaceChips(app.spaces, app.activeSpaceId, strings, onChoose = {
                        library.search("")
                        browser.switchSpace(it, announce = false)
                    })
                }
            }
            LibraryHead(browser, strings, bookmarks, archive)
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            val list = remember(library.part, app.activeSpaceId, library.query) { library.list(app.activeSpaceId) }
            when (library.part) {
                LibraryPart.BOOKMARKS -> BookmarkList(browser, strings, list, bookmarks)
                LibraryPart.HISTORY -> HistoryList(browser, strings, list)
                LibraryPart.DOWNLOADS -> DownloadList(browser, strings, list)
                LibraryPart.ARCHIVE -> ArchiveList(browser, strings, list, archive)
            }
            // The browser's messages, which the drawer covers where they usually stand.
            browser.toast?.let { toast ->
                Box(Modifier.align(Alignment.BottomCenter).padding(Space.sm)) { Toast(toast, browser::dismissToast) }
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Theme.colors.hairline))
        Column(Modifier.fillMaxWidth().padding(horizontal = Space.sm, vertical = Space.sm), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
            if (library.selecting) {
                val picked = library.selected.isNotEmpty()
                LibraryFoot {
                    libraryActions(browser, bookmarks).forEach { FootItem("library-select-${it.id}", strings.t(it.word), it.icon, danger = it.danger, enabled = picked, onClick = it.run) }
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically) {
                    LibrarySearch(library, strings, Modifier.weight(1f)) { focus.clearFocus() }
                    if (library.part == LibraryPart.BOOKMARKS && browser.hasPage && !typing) {
                        IconButton("drawer-add", strings.t("drawer.saveHere"), BayIcon.ADD) { browser.saveFromLibrary() }
                    }
                }
                if (!typing) {
                    LibraryFoot {
                        LibraryPart.entries.forEach { part ->
                            FootItem("library-${part.id}", strings.t(part.title), part.icon, current = part == library.part) {
                                focus.clearFocus()
                                if (part != library.part) library.show(part)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun LibrarySearch(library: LibraryState, strings: Strings, modifier: Modifier, onDone: () -> Unit) {
    val colors = Theme.colors
    val placeholder = strings.t(library.part.search)
    Row(
        modifier.heightIn(min = BarSize.target).background(colors.fill, CircleShape).padding(start = Space.lg),
        horizontalArrangement = Arrangement.spacedBy(Space.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.SEARCH, size = IconSize.small, color = colors.muted)
        BasicTextField(
            library.query, library::search,
            Modifier.weight(1f).testTag("library-search").semantics { contentDescription = placeholder },
            singleLine = true,
            textStyle = TextVariant.BODY.style(color = colors.foreground),
            cursorBrush = SolidColor(colors.accent),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { onDone() }),
            decorationBox = { inner ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (library.query.isEmpty()) BayText(placeholder, tone = TextTone.MUTED, maxLines = 1)
                    inner()
                }
            },
        )
        if (library.query.isNotEmpty()) {
            IconButton("library-search-clear", strings.t("search.clear"), BayIcon.CLOSE) { library.search("") }
        } else {
            Box(Modifier.padding(end = Space.sm))
        }
    }
}

/** The list's name and what clears it; while rows are being picked, how many are, all of them at once, and the way out. */
@Composable
private fun LibraryHead(browser: BrowserModel, strings: Strings, bookmarks: List<BookmarkTreeRow>, archive: List<ArchivedTab>) {
    val app = browser.app
    val library = browser.library
    Row(Modifier.fillMaxWidth().heightIn(min = BarSize.target).padding(end = Space.xs), verticalAlignment = Alignment.CenterVertically) {
        if (library.selecting) {
            IconButton("library-select-done", strings.t("tabs.cancel"), BayIcon.CLOSE, onClick = library::stopSelecting)
            BayText(
                strings.t("tabGroup.selected", mapOf("count" to "${library.selected.size}")),
                Modifier.weight(1f).testTag("library-selected").semantics { heading(); liveRegion = LiveRegionMode.Polite },
                variant = TextVariant.HEADLINE, maxLines = 2,
            )
            val all = when (library.part) {
                LibraryPart.BOOKMARKS -> remember(bookmarks) { bookmarks.map { it.id } }
                LibraryPart.ARCHIVE -> remember(archive) { archive.map { it.tab.id } }
                LibraryPart.HISTORY, LibraryPart.DOWNLOADS -> remember(library.part, app.revision, app.activeSpaceId, library.query, browser.locked) {
                    browser.libraryIds()
                }
            }
            TextAction("library-select-all", strings.t(if (library.selected.containsAll(all)) "tabGroup.none" else "tabGroup.all")) { library.toggleAll(all) }
        } else {
            BayText(strings.t(library.part.title), Modifier.weight(1f).padding(start = Space.lg).testTag("library-title").semantics { heading() }, variant = TextVariant.TITLE, maxLines = 1)
            val action = remember(library.part, app.revision, app.activeSpaceId, library.query, browser.locked) {
                wholeListClear(browser, archive)
            }
            action?.let { (spoken, clear) -> TextAction("${library.part.id}-clear", strings.t("tabs.clear"), strings.t(spoken), clear) }
        }
    }
}

/**
 * What Clear does to the list, and what it's called: History asks how far back, on a page of its own; the lists that lose
 * nothing else go at once, with Undo. Bookmarks have none.
 */
private fun wholeListClear(browser: BrowserModel, archive: List<ArchivedTab>): Pair<String, () -> Unit>? {
    val part = browser.library.part
    if (browser.library.query.isNotBlank()) return null
    return when (part) {
        LibraryPart.BOOKMARKS -> null
        LibraryPart.HISTORY -> {
            // Clear opens the date picker. Only check that there is history to clear.
            if (browser.app.store.history(browser.app.activeSpaceId, "", 0u, 1u).isEmpty()) null
            else "history.clear" to browser::clearData
        }
        LibraryPart.DOWNLOADS -> {
            val ids = browser.libraryIds()
            if (ids.isEmpty()) null else "downloads.clearList" to { browser.removeListed(part, ids) }
        }
        LibraryPart.ARCHIVE -> if (archive.isEmpty()) null else "archive.clear" to { browser.removeListed(part, archive.map { it.tab.id }) }
    }
}

@Composable
private fun TextAction(id: String, label: String, spoken: String = label, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = BarSize.target).testTag(id).pressFeedback(onClick = onClick)
            .clearAndSetSemantics { contentDescription = spoken; role = Role.Button }.padding(horizontal = Space.md),
        contentAlignment = Alignment.Center,
    ) { BayText(label, variant = TextVariant.CALLOUT, weight = FontWeight.Medium, tone = TextTone.ACCENT, maxLines = 1) }
}

@Composable
private fun LibraryFoot(content: @Composable RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth(), content = content)
}

/** An icon over its word. The word shrinks to its place rather than being cut, however long it is in the app's language. */
@Composable
private fun RowScope.FootItem(id: String, label: String, icon: BayIcon, current: Boolean? = null, danger: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val colors = Theme.colors
    val color = when {
        danger -> colors.danger
        current == true -> colors.accent
        current == false -> colors.muted
        else -> colors.foreground
    }
    Column(
        Modifier.weight(1f).heightIn(min = BarSize.height).alpha(if (enabled) 1f else 0.4f).testTag(id)
            .pressFeedback(role = if (current == null) Role.Button else Role.Tab, enabled = enabled, onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = label
                if (current != null) selected = current
            }.padding(horizontal = Space.xxs, vertical = Space.xs),
        verticalArrangement = Arrangement.spacedBy(Space.xxs, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayIconView(icon, size = IconSize.control, color = color)
        val style = TextVariant.CAPTION.style(if (current == true) FontWeight.SemiBold else null, color).copy(textAlign = TextAlign.Center)
        val smallest = (SMALLEST / LocalDensity.current.fontScale).sp
        BasicText(label, style = style, maxLines = 1, autoSize = TextAutoSize.StepBased(minFontSize = smallest, maxFontSize = style.fontSize, stepSize = 0.25.sp))
    }
}

/** The least a word at the foot shrinks to, whatever the phone's text size. */
private const val SMALLEST = 8f

private val EMPTY_ICON = 34.dp

/** What an empty list says: that it's empty, and how things get there. */
@Composable
internal fun EmptyNote(icon: BayIcon, title: String, detail: String?, testID: String, more: @Composable ColumnScope.() -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = Space.xl, vertical = Space.xxl).testTag(testID),
        verticalArrangement = Arrangement.spacedBy(Space.sm),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayIconView(icon, size = EMPTY_ICON, color = Theme.colors.muted)
        BayText(title, Modifier.semantics { heading() }, variant = TextVariant.HEADLINE, textAlign = TextAlign.Center)
        if (detail != null) BayText(detail, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, textAlign = TextAlign.Center)
        more()
    }
}

@Composable
internal fun NoMatches(text: String, testID: String) {
    BayText(
        text,
        Modifier.fillMaxWidth().padding(horizontal = Space.xl, vertical = Space.xxl).testTag(testID).semantics { liveRegion = LiveRegionMode.Polite },
        tone = TextTone.MUTED,
        textAlign = TextAlign.Center,
    )
}
