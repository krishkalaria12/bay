package bay.app.browser

import android.view.KeyEvent
import android.view.KeyboardShortcutInfo
import bay.app.Strings
import bay.core.BrowserTab
import bay.engine.FindDirection

/** Keys pressed together. */
internal data class Chord(val key: Int, val ctrl: Boolean = true, val shift: Boolean = false, val alt: Boolean = false) {
    val modifiers: Int
        get() = (if (ctrl) KeyEvent.META_CTRL_ON else 0) or (if (shift) KeyEvent.META_SHIFT_ON else 0) or (if (alt) KeyEvent.META_ALT_ON else 0)
}

/** What a keyboard's keys do in the browser, in the order the system's list of shortcuts shows them. */
internal enum class BrowserKey(val title: String, val chord: Chord, val also: List<Chord> = emptyList(), val repeats: Boolean = false) {
    ADDRESS("keys.address", Chord(KeyEvent.KEYCODE_L)),
    NEW_TAB("bar.newTab", Chord(KeyEvent.KEYCODE_T)),
    NEW_PRIVATE_TAB("bar.newPrivateTab", Chord(KeyEvent.KEYCODE_N, shift = true)),
    CLOSE_TAB("pin.close", Chord(KeyEvent.KEYCODE_W)),
    REOPEN_TAB("bar.reopenTab", Chord(KeyEvent.KEYCODE_T, shift = true)),
    TABS("keys.tabs", Chord(KeyEvent.KEYCODE_BACKSLASH, shift = true)),
    NEXT_TAB("bar.nextTab", Chord(KeyEvent.KEYCODE_TAB), repeats = true),
    PREVIOUS_TAB("bar.previousTab", Chord(KeyEvent.KEYCODE_TAB, shift = true), repeats = true),
    LAST_TAB("keys.lastTab", Chord(KeyEvent.KEYCODE_9)),
    NEXT_SPACE("keys.nextSpace", Chord(KeyEvent.KEYCODE_DPAD_RIGHT, alt = true)),
    PREVIOUS_SPACE("keys.previousSpace", Chord(KeyEvent.KEYCODE_DPAD_LEFT, alt = true)),
    BACK("pageMenu.back", Chord(KeyEvent.KEYCODE_LEFT_BRACKET), listOf(Chord(KeyEvent.KEYCODE_DPAD_LEFT, ctrl = false, alt = true))),
    FORWARD("pageMenu.forward", Chord(KeyEvent.KEYCODE_RIGHT_BRACKET), listOf(Chord(KeyEvent.KEYCODE_DPAD_RIGHT, ctrl = false, alt = true))),
    RELOAD("pageMenu.reload", Chord(KeyEvent.KEYCODE_R), listOf(Chord(KeyEvent.KEYCODE_F5, ctrl = false))),
    STOP("pageMenu.stop", Chord(KeyEvent.KEYCODE_PERIOD)),
    FIND("find.placeholder", Chord(KeyEvent.KEYCODE_F)),
    FIND_NEXT("find.next", Chord(KeyEvent.KEYCODE_G), repeats = true),
    FIND_PREVIOUS("find.previous", Chord(KeyEvent.KEYCODE_G, shift = true), repeats = true),
    ZOOM_IN(
        "settings.zoom.in", Chord(KeyEvent.KEYCODE_EQUALS),
        listOf(Chord(KeyEvent.KEYCODE_EQUALS, shift = true), Chord(KeyEvent.KEYCODE_PLUS), Chord(KeyEvent.KEYCODE_PLUS, shift = true), Chord(KeyEvent.KEYCODE_NUMPAD_ADD)),
        repeats = true,
    ),
    ZOOM_OUT("settings.zoom.out", Chord(KeyEvent.KEYCODE_MINUS), listOf(Chord(KeyEvent.KEYCODE_NUMPAD_SUBTRACT)), repeats = true),
    ZOOM_RESET("settings.zoom.reset", Chord(KeyEvent.KEYCODE_0)),
    READER("pageMenu.showReader", Chord(KeyEvent.KEYCODE_R, shift = true)),
    SAVE("keys.save", Chord(KeyEvent.KEYCODE_D)),
    // Ctrl+Y is Redo in a page's own fields.
    HISTORY("history.title", Chord(KeyEvent.KEYCODE_H)),
    BOOKMARKS("bookmarks.title", Chord(KeyEvent.KEYCODE_O, shift = true)),
    DOWNLOADS("downloads.title", Chord(KeyEvent.KEYCODE_J)),
    SETTINGS("settings.title", Chord(KeyEvent.KEYCODE_COMMA)),
}

/** What a press means: one of the browser's keys, or a tab by its number from 1. */
internal sealed interface KeyPress {
    data class Browser(val key: BrowserKey) : KeyPress
    data class Tab(val number: Int) : KeyPress
}

private const val NUMBERED_TABS = 8
private val byChord = BrowserKey.entries.flatMap { key -> (key.also + key.chord).map { it to key } }.toMap()

/** Held down, only the keys that step go on. */
internal fun keyPress(chord: Chord, held: Boolean = false): KeyPress? {
    val number = chord.key - KeyEvent.KEYCODE_0
    if (!held && number in 1..NUMBERED_TABS && chord == Chord(chord.key)) return KeyPress.Tab(number)
    return byChord[chord]?.takeIf { it.repeats || !held }?.let(KeyPress::Browser)
}

/** Every key and what it does, for the system's list of shortcuts. */
internal fun browserShortcuts(strings: Strings): List<KeyboardShortcutInfo> {
    val keys = BrowserKey.entries.map { KeyboardShortcutInfo(strings.t(it.title), it.chord.key, it.chord.modifiers) }
    val tabs = (1..NUMBERED_TABS).map {
        KeyboardShortcutInfo(strings.t("keys.tab", mapOf("number" to "$it")), KeyEvent.KEYCODE_0 + it, KeyEvent.META_CTRL_ON)
    }
    val last = BrowserKey.LAST_TAB.ordinal
    return keys.take(last) + tabs + keys.drop(last)
}

/** Whether something of Bay's is open over the page, for Esc to close. */
internal val BrowserModel.escapes: Boolean
    get() = sheetOpen || drawerOpen || holdMenu.open || find != null || picking != null || overlay != Overlay.NONE

/** Does what [press] means, or answers false where it means nothing now and the page can have it. */
internal fun BrowserModel.press(press: KeyPress): Boolean {
    // Under Settings, a sheet or the Library the browser is out of reach, and a locked Private gives nothing away.
    if (covered || sheetOpen || drawerOpen || tabChoicesLocked) return false
    return when (press) {
        is KeyPress.Tab -> goToTab(app.tabs.getOrNull(press.number - 1))
        is KeyPress.Browser -> browserKey(press.key) || (overlay == Overlay.NONE && hasPage && pageKey(press.key))
    }
}

private fun BrowserModel.browserKey(key: BrowserKey): Boolean {
    when (key) {
        BrowserKey.ADDRESS -> if (overlay != Overlay.SEARCH) searchFromBar()
        BrowserKey.NEW_TAB -> searchNewTab()
        BrowserKey.NEW_PRIVATE_TAB -> searchNewTab(privately = true)
        BrowserKey.CLOSE_TAB -> if (overlay == Overlay.SEARCH) dismissSearch() else activeTab?.let {
            if (it.private) discard(it.id) else archive(it.id)
        }
        BrowserKey.REOPEN_TAB -> if (!inPrivate && canReopen) reopenClosed()
        BrowserKey.TABS -> when (overlay) {
            Overlay.TABS -> leaveTabs()
            Overlay.SEARCH -> dismissSearch()
            Overlay.NONE -> tapTabs()
        }
        BrowserKey.NEXT_TAB -> stepTab(1)
        BrowserKey.PREVIOUS_TAB -> stepTab(-1)
        BrowserKey.LAST_TAB -> goToTab(app.tabs.lastOrNull())
        BrowserKey.NEXT_SPACE -> stepSpace(1)
        BrowserKey.PREVIOUS_SPACE -> stepSpace(-1)
        BrowserKey.HISTORY -> showLibrary(LibraryPart.HISTORY)
        BrowserKey.BOOKMARKS -> showLibrary(LibraryPart.BOOKMARKS)
        BrowserKey.DOWNLOADS -> showLibrary(LibraryPart.DOWNLOADS)
        BrowserKey.SETTINGS -> openSettings(emptyList())
        else -> return false
    }
    return true
}

/** Let the drawer take focus and handle Escape, even when the address field was active. */
private fun BrowserModel.showLibrary(part: LibraryPart) {
    if (overlay == Overlay.SEARCH) dismissSearch()
    openLibrary(part)
}

private fun BrowserModel.pageKey(key: BrowserKey): Boolean {
    when (key) {
        BrowserKey.BACK -> goBack()
        BrowserKey.FORWARD -> goForward()
        BrowserKey.RELOAD -> reload()
        BrowserKey.STOP -> stop()
        BrowserKey.FIND -> startFind()
        BrowserKey.FIND_NEXT -> if (find == null) startFind() else findStep(FindDirection.NEXT)
        BrowserKey.FIND_PREVIOUS -> if (find == null) startFind() else findStep(FindDirection.PREVIOUS)
        BrowserKey.ZOOM_IN -> stepZoom(1)
        BrowserKey.ZOOM_OUT -> stepZoom(-1)
        BrowserKey.ZOOM_RESET -> setZoom(app.preferences.textSize.toInt())
        BrowserKey.READER -> openReader()
        BrowserKey.SAVE -> if (isBookmarked) panel = Panel.SAVE else toggleBookmark()
        else -> return false
    }
    return true
}

/** The tab [step] places on, and past the last one the first again. */
private fun BrowserModel.stepTab(step: Int) {
    goToTab(tabSwipe.beside(step) ?: if (step > 0) app.tabs.firstOrNull() else app.tabs.lastOrNull())
}

private fun BrowserModel.goToTab(tab: BrowserTab?): Boolean {
    if (tab == null) return false
    if (tab.id == app.activeTabId && overlay == Overlay.NONE) return true
    if (overlay == Overlay.NONE) {
        capture(app.activeTabId)
        if (tab.url.isNotEmpty() && tab.snapshot != null) tabSwipe.cover(tab)
    }
    activate(tab.id)
    return true
}

private fun BrowserModel.stepSpace(step: Int) {
    if (inPrivate) return
    val here = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
    app.spaces.getOrNull(here + step)?.let { switchSpace(it.id) }
}
