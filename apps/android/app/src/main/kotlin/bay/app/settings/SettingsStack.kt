package bay.app.settings

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.core.SettingsPage

/**
 * The pages open over Settings' index, the one in front last. Where there's room for both ([wide]) the index stays
 * beside them and a page always shows, so there the first page is as far back as it goes.
 */
class SettingsStack {
    var pages by mutableStateOf(emptyList<SettingsPage>())
        private set
    var wide by mutableStateOf(false)

    /** What the page's side shows. */
    val shown: List<SettingsPage> get() = if (wide && pages.isEmpty()) FIRST else pages
    val front: SettingsPage? get() = shown.lastOrNull()

    /** Whether a page is behind the one in front. */
    val goesBack: Boolean get() = shown.size > if (wide) 1 else 0

    /** Opens a page from the one in front. */
    fun push(page: SettingsPage) {
        pages = shown + page
    }

    /** Opens pages from the index or the search, whose way back is their own and not what was open before. */
    fun show(path: List<SettingsPage>) {
        pages = path
    }

    /** Goes a page back; false when there is none, which closes Settings. */
    fun back(): Boolean {
        if (!goesBack) return false
        pages = shown.dropLast(1)
        return true
    }

    private companion object {
        val FIRST = listOf(SettingsPage.GENERAL)
    }
}
