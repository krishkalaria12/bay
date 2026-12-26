package bay.app.browser

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.text.TextRange
import bay.app.AppModel
import bay.app.Strings
import bay.core.Action
import bay.core.AddressAction
import bay.core.AddressCommand
import bay.core.AddressScope
import bay.core.AddressSearch
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.ScopeKind
import bay.core.SearchPin
import bay.core.SearchScope
import bay.core.Suggestion
import bay.core.SyncedTabMatch
import bay.core.addressFor
import bay.core.parseScopeSuggestions
import bay.core.parseSuggestionsBody
import bay.core.scopeSuggestRequest
import bay.core.scopedSearchUrl
import bay.core.suggestionsRequestUrl
import bay.design.BayIcon
import bay.engine.Engine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.yield

/** What was found for the words in the field. [completion] is what the field fills in after them. */
private class SearchFound(
    val search: AddressSearch, val rows: List<Suggestion> = emptyList(), val completion: String = "", val synced: List<SyncedTabMatch> = emptyList(),
)

/** What the screen shows for [query]: the lines best first, and which of them is [marked] as chosen. */
internal class SearchView(
    val query: String = "", val lines: List<SearchLine> = emptyList(), val rows: List<Suggestion> = emptyList(), val completion: String = "", val marked: Int? = null,
)

/**
 * One search while it is up: the words, the site they search, what they find and where each line goes. `browser` says
 * what the search is for ([SearchSession]); the card draws this.
 */
internal class SearchState(
    val browser: BrowserModel, private val strings: Strings, first: SearchSession, private val scope: CoroutineScope, private val onSettings: () -> Unit,
) {
    private val app = browser.app

    /** What [browser] calls the search, too: only going private changes it. */
    var session by mutableStateOf(first)
        private set
    val privately get() = session.privately

    /** The address opens selected, so typing replaces it. The field keeps the keyboard's edits itself, so none is lost. */
    val field = if (first.address.isEmpty()) TextFieldState(first.draft) else TextFieldState(first.address, TextRange(0, first.address.length))
    val focus = FocusRequester()

    /** The site the field searches, shown as a chip at its start. */
    var site by mutableStateOf<SearchScope?>(null)
        private set

    /** The chip has just arrived: the field shows the site's colour in full for a moment. */
    var flash by mutableStateOf(false)
        private set
    var listening by mutableStateOf(false)
        private set

    /** The line the arrow keys are on. */
    var picked by mutableStateOf<Int?>(null)
        private set
    val pins: List<SearchPin> = if (first.privately) emptyList() else app.store.searchPins(app.activeSpaceId)

    /** The search inside each pin's site, by the pin, where Bay can. */
    val pinSites = mutableStateMapOf<String, SearchScope>()
    private var canPaste by mutableStateOf(false)

    /** The space whose history is about to go, while that is being asked. */
    private var clearing by mutableStateOf<String?>(null)

    /** The other device's tab whose choices are out. */
    private var expanded by mutableStateOf<String?>(null)

    /** No inline completion over an address opened to edit, or straight after deleting. */
    private var suppressed by mutableStateOf(text.isNotEmpty())

    /** The text was just filled in, not typed. */
    private var filling = false

    /** What was last drawn: Go reads it a moment after it's pressed, and the card stays as it was on its way out. */
    var drawn = SearchView()

    private var asked: List<Any?> = emptyList()
    private var answer: SearchFound? = null

    private val remote = TypingFetch<String>(app, scope)
    private val siteResults = TypingFetch<Suggestion>(app, scope)

    val text get() = field.text.toString()

    /** The field still holds the page's address it opened with. */
    val untouched get() = session.address.isNotEmpty() && text == session.address && site == null

    /** Nothing has been asked yet: the field is empty, or still holds the page's address. */
    val resting get() = site == null && clearing == null && (text.isEmpty() || untouched)

    /** The page being edited, or under a new tab's search; only from the same side of Private. */
    private val pageUnder: BrowserTab?
        get() = browser.activeTab?.takeIf { session.origin == SearchSession.Origin.PAGE && it.private == privately && it.url.isNotEmpty() }

    /** The words to come back to if search is closed: not a site's chip, nor a search narrowed to tabs or commands. */
    val typed get() = if (site != null || untouched || text.startsWith("@") || text.startsWith(">")) "" else text

    // What it finds

    /** What to show for the words now, in the room for [fits] rows. */
    fun view(fits: Int): SearchView {
        val found = found()
        val lines = lines(found, fits)
        return SearchView(text, lines, found.rows, found.completion, marked(lines, found))
    }

    /** Finding reads the whole store, so what was found is kept until something it depends on changes. */
    private fun found(): SearchFound {
        val question = listOf(session, text, site, suppressed, clearing != null, remote.items, siteResults.items, pageUnder?.url, app.activeSpaceId, browser.locked)
        answer?.takeIf { asked == question }?.let { return it }
        asked = question
        return find().also { answer = it }
    }

    private fun find(): SearchFound {
        val words = text
        val search = addressSearch(words)
        if (clearing != null) return SearchFound(search)
        val now = AppModel.now().toDouble()
        val inside = site
        val narrow = search.scope != AddressScope.WEB
        val synced = if (!privately && inside == null && (!narrow || search.scope == AddressScope.TABS)) app.syncedTabMatches(search.query) else emptyList()
        if (inside != null) {
            return SearchFound(search, app.store.scopedSuggestions(inside, words, if (privately) emptyList() else siteResults.items, now, privately))
        }
        if (narrow) return SearchFound(search, unlocked(app.store.localSuggestions(search.scope, search.query, privately)), synced = synced)
        val result = app.store.suggestions(
            if (untouched) "" else words, if (search.localOnly) emptyList() else remote.items, pageUnder?.url, now, privately,
        )
        return SearchFound(search, unlocked(result.items), if (suppressed || search.commands.isNotEmpty()) "" else result.completion, synced)
    }

    /** Private tabs are found once Private is unlocked. */
    private fun unlocked(rows: List<Suggestion>) =
        if (privately && browser.locked) rows.filterNot { it is Suggestion.Page && it.tabId != null } else rows

    private fun addressSearch(value: String) = app.store.addressSearch(
        if (site == null && !untouched) value else "", strings.locale, pageUnder != null, browser.readerTab == app.activeTabId, privately,
    )

    private fun fetch() {
        val words = text
        val inside = site
        val asks = app.preferences.searchSuggestions && !privately && words.isNotBlank() && !untouched && !addressSearch(words).localOnly
        siteResults.request(if (asks && inside != null) scopeSuggestRequest(inside, words) else null) { body ->
            inside?.let { parseScopeSuggestions(it, body) }.orEmpty()
        }
        remote.request(if (asks && inside == null) suggestionsRequestUrl(browser.engine, words) else null, ::parseSuggestionsBody)
    }

    /** Everything over the field, best first; [fits] rows of it, unless a search was narrowed down to what is wanted. */
    private fun lines(found: SearchFound, fits: Int): List<SearchLine> {
        clearing?.let { return clearLines(it) }
        val rows = found.rows.mapIndexed { index, row -> SearchLine.Found(row, index) }
        if (resting) return restingLines(rows, fits)
        val search = found.search
        val all = search.commands.map(::commandLine) + matchingSpaces(search).map(::spaceLine) + searchOrder(rows, syncedLines(found.synced))
        return when {
            all.isEmpty() && search.scope != AddressScope.WEB -> listOf(SearchLine.Label("search-no-matches", strings.t("find.noMatches")))
            search.scope != AddressScope.WEB || search.commands.isNotEmpty() || expanded != null -> all
            else -> all.take(fits)
        }
    }

    /** Before anything is typed: the page, what was copied, and recent pages as far as there's room. */
    private fun restingLines(recent: List<SearchLine>, fits: Int): List<SearchLine> {
        val first = listOfNotNull(
            pageUnder?.takeIf { untouched }?.let { SearchLine.Page(it) },
            SearchLine.Act("search-paste", BayIcon.PASTE, strings.t("search.pasteAndGo")) {
                browser.clipboardTarget?.let { open(OpenTarget.Url(it)) }
            }.takeIf { canPaste },
        )
        if (privately) return first + SearchLine.Label("private-notice", strings.t("private.notice"))
        val shown = recent.take((fits - first.size).coerceAtLeast(0))
        return if (shown.isEmpty()) first else first + shown + SearchLine.Label("search-recent", strings.t("start.recent"))
    }

    private fun commandLine(command: AddressCommand) = SearchLine.Act(
        "search-command-${command.keyword.replace(' ', '-')}", command.action.icon, command.title,
        if (command.keyword.startsWith("@")) command.keyword else "> " + command.keyword,
    ) { run(command) }

    private fun matchingSpaces(search: AddressSearch): List<BrowserSpace> = if (search.scope != AddressScope.SPACES) emptyList() else app.spaces.filter {
        search.query.isEmpty() || spaceName(it, strings).contains(search.query, ignoreCase = true)
    }

    private fun spaceLine(space: BrowserSpace) =
        SearchLine.Act("search-space-${space.id}", BayIcon.TABS, strings.t("tabs.switchSpace", mapOf("name" to spaceName(space, strings)))) { goTo(space) }

    private fun goTo(space: BrowserSpace) {
        browser.dismissSearch(used = true)
        browser.switchSpace(space.id)
    }

    /** Tabs open on other devices. One open on several, or read part of the way, offers its choices over it. */
    private fun syncedLines(matches: List<SyncedTabMatch>): List<SearchLine> {
        if (matches.isEmpty()) return emptyList()
        val lines = matches.flatMapIndexed { index, match ->
            val first = match.sources.first()
            val choices = match.sources.size > 1 || first.percent > 0
            val id = "synced-tab-$index"
            val line = SearchLine.Act(id, BayIcon.SYNC, match.title, match.where) {
                if (choices) expanded = match.url.takeIf { it != expanded } else openSynced(match, 0)
            }
            listOf(line) + if (choices && expanded == match.url) sourceLines(match, id) else emptyList()
        }
        return lines + SearchLine.Label("synced-tabs", strings.t("search.otherDevices"))
    }

    private fun sourceLines(match: SyncedTabMatch, tab: String): List<SearchLine> = match.sources.flatMapIndexed { index, source ->
        val id = "$tab-$index"
        listOfNotNull(
            SearchLine.Act(id, BayIcon.LINK, strings.t("search.openSynced", mapOf("device" to source.name)), source.age) { openSynced(match, index) },
            SearchLine.Act("$id-resume", BayIcon.READER, strings.t("search.resumeSynced", mapOf("percent" to "${source.percent}")), source.name) {
                openSynced(match, index, resume = true)
            }.takeIf { source.percent > 0 },
        )
    }

    private fun openSynced(match: SyncedTabMatch, source: Int, resume: Boolean = false) = browser.openSyncedTab(match, match.sources[source], resume)

    private fun clearLines(space: String) = listOf(
        SearchLine.Act("search-clear-cancel", BayIcon.BACK, strings.t("history.keep")) {
            clearing = null
            focus.requestFocus()
        },
        SearchLine.Act("search-clear-confirm", BayIcon.DELETE, strings.t("history.clearAll"), strings.t("history.clearAll.detail"), destructive = true) {
            if (!privately && app.activeSpaceId == space) {
                browser.dismissSearch(used = true)
                app.dispatch(Action.ClearHistory(space))
            }
        },
    )

    // Keys

    fun pick(up: Boolean) {
        picked = movedLine(picked, up, drawn.lines.map { it.opens })
    }

    /** The line drawn as chosen: the arrow keys', else the best match when it is what Go opens. */
    private fun marked(lines: List<SearchLine>, found: SearchFound): Int? {
        picked?.let { return it }
        val best = (lines.firstOrNull() as? SearchLine.Found)?.row?.takeUnless { resting } ?: return null
        return 0.takeIf { found.completion.isNotEmpty() || best is Suggestion.Search || best is Suggestion.Calc }
    }

    // The words

    /** Follows a change to the field's words from [before]. */
    fun changed(before: String) {
        val next = text
        // A filled-in row keeps completion off until the next keystroke.
        suppressed = filling || next.length < before.length
        filling = false
        startOver()
        // A space after a site's keyword or name ("yt ", "imdb ", "!w ") turns the field into its chip.
        if (site == null && next.endsWith(" ") && !next.dropLast(1).contains(' ')) {
            val search = addressSearch(next)
            val named = if (search.scope == AddressScope.WEB && search.commands.isEmpty()) app.store.searchScope(next.dropLast(1)) else null
            if (named != null && (!privately || (named.engineId != "opensearch" && named.kind != ScopeKind.HISTORY))) return enter(named)
        }
        fetch()
    }

    /** What was chosen or asked for the words before goes with them. */
    private fun startOver() {
        clearing = null
        expanded = null
        picked = null
    }

    /** The search went private, or came back from it; or it has just begun. */
    fun sideChanged() {
        startOver()
        fetch()
    }

    fun togglePrivate() {
        session = session.copy(privately = !privately)
        browser.searching = session
    }

    fun fill(next: String) {
        filling = next != text
        field.setTextAndPlaceCursorAtEnd(next)
        focus.requestFocus()
    }

    fun enter(next: SearchScope) {
        site = next
        startOver()
        fill("")
        fetch()
        flash = true
        scope.launch {
            // One frame in full colour, which then fades.
            delay(16)
            flash = false
        }
    }

    fun leaveSite() {
        site = null
        startOver()
        fetch()
        focus.requestFocus()
    }

    /** Voice search (B16): the engine listens once, and what it hears replaces the field, like a paste. */
    fun listen() {
        if (listening) return
        listening = true
        scope.launch {
            val heard = Engine.listen()
            listening = false
            if (!heard.isNullOrEmpty() && browser.overlay == Overlay.SEARCH) fill(heard)
        }
    }

    fun lookAtClipboard() {
        canPaste = browser.clipboardHasLink
    }

    /** Naming each pin's site reads the whole store, so it waits until the sheet is up. */
    suspend fun findPinSites() {
        delay(SearchSheet.LEAVING_MS)
        for (pin in pins) {
            app.store.searchScope(hostOf(pin.site.url))?.takeIf { it.kind != ScopeKind.HISTORY }?.let { pinSites[pin.site.id] = it }
            yield()
        }
    }

    // Going somewhere

    fun open(target: OpenTarget) = browser.open(target, privately)

    fun choose(row: Suggestion) {
        val place = (row as? Suggestion.Page)?.takeIf { it.tabId == null && it.cleanedId == null }?.location
        when {
            row is Suggestion.Scope -> enter(row.scope)
            // A bookmark from another space opens in that space.
            place != null && place.spaceId != app.activeSpaceId -> {
                browser.selectSpace(place.spaceId)
                open(OpenTarget.Url(row.url))
            }
            else -> {
                if (row is Suggestion.Search) countSiteSearch()
                open(targetFor(row))
            }
        }
    }

    fun openNew(row: Suggestion) {
        when (val target = targetFor(row)) {
            is OpenTarget.Archived -> open(target)
            is OpenTarget.Url -> browser.openBeside(target.url, privately)
            is OpenTarget.Tab -> app.allTabs.firstOrNull { it.id == target.id && it.private == privately }
                ?.let { browser.openBeside(it.url, privately, it.spaceId) }
        }
    }

    /** Whether a pin's site can load in the tab showing instead of its own; a search for a new tab has no such tab. */
    val opensHere get() = !session.inNewTab

    fun go() {
        scope.launch {
            // A hardware or injected Enter can arrive before the keyboard's last edits do, so Go reads the field once it
            // has gone a moment without one.
            var words = text
            for (wait in 1..GO_SETTLE_WAITS) {
                delay(GO_SETTLE_MS)
                if (text == words) break
                words = text
            }
            if (browser.overlay == Overlay.SEARCH) submit(words)
        }
    }

    private fun submit(words: String) {
        // A line the arrow keys are on goes first; the lines count only while they are for these words.
        val current = drawn.takeIf { it.query == words }
        when (val line = picked?.let { current?.lines?.getOrNull(it) }) {
            is SearchLine.Found -> return choose(line.row)
            is SearchLine.Act -> return line.run()
            is SearchLine.Page, is SearchLine.Label, null -> Unit
        }
        val inside = site
        val first = current?.rows?.firstOrNull()
        val search = addressSearch(words)
        when {
            clearing != null -> Unit
            inside != null -> {
                countSiteSearch()
                open(OpenTarget.Url(scopedSearchUrl(inside, words, browser.engine.url)))
            }
            search.scope != AddressScope.WEB -> submitNarrowed(search, first)
            !current?.completion.isNullOrEmpty() && first != null -> open(targetFor(first))
            // A bang ("font !w") goes where its row says.
            first is Suggestion.Search && !first.suggested && first.engine != browser.engine.name && words.contains('!') -> open(OpenTarget.Url(first.url))
            else -> addressFor(words, browser.engine)?.let { open(OpenTarget.Url(it)) }
        }
    }

    private fun submitNarrowed(search: AddressSearch, first: Suggestion?) {
        val command = search.commands.firstOrNull()
        if (search.query.isNotEmpty() && command != null) return run(command)
        if (first != null) return choose(first)
        matchingSpaces(search).firstOrNull()?.let(::goTo) ?: focus.requestFocus()
    }

    private fun run(command: AddressCommand) {
        if (!privately) app.telemetry.browserAction(BrowserAction.COMMAND_RUN, AppModel.now())
        when (command.action) {
            AddressAction.SEARCH_TABS, AddressAction.SEARCH_HISTORY, AddressAction.SEARCH_SPACES -> fill(command.keyword + " ")
            AddressAction.COMMANDS -> fill(">")
            AddressAction.CLEAR_HISTORY -> clearing = app.activeSpaceId
            AddressAction.DOWNLOADS -> leaveFor { browser.openLibrary(LibraryPart.DOWNLOADS) }
            AddressAction.HISTORY -> leaveFor { browser.openLibrary(LibraryPart.HISTORY) }
            AddressAction.SETTINGS -> leaveFor(onSettings)
            AddressAction.BOOKMARKS -> leaveFor { browser.openLibrary() }
            AddressAction.READER -> leaveFor(browser::openReader)
            AddressAction.TRANSLATE -> leaveFor(browser::translate)
            AddressAction.FIND -> leaveFor(browser::startFind)
            AddressAction.SITE_SETTINGS -> leaveFor { browser.panel = Panel.SITE_SETTINGS }
            AddressAction.COPY_LINK -> leaveFor(browser::copyLink)
            AddressAction.SHARE -> leaveFor(browser::share)
        }
    }

    fun leaveFor(next: () -> Unit) {
        browser.dismissSearch(used = true)
        next()
    }

    private fun countSiteSearch() {
        if (!privately && site?.engineId == "opensearch" && text.isNotBlank()) {
            app.telemetry.browserAction(BrowserAction.SITE_SEARCH_USED, AppModel.now())
        }
    }

    private companion object {
        /** How long the field has to be still before Go reads it, and how many times it waits for that. */
        const val GO_SETTLE_MS = 80L
        const val GO_SETTLE_WAITS = 10
    }
}

private fun targetFor(row: Suggestion): OpenTarget = when (row) {
    is Suggestion.Page -> row.tabId?.let { OpenTarget.Tab(it) } ?: row.cleanedId?.let { OpenTarget.Archived(it) } ?: OpenTarget.Url(row.url)
    is Suggestion.Search -> OpenTarget.Url(row.url)
    is Suggestion.Calc -> OpenTarget.Url(row.url)
    is Suggestion.Result -> OpenTarget.Url(row.url)
    is Suggestion.Scope -> OpenTarget.Url(row.scope.home)
    is Suggestion.Emoji, is Suggestion.Create -> OpenTarget.Url("")
}

private val AddressAction.icon: BayIcon
    get() = when (this) {
        AddressAction.DOWNLOADS -> BayIcon.DOWNLOAD
        AddressAction.READER -> BayIcon.READER
        AddressAction.TRANSLATE -> BayIcon.TRANSLATE
        AddressAction.BOOKMARKS -> BayIcon.BOOKMARK
        AddressAction.HISTORY, AddressAction.SEARCH_HISTORY -> BayIcon.HISTORY
        AddressAction.SETTINGS -> BayIcon.SETTINGS
        AddressAction.FIND -> BayIcon.FIND
        AddressAction.SITE_SETTINGS -> BayIcon.TUNE
        AddressAction.COPY_LINK -> BayIcon.LINK
        AddressAction.SHARE -> BayIcon.SHARE
        AddressAction.CLEAR_HISTORY -> BayIcon.DELETE
        AddressAction.SEARCH_TABS -> BayIcon.TABS
        AddressAction.SEARCH_SPACES -> BayIcon.GLOBE
        AddressAction.COMMANDS -> BayIcon.TOOLS
    }
