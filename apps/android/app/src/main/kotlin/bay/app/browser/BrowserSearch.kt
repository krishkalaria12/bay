package bay.app.browser

import android.content.ClipDescription
import android.os.Build
import android.view.textclassifier.TextClassifier
import bay.app.AppModel
import bay.core.BrowserAction
import bay.core.PasteAction
import bay.core.PinnedSite
import bay.core.classifyPaste
import bay.core.searchUrl

/** One opening of search: what it is for, where it began, and what its field starts with. */
internal data class SearchSession(
    /** For a new tab rather than the tab showing. */
    val inNewTab: Boolean,
    /** The glasses in the field change it. */
    val privately: Boolean,
    val origin: Origin,
    /** The address the field opens with; empty for a new search. */
    val address: String = "",
    /** Words typed before, or the start of a narrower search ("@tabs "). */
    val draft: String = "",
    /** It starts listening as it opens: the widget's microphone (C7). */
    val listening: Boolean = false,
    /** It came up on a new tab swiped in past the last one, which isn't made until the search goes somewhere. */
    val swipedIn: Boolean = false,
    /** Tells one opening from the next; the copy that turns private is still the same one. */
    val id: Any = Any(),
) {
    /** What search came out of, stays over, and goes back to. */
    enum class Origin { PAGE, START, TABS }
}

/** Words typed for a new search that was closed, waiting in case it opens again soon. */
internal class SearchDraft(private val text: String, private val at: Long) {
    fun text(now: Long): String? = text.takeIf { now - at < KEPT_MS }

    private companion object {
        const val KEPT_MS = 60_000L
    }
}

/** The tab view is up, or under a search that began in it. */
internal val BrowserModel.tabsUp: Boolean
    get() = overlay == Overlay.TABS || (overlay == Overlay.SEARCH && searching?.origin == SearchSession.Origin.TABS)

internal fun BrowserModel.search(
    inNewTab: Boolean, privately: Boolean = false, listening: Boolean = false, draft: String? = null, swipedIn: Boolean = false,
) {
    val origin = when {
        swipedIn -> SearchSession.Origin.START
        tabsUp -> SearchSession.Origin.TABS
        hasPage -> SearchSession.Origin.PAGE
        else -> SearchSession.Origin.START
    }
    val address = if (inNewTab) "" else activeTab?.url.orEmpty()
    val hidden = privately || (!inNewTab && inPrivate)
    val waiting = searchDraft?.takeUnless { hidden }?.text(AppModel.now())
    val words = if (address.isEmpty()) draft ?: waiting.orEmpty() else ""
    searching = SearchSession(inNewTab, hidden, origin, address, words, listening, swipedIn)
    overlay = Overlay.SEARCH
}

/** The address tapped: this tab's own, to edit. Going somewhere stays in the tab. */
internal fun BrowserModel.searchFromBar() {
    if (hasPage) countBar(BrowserAction.ADDRESS_EDIT)
    search(inNewTab = false)
}

/** Searches for a new tab, which is made only once the search goes somewhere. */
internal fun BrowserModel.searchNewTab(privately: Boolean = inPrivate) {
    countBar(BrowserAction.NEW_TAB_SEARCH, privately || inPrivate)
    search(inNewTab = true, privately = privately)
}

/** Swiped past the last tab: a new tab's search, over the start page it would open on. */
internal fun BrowserModel.swipedToNewTab() = search(inNewTab = true, privately = inPrivate, swipedIn = true)

/**
 * Closes search without going anywhere, back to what it came out of. What was typed for a new search waits a minute for
 * the next one; nothing typed privately does. A command run from it (`used`) isn't a search given up.
 */
internal fun BrowserModel.dismissSearch(used: Boolean = false) {
    val session = searching?.takeIf { overlay == Overlay.SEARCH } ?: return
    if (session.address.isEmpty()) {
        searchDraft = if (used || searchTyped.isEmpty() || session.privately) null else SearchDraft(searchTyped, AppModel.now())
    } else if (!used) {
        countBar(BrowserAction.ADDRESS_DISMISSED, session.privately || inPrivate)
    }
    overlay = if (session.origin == SearchSession.Origin.TABS) Overlay.TABS else Overlay.NONE
    if (session.swipedIn) tabSwipe.leaveNew()
}

internal fun BrowserModel.open(target: OpenTarget, privately: Boolean) {
    // The tab showing takes the page unless the search was for a new tab, or private mode changed.
    val inNewTab = searching?.inNewTab == true
    leaveSearch()
    when (target) {
        is OpenTarget.Tab -> activate(target.id)
        is OpenTarget.Archived -> restore(target.id)
        is OpenTarget.Url -> {
            val active = activeTab
            if (active != null && (!inNewTab || !hasPage) && active.private == privately) navigate(active.id, target.url)
            else openLeavingBlank(target.url, privately)
        }
    }
}

/** A result in a tab of its own, whatever the search was for. */
internal fun BrowserModel.openBeside(url: String, privately: Boolean, spaceId: String = app.activeSpaceId) {
    leaveSearch()
    if (!privately) selectSpace(spaceId)
    openLeavingBlank(url, privately)
}

/** A pinned tab picked in search: the tab itself, with its page as it was left. */
internal fun BrowserModel.openSearchPin(site: PinnedSite) {
    countBar(BrowserAction.SEARCH_PIN_OPENED)
    leaveSearch()
    openPin(site)
}

/** The empty tab it was opened from goes, on whichever side it is. */
private fun BrowserModel.openLeavingBlank(url: String, privately: Boolean) {
    val blank = activeTab?.id?.takeUnless { hasPage } ?: return openTab(url, privately)
    app.openAcross(BrowserModel.blankTab(app.activeSpaceId, url, privately), blank)
    refreshMounted()
}

/** Search went somewhere: nothing typed waits. */
private fun BrowserModel.leaveSearch() {
    overlay = Overlay.NONE
    searchDraft = null
}

/** Whether there's text to paste. Only its kind is read, which shows the person no "pasted" notice. */
internal val BrowserModel.clipboardHasText: Boolean get() = clipboard?.primaryClipDescription?.hasMimeType("text/*") == true

/** Whether the clipboard holds a link, from Android's own note of what the text is where reading it would be told. */
internal val BrowserModel.clipboardHasLink: Boolean
    get() {
        val kind = clipboard?.primaryClipDescription ?: return false
        if (kind.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST)) return true
        if (!kind.hasMimeType("text/*")) return false
        // Reading it is only told from Android 12 on, which is also where the note began.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return clipboardText?.let(::classifyPaste) is PasteAction.Go
        return kind.classificationStatus == ClipDescription.CLASSIFICATION_COMPLETE &&
            kind.getConfidenceScore(TextClassifier.TYPE_URL) > LINK_SCORE
    }

private const val LINK_SCORE = 0.5f

/** The copied address, or a search for the copied words. */
internal val BrowserModel.clipboardTarget: String?
    get() = when (val action = clipboardText?.let(::classifyPaste)) {
        is PasteAction.Go -> action.url
        is PasteAction.Search -> searchUrl(engine.url, action.query)
        null -> null
    }

/** Goes to what was copied in this tab. */
internal fun BrowserModel.pasteAndGo() {
    val tab = activeTab ?: return
    clipboardTarget?.let { navigate(tab.id, it) }
}
