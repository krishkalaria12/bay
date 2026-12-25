package bay.app.browser

/**
 * What system Back does in the browser, once nothing over it takes Back first: an open sheet, the drawer, Settings and a
 * fullscreen video each answer it themselves while they show.
 */
internal enum class BackStep { SEARCH, TABS, FIND, PICKER, PAGE }

/**
 * The step Back takes, or null when there is nothing to go back to: the system then leaves Bay, with its own animation. A
 * page behind the private lock isn't showing, so Back never moves it.
 */
internal fun backStep(overlay: Overlay, finding: Boolean, picking: Boolean, locked: Boolean, canGoBack: Boolean): BackStep? = when {
    overlay == Overlay.SEARCH -> BackStep.SEARCH
    overlay == Overlay.TABS -> BackStep.TABS
    finding -> BackStep.FIND
    picking -> BackStep.PICKER
    canGoBack && !locked -> BackStep.PAGE
    else -> null
}
