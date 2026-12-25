package bay.app

import android.app.Activity
import android.app.UiModeManager
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.tappableElement
import androidx.compose.foundation.layout.windowInsetsBottomHeight
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.core.view.WindowCompat
import bay.app.browser.BrowserModel
import bay.app.browser.Overlay
import bay.app.browser.inPrivate
import bay.core.ThemeChoice
import bay.design.Paint

/** Dark icons read on anything lighter than this; white ones keep 3:1 up to it. */
private const val LIGHT_GROUND = 0.3f

internal fun Color.isLight() = luminance() > LIGHT_GROUND

/** What shows behind the status bar and the navigation buttons: light, or dark, or whatever scrolls by. */
private class Grounds(val topLight: Boolean, val bottomLight: Boolean, val bottomMixed: Boolean)

@Composable
private fun grounds(browser: BrowserModel): Grounds {
    val system = isSystemInDarkTheme()
    // Private is dark in both themes; Settings opened from it keeps the phone's.
    val dark = system || browser.inPrivate
    val wallpaper = !browser.inPrivate && !(browser.app.wallpaperDark ?: dark)
    val page = browser.pageShows
    val top = when {
        // The Library dims the whole screen, status bar included, in any theme.
        browser.drawerOpen -> false
        page -> browser.topColor?.isLight() ?: !dark
        browser.covered -> !system
        else -> wallpaper
    }
    val bottom = when {
        // The Library, sheets and Settings reach the screen's foot in the theme's own colours.
        browser.covered -> !system
        browser.drawerOpen || browser.sheetOpen -> !dark
        browser.overlay == Overlay.SEARCH -> !system && browser.searching?.privately != true
        page -> browser.bottomColor?.isLight() ?: !dark
        else -> wallpaper
    }
    // The tab view's cards and Settings' rows scroll under the buttons; a sheet ends its rows above them.
    val scrolls = !browser.drawerOpen && !browser.sheetOpen && (browser.covered || browser.overlay == Overlay.TABS)
    return Grounds(top, bottom, scrolls)
}

/**
 * The system bars' icons, readable on what is behind them: dark over a light colour, light over a dark one. Drawn over
 * the whole app, for the cases an icon colour alone can't answer ([ButtonShade]).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SystemBars(browser: BrowserModel, modifier: Modifier) {
    // Read so the icons are set again with each configuration: edge to edge sets its own then (MainActivity).
    LocalConfiguration.current
    val grounds = grounds(browser)
    val buttons = WindowInsets.tappableElement.getBottom(LocalDensity.current) > 0
    val darkIcons = (if (buttons) fixedButtonsDark(browser.app.preferences.theme) else null) ?: grounds.bottomLight
    val view = LocalView.current
    SideEffect {
        val window = (view.context as? Activity)?.window ?: return@SideEffect
        WindowCompat.getInsetsController(window, view).apply {
            isAppearanceLightStatusBars = grounds.topLight
            isAppearanceLightNavigationBars = darkIcons
        }
    }
    if (buttons && (grounds.bottomMixed || darkIcons != grounds.bottomLight)) ButtonShade(Paint.ground(dark = !darkIcons), modifier)
}

/**
 * Whether the three navigation buttons are dark whatever Bay asks for, or null when they follow what Bay asks. Since
 * Android 15 the launcher draws them, and Android's own keeps them dark while the phone's theme is light and pale while
 * it's dark. A phone that changes its theme by the clock only says which it has now through Bay's own, so not when Bay
 * has a theme of its own (Settings › Appearance): the buttons are then taken to follow.
 */
@Composable
private fun fixedButtonsDark(theme: ThemeChoice): Boolean? {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) return null
    val dark = isSystemInDarkTheme()
    // With a theme of its own Bay doesn't hear of the phone's changing, so it asks again on the way back to it.
    LocalWindowInfo.current.isWindowFocused
    return when (LocalContext.current.getSystemService(UiModeManager::class.java).nightMode) {
        UiModeManager.MODE_NIGHT_NO -> true
        UiModeManager.MODE_NIGHT_YES -> false
        else -> if (theme == ThemeChoice.SYSTEM) !dark else null
    }
}

/** A shade behind the navigation buttons. It eases in from its top, so it has no edge, and is full behind the buttons. */
@Composable
private fun ButtonShade(color: Color, modifier: Modifier) {
    val brush = remember(color) {
        Brush.verticalGradient(
            0f to color.copy(alpha = 0f), 0.12f to color.copy(alpha = 0.04f), 0.25f to color.copy(alpha = 0.22f),
            0.38f to color.copy(alpha = 0.46f), 0.52f to color.copy(alpha = 0.6f), 1f to color.copy(alpha = 0.68f),
        )
    }
    Box(modifier.fillMaxWidth().windowInsetsBottomHeight(WindowInsets.navigationBars).background(brush))
}
