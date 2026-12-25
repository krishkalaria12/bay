package bay.app

import android.app.Activity
import android.app.UiModeManager
import android.content.res.Configuration
import android.os.Build
import bay.core.ThemeChoice

/**
 * Settings › Appearance › Theme, set on the activity's own configuration. Everything that asks whether it's dark then
 * hears Bay's answer, at once and without a restart: Compose, the app's resources, the system's dialogs, and the pages
 * (`prefers-color-scheme`, which the engine's views take from it).
 */
internal class AppTheme(private val activity: Activity) {
    private var choice = ThemeChoice.SYSTEM

    fun choose(theme: ThemeChoice) {
        choice = theme
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // The system keeps it, so Bay's launch screen has the theme too. AUTO takes the choice away again.
            activity.getSystemService(UiModeManager::class.java).setApplicationNightMode(
                when (theme) {
                    ThemeChoice.LIGHT -> UiModeManager.MODE_NIGHT_NO
                    ThemeChoice.DARK -> UiModeManager.MODE_NIGHT_YES
                    ThemeChoice.SYSTEM -> UiModeManager.MODE_NIGHT_AUTO
                },
            )
        } else {
            override()
        }
        paintWindow()
    }

    /** The phone's configuration changed, which takes the choice off the activity's again. */
    fun configurationChanged() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) override()
        paintWindow()
    }

    /** Android 10 and 11 have no theme for one app: the activity's resources take it, and its views are told. */
    @Suppress("DEPRECATION")
    private fun override() {
        val resources = activity.resources
        val phone = activity.applicationContext.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        val night = when (choice) {
            ThemeChoice.LIGHT -> Configuration.UI_MODE_NIGHT_NO
            ThemeChoice.DARK -> Configuration.UI_MODE_NIGHT_YES
            ThemeChoice.SYSTEM -> phone
        }
        if (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == night) return
        val next = Configuration(resources.configuration)
        next.uiMode = next.uiMode and Configuration.UI_MODE_NIGHT_MASK.inv() or night
        resources.updateConfiguration(next, resources.displayMetrics)
        activity.window.decorView.dispatchConfigurationChanged(next)
    }

    /** The window's own ground, seen for a frame while it's resized. */
    private fun paintWindow() = activity.window.setBackgroundDrawableResource(R.color.windowBackground)
}
