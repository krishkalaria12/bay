package bay.design

import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/** What stands beside the screen in landscape: the navigation buttons on one side, the camera's cutout on the other. */
val WindowInsets.Companion.besideScreen: WindowInsets
    @Composable get() = WindowInsets.navigationBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal)

/** Keeps clear of the navigation buttons and the camera's cutout beside the screen. Nothing in portrait. */
@Composable
fun Modifier.clearOfSides(): Modifier = windowInsetsPadding(WindowInsets.besideScreen)
