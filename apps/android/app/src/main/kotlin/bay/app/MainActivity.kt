package bay.app

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Bundle
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.Menu
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.core.content.ContextCompat
import bay.app.browser.BrowserModel
import bay.app.browser.BrowserScreen
import bay.app.browser.Chord
import bay.app.browser.ListPanels
import bay.app.browser.Overlay
import bay.app.browser.PrivateCover
import bay.app.browser.appLeft
import bay.app.browser.browserShortcuts
import bay.app.browser.dispose
import bay.app.browser.escapes
import bay.app.browser.keyPress
import bay.app.browser.openIncoming
import bay.app.browser.press
import bay.app.browser.privateShowing
import bay.app.browser.returnToPreviews
import bay.app.browser.sweepClosedTabs
import bay.app.browser.search
import bay.app.settings.SettingsModel
import bay.app.settings.SettingsScreen
import bay.app.welcome.FirstRunScreen
import bay.core.Action
import bay.core.PreferencesUpdate
import bay.core.importedTabs
import bay.core.incomingLink
import bay.design.BayTheme
import bay.engine.Engine
import bay.engine.EngineHost
import java.util.UUID
import kotlinx.coroutines.flow.drop

class MainActivity : ComponentActivity(), EngineHost {
    private lateinit var model: AppModel
    internal lateinit var browser: BrowserModel
        private set
    private lateinit var settings: SettingsModel
    private val theme by lazy { AppTheme(this) }
    private var launched = false

    /** A link or `bay://` command that came in, waiting until the browser shows (past the welcome) to open. */
    private var incoming: String? = null

    /** The page's permission request waiting on the system's answer (one at a time, as the system asks). */
    private var permissionsAnswered: (() -> Unit)? = null
    private val permissionRequest = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        permissionsAnswered?.invoke()
        permissionsAnswered = null
    }

    override val currentActivity: Activity get() = this

    override fun hasPermission(permission: String) =
        ContextCompat.checkSelfPermission(this, permission) == PackageManager.PERMISSION_GRANTED

    override fun requestPermissions(permissions: Array<String>, done: () -> Unit) {
        permissionsAnswered?.invoke()
        permissionsAnswered = done
        permissionRequest.launch(permissions)
    }

    @Deprecated("The engine's pickers and voice search still start activities for a result.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        Engine.deliverActivityResult(requestCode, resultCode, data)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Engine.host = this
        // SystemBars keeps the navigation buttons readable. An automatic style lays an opaque strip under them instead.
        enableEdgeToEdge(navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        val strings = Strings(applicationContext)
        model = AppModel(applicationContext, strings.t("sync.bar"))
        browser = BrowserModel(this, model, strings)
        settings = SettingsModel(applicationContext, model, browser, strings)
        theme.choose(model.preferences.theme)
        // Brought back after the system let it go, the activity has its launch intent again: answered the first time.
        if (savedInstanceState == null) receive(intent)
        setContent {
            LaunchedEffect(model.syncView, model.spaces, strings.locale) {
                model.publishWidgetTabs(applicationContext, strings)
            }
            // No picture in recents while something private is on screen. Recents shows Bay live at first, with Bay still
            // resumed but no longer focused: the private cover stands in for the screen then.
            val hidden = browser.privateShowing
            LaunchedEffect(hidden) { hideFromRecents(hidden) }
            LaunchedEffect(Unit) { snapshotFlow { model.preferences.theme }.drop(1).collect(theme::choose) }
            val focused = LocalWindowInfo.current.isWindowFocused
            BayTheme(dark = isSystemInDarkTheme()) {
                Box(Modifier.semantics { testTagsAsResourceId = true }) {
                    BrowserScreen(browser, strings, onSettings = settings::open)
                    SettingsScreen(settings)
                    ListPanels(browser, strings)
                    // The first run, until it's done; Settings › General › Show welcome again brings it back.
                    if (!model.preferences.welcomed) {
                        // The browser underneath steps out of TalkBack's way while the welcome is up.
                        DisposableEffect(Unit) {
                            settings.close()
                            browser.covered = true
                            onDispose { browser.covered = settings.visible }
                        }
                        FirstRunScreen(model, strings, isSystemInDarkTheme()) { openField ->
                            model.dispatch(Action.Preferences(PreferencesUpdate(welcomed = true)))
                            // Skipped early: the plate hands over to the real field.
                            if (openField) browser.search(inNewTab = false)
                            openIncoming(welcomed = true)
                        }
                    }
                    SystemBars(browser, Modifier.align(Alignment.BottomCenter))
                    if (hidden && !focused) PrivateCover()
                }
            }
        }
        window.decorView.announceContentChangesToUiAutomator()
    }

    /**
     * Recents shows Bay blank while something private is on screen, as Chrome's Incognito does. Only the secure flag
     * covers the live screen recents shows on the way in (setRecentsScreenshotEnabled covers just the saved picture), so
     * screenshots are off meanwhile too.
     */
    private fun hideFromRecents(hide: Boolean) {
        if (hide) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE) else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    /** The key a shortcut took on its way down, whose way up the page isn't told about either. */
    private var takenKey: Int? = null

    // The activity class keeps its own override to its library, but this one is Android's.
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_UP && event.keyCode == takenKey) {
            takenKey = null
            return true
        }
        if (event.action != KeyEvent.ACTION_DOWN || !takes(event)) return super.dispatchKeyEvent(event)
        takenKey = event.keyCode
        return true
    }

    private fun takes(event: KeyEvent): Boolean {
        if (!model.preferences.welcomed) return false
        val chord = Chord(event.keyCode, event.isCtrlPressed, event.isShiftPressed, event.isAltPressed)
        // Esc closes what Bay has open; over a page alone it's the page's.
        if (chord == Chord(KeyEvent.KEYCODE_ESCAPE, ctrl = false) && event.repeatCount == 0 && (settings.visible || browser.escapes)) {
            onBackPressedDispatcher.onBackPressed()
            return true
        }
        return keyPress(chord, held = event.repeatCount > 0)?.let(browser::press) == true
    }

    /** What the system's list of shortcuts (Meta + /) shows for Bay. */
    override fun onProvideKeyboardShortcuts(data: MutableList<KeyboardShortcutGroup>, menu: Menu?, deviceId: Int) {
        super.onProvideKeyboardShortcuts(data, menu, deviceId)
        data += KeyboardShortcutGroup(applicationInfo.loadLabel(packageManager), browserShortcuts(browser.strings))
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        theme.configurationChanged()
    }

    override fun onStart() {
        super.onStart()
        if (!BuildConfig.BAY_LAB) {
            model.startSyncing()
            model.refreshBangs()
        }
        if (launched) cameBack() else launch()
        browser.returnToPreviews()
    }

    /**
     * Bay opens ready to type (C1): the search card comes up as it starts, over a fresh start page after a long time
     * away. Not on the run that shows the welcome, which ends on the field itself when it's skipped.
     */
    private fun launch() {
        launched = true
        browser.sweepClosedTabs()
        val opened = model.store.startFresh(AppModel.now(), UUID.randomUUID().toString())
        if (!model.preferences.welcomed || !model.preferences.openSearchOnLaunch) return
        // Over a page, a new search starts a new tab and leaves the page as it was.
        browser.search(inNewTab = !opened && browser.activeTab?.url?.isNotEmpty() == true)
    }

    /** Back in front: a fresh start page after a long time away, ready to type too. */
    private fun cameBack() {
        if (!model.preferences.welcomed || browser.privateShowing || !model.store.startFresh(AppModel.now(), UUID.randomUUID().toString())) return
        browser.overlay = Overlay.NONE
        browser.panel = null
        settings.close()
        if (model.preferences.openSearchOnLaunch) browser.search(inNewTab = false)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receive(intent)
    }

    override fun onResume() {
        super.onResume()
        // Revalidate before restoring titles. The account or tab sharing may have changed since the last launch.
        model.publishWidgetTabs(applicationContext, browser.strings, refresh = true)
        openIncoming()
    }

    /**
     * Keeps what an intent brings in (B9): a link or `bay://` command to view, or the first web address in shared
     * text. Opened in [onResume], once a return's fresh start page (in [onStart]) is done, so the link is what shows.
     */
    private fun receive(intent: Intent) {
        // Reopened from recents: the intent is the one that first started Bay, already answered.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val value = when (intent.action) {
            Intent.ACTION_VIEW -> intent.dataString
            Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)?.let { text ->
                if (incomingLink(text) != null) text else importedTabs(text).firstOrNull()?.url
            }
            else -> null
        }
        if (value != null) incoming = value
    }

    /** Opens the waiting link or command over whatever is up; while the welcome shows, it keeps waiting. */
    private fun openIncoming(welcomed: Boolean = model.preferences.welcomed) {
        val value = incoming ?: return
        if (!welcomed) return
        incoming = null
        if (!browser.handleWidget(value, settings) && browser.openIncoming(value)) settings.close()
    }

    override fun onDestroy() {
        browser.dispose()
        super.onDestroy()
    }

    override fun onStop() {
        super.onStop()
        browser.appLeft()
        model.stopSyncing()
        model.dispatch(Action.Left(AppModel.now()))
        model.flush()
    }
}
