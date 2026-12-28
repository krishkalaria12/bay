package bay.app.settings

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.PersistableBundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.app.AppModel
import bay.app.BlockerStatus
import bay.app.Strings
import bay.app.browser.BrowserModel
import bay.app.browser.Panel
import bay.app.browser.closeAllPages
import bay.app.browser.inPrivate
import bay.app.browser.openTab
import bay.app.browser.refreshMounted
import bay.app.browser.reviewHandoff
import bay.app.browser.spaceSyncView
import bay.app.welcome.DefaultBrowserStatus
import bay.core.Action
import bay.core.BrowserAction
import bay.core.ChoicePreview
import bay.core.ClearChoice
import bay.core.ClearKind
import bay.core.EngineChoice
import bay.core.EngineClears
import bay.core.LanguageState
import bay.core.LoginSummary
import bay.core.PreferencePlan
import bay.core.RowKind
import bay.core.RowReport
import bay.core.RowStatus
import bay.core.SettingsAction
import bay.core.SettingsConfirm
import bay.core.SettingsContext
import bay.core.SettingsFound
import bay.core.SettingsPage
import bay.core.SettingsPlatform
import bay.core.SettingsResultGroup
import bay.core.SettingsRow
import bay.core.SheetAction
import bay.core.builtInEngines
import bay.core.cleanUrl
import bay.core.clearChoice
import bay.core.settingsPath
import bay.engine.Engine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** How long a row says it's done: long enough to read the line that comes with the tick. */
private const val DONE_MS = 4_000L

/** What the engine can clear by itself: its one call takes cookies, site data and cached files together, all of them. */
private val ENGINE_CLEARS = EngineClears(ranged = false, cacheAlone = false)

/** A page's name as the core's ids have it: SYNC_JOIN is "syncJoin". */
val SettingsPage.id: String
    get() = name.lowercase().split('_').mapIndexed { index, part -> if (index == 0) part else part.replaceFirstChar(Char::uppercase) }.joinToString("")

/** What a row asks before it does something that can't be taken back. */
class SettingsQuestion(val confirm: SettingsConfirm, val row: String, val action: SettingsAction)

/** A row whose sheet is open, and the page it's on. */
data class SettingsSheet(val page: SettingsPage, val row: String)

/**
 * Settings' state: the pages open over its index, the search, the sheet of a row, how the rows' own work goes and what
 * the core needs to write the pages ([context]). The core writes every page; this runs what its rows ask for ([perform]).
 */
class SettingsModel(private val appContext: Context, val app: AppModel, val browser: BrowserModel, val strings: Strings) {
    init {
        // The Library slides out over the page, so Settings steps aside for it.
        browser.leaveSettings = ::close
        browser.openSettings = { pages ->
            open()
            stack.show(pages)
        }
    }

    var visible by mutableStateOf(false)
        private set
    val stack = SettingsStack()
    var query by mutableStateOf("")

    /** The row a search went to, lit for a moment. */
    var focus by mutableStateOf<String?>(null)
    var sheet by mutableStateOf<SettingsSheet?>(null)

    /** The preferences about to be brought in or kept as a file, in the sheet that shows what each changes. */
    internal var transfer by mutableStateOf<PreferencePlan?>(null)

    /** The question that waits for a yes, in the sheet that asks. */
    var asking by mutableStateOf<SettingsQuestion?>(null)
        private set

    // What only an activity can do, set by the screen: the system's own dialogs, the lock and picking files.
    var makeDefault: (() -> Unit)? = null
    var askLock: ((title: String, subtitle: String?, then: () -> Unit) -> Unit)? = null
    var importPreferences: (() -> Unit)? = null
    var exportPreferences: (() -> Unit)? = null

    private var telemetrySharing by mutableStateOf(app.telemetry.sharing())
    private var dailyCount by mutableStateOf(app.telemetry.dailyCount())

    /** Read when Settings opens and when it's back in front: neither says so itself when it changes. */
    private var logins by mutableStateOf<List<LoginSummary>>(emptyList())
    private var crashes by mutableStateOf(0u)
    private var defaultBrowser by mutableStateOf(DefaultBrowserStatus.current(appContext))
    private var clearing by mutableStateOf(freshChoice())
    private val reports = mutableStateListOf<RowReport>()

    /** The home screen icon. */
    var appIcon by mutableStateOf(AppIcon.current(appContext))
        private set

    fun chooseAppIcon(icon: AppIcon) {
        if (icon == appIcon) return
        appIcon = icon
        icon.apply(appContext)
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    fun open() {
        stack.show(emptyList())
        query = ""
        focus = null
        sheet = null
        asking = null
        clearing = freshChoice()
        reports.removeAll { it.status != RowStatus.BUSY }
        refresh()
        visible = true
        browser.covered = true
    }

    fun close() {
        visible = false
        sheet = null
        asking = null
        browser.covered = false
    }

    /** Settings is in front (again): what the phone and other screens may have changed is read once more. */
    fun refresh() {
        logins = app.logins.summaries()
        crashes = app.crashLog.reports().size.toUInt()
        defaultBrowser = DefaultBrowserStatus.current(appContext)
    }

    /** ‹: back a page, or closes Settings from its index. */
    fun back() {
        if (!stack.back()) close()
    }

    /** The app's version, as About shows it and a problem report names it. */
    private val version: String by lazy {
        runCatching { appContext.packageManager.getPackageInfo(appContext.packageName, 0).versionName }.getOrNull().orEmpty()
    }

    val context: SettingsContext
        get() {
            val prefs = app.preferences
            return SettingsContext(
                locale = strings.locale,
                platform = SettingsPlatform.ANDROID,
                version = version,
                prefs = prefs,
                engines = builtInEngines().map { EngineChoice(it.id, it.name) },
                blockerDetail = blockerDetail,
                telemetrySharing = telemetrySharing,
                dailyCount = dailyCount,
                wallpaperName = strings.t("settings.wallpapers.${prefs.wallpaper.name.lowercase()}"),
                appIconName = strings.t(appIcon.label),
                language = LanguageState(strings.saved, strings.locale, strings.device),
                defaultBrowser = defaultBrowser,
                openTabCount = app.allTabs.count { it.url.isNotEmpty() && !it.private }.toUInt(),
                logins = logins,
                crashCount = crashes,
                clear = clearing,
                engineClears = ENGINE_CLEARS,
                reports = reports.toList(),
                activeSpaceId = app.activeSpaceId,
                sync = app.spaceSyncView,
                now = AppModel.now(),
            )
        }

    val canLockPrivateTabs: Boolean
        get() = appContext.getSystemService(android.app.KeyguardManager::class.java)?.isDeviceSecure == true

    /** What Privacy says about the blocker under its switch. */
    private val blockerDetail: String
        get() = when (val status = app.blockerStatus) {
            is BlockerStatus.Ready -> strings.t("settings.blocker.ready", mapOf("lists" to "${status.lists}"))
            BlockerStatus.Loading -> strings.t("settings.blocker.loading")
            BlockerStatus.Failed -> strings.t("settings.blocker.failed")
            BlockerStatus.Off -> strings.t("settings.blocker.off")
        }

    // Rows

    /** A row was tapped. One that can't be taken back asks first. */
    fun tap(row: SettingsRow) {
        when (val kind = row.kind) {
            is RowKind.Page -> stack.push(kind.page)
            is RowKind.Choices -> openSheet(row)
            // Behind the phone's lock: whoever holds the phone could read the password otherwise.
            is RowKind.Sheet -> if (kind.actions.any { it.action is SettingsAction.CopyPassword }) {
                askLock?.invoke(strings.t("settings.passwords.unlock"), row.label) { openSheet(row) }
            } else {
                openSheet(row)
            }
            is RowKind.Toggle -> perform(if (kind.on) kind.whenOff else kind.whenOn, row.id)
            is RowKind.Action -> ask(row.confirm, kind.action, row.id)
            RowKind.Info -> {}
        }
    }

    private fun openSheet(row: SettingsRow) {
        sheet = stack.front?.let { SettingsSheet(it, row.id) }
    }

    /** Something in a row's sheet was tapped, which closes it. */
    fun choose(action: SheetAction, row: String) {
        sheet = null
        ask(action.confirm, action.action, row)
    }

    private fun ask(confirm: SettingsConfirm?, action: SettingsAction, row: String) {
        if (confirm != null) asking = SettingsQuestion(confirm, row, action) else perform(action, row)
    }

    fun answer(yes: Boolean) {
        val question = asking ?: return
        asking = null
        if (yes) perform(question.action, question.row)
    }

    // Search

    /** A result was tapped: a switch turns where it is, the rest is shown on its page, a row's sheet open there. */
    fun open(group: SettingsResultGroup, found: SettingsFound) {
        val row = found.row
        count(BrowserAction.SETTINGS_FOUND)
        when (val kind = row.kind) {
            is RowKind.Page -> if (group.pages.isEmpty()) stack.show(settingsPath(kind.page)) else light(group.pages, row)
            is RowKind.Toggle -> tap(row)
            else -> {
                if (group.pages.isEmpty()) return tap(row)
                light(group.pages, row)
                if (kind is RowKind.Sheet || kind is RowKind.Choices && kind.preview != ChoicePreview.THEME) tap(row)
            }
        }
    }

    private fun light(pages: List<SettingsPage>, row: SettingsRow) {
        stack.show(pages)
        focus = row.id
    }

    // What rows do

    /** Does what a row asks. How it goes shows in the row with the id [row]. */
    fun perform(action: SettingsAction, row: String) {
        when (action) {
            is SettingsAction.Change -> app.dispatch(Action.Preferences(action.update))
            is SettingsAction.ChooseEngine -> app.dispatch(Action.SearchEngine(action.id, null))
            is SettingsAction.UseCustomEngine -> app.dispatch(Action.SearchEngine("custom", action.url))
            is SettingsAction.SetArchiveAfterDays -> app.dispatch(Action.ArchiveDays(action.days))
            is SettingsAction.SetTelemetry -> telemetrySharing = app.telemetry.setSharing(action.on, AppModel.now())
            is SettingsAction.SetDailyCount -> dailyCount = app.telemetry.setDailyCount(action.on, AppModel.now())
            is SettingsAction.SetBlockContent -> app.dispatch(Action.BlockContent(action.on))
            is SettingsAction.ResumeBlocking -> app.dispatch(Action.PauseBlocking(action.host, false))
            is SettingsAction.SetLockPrivateTabs -> if (!action.on || canLockPrivateTabs) app.dispatch(Action.LockPrivateTabs(action.on))
            is SettingsAction.SetLanguage -> strings.choose(action.locale)
            // The system's own dialog where it can still ask, else Default apps settings.
            SettingsAction.MakeDefault -> makeDefault?.invoke() ?: appContext.startActivity(DefaultBrowserStatus.settings())
            SettingsAction.Import -> browser.panel = Panel.IMPORT
            SettingsAction.ImportPreferences -> importPreferences?.invoke()
            SettingsAction.ExportPreferences -> exportPreferences?.invoke()
            SettingsAction.ExportTabs -> exportTabs()
            is SettingsAction.CopyUsername -> copySecret(action.login.username, row)
            is SettingsAction.CopyPassword -> password(action.login)?.let { copySecret(it, row) }
            is SettingsAction.ForgetLogin -> {
                if (app.logins.forget(action.login.origin, action.login.username)) {
                    logins = app.logins.summaries()
                } else report(row, RowStatus.FAILED, strings.t("passwords.unavailable"))
            }
            is SettingsAction.SetClearRange -> clearing = clearChoice(clearing, action.range, null, false)
            is SettingsAction.SetClearKind -> clearing = clearChoice(clearing, null, action.kind, action.on)
            is SettingsAction.Clear -> clear(action.choice, row)
            SettingsAction.ShareReport -> share(app.crashLog.text(version) ?: strings.t("crash.none"))
            SettingsAction.ShowWelcome -> app.dispatch(Action.WelcomeAgain)
            is SettingsAction.OpenLink -> openLink(action.url)
            is SettingsAction.OpenSyncedTab -> {
                close()
                browser.reviewHandoff(action.spaceId, action.deviceId, action.url)
            }
            SettingsAction.SyncNow -> app.syncNow()
            is SettingsAction.SetSyncType -> app.sync.setType(action.kind, action.on)
            SettingsAction.LeaveSync -> app.leave()
        }
    }

    /** Says in the row [row] how its work goes. A tick goes away by itself; what failed stays until it's tried again. */
    fun report(row: String, status: RowStatus, detail: String? = null) {
        val report = RowReport(row, status, detail)
        reports.removeAll { it.row == row }
        reports.add(report)
        if (status == RowStatus.DONE) {
            scope.launch {
                delay(DONE_MS)
                reports.removeAll { it === report }
            }
        }
    }

    /** Takes back what the row said, when what it began was left. */
    fun forgetReport(row: String) {
        reports.removeAll { it.row == row }
    }

    /** Counts what was used, never while a private tab is behind Settings. */
    fun count(action: BrowserAction) {
        if (!browser.inPrivate) app.telemetry.browserAction(action, AppModel.now())
    }

    private fun openLink(url: String) {
        close()
        browser.openTab(url)
    }

    private fun password(login: LoginSummary): String? =
        app.logins.list().lastOrNull { it.origin == login.origin && it.username == login.username }?.password

    /** Copied so that the phone doesn't show it in the preview of its clipboard. */
    private fun copySecret(text: String, row: String) {
        val clip = ClipData.newPlainText(null, text)
        clip.description.extras = PersistableBundle().apply { putBoolean(SENSITIVE, true) }
        appContext.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        report(row, RowStatus.DONE)
    }

    /**
     * Clears what was chosen: the store's own lists first, then what the engine keeps of websites. A page still open
     * would write fresh data, so every view goes before that and the tabs that stay are loaded again after.
     */
    private fun clear(choice: ClearChoice, row: String) {
        if (reports.any { it.row == row && it.status == RowStatus.BUSY }) return
        report(row, RowStatus.BUSY)
        if (ClearKind.COOKIES in choice.kinds || ClearKind.TABS in choice.kinds) browser.closeAllPages()
        val before = app.tabSpaces.keys.toSet()
        val left = app.clearBrowsingData(choice)
        (before - app.tabSpaces.keys).forEach { Engine.discardTabState(appContext, it) }
        scope.launch {
            val cleared = !left.cookies || runCatching { Engine.clearData(appContext, left.profiles) }.isSuccess
            browser.refreshMounted()
            report(row, if (cleared) RowStatus.DONE else RowStatus.FAILED)
            if (cleared) count(BrowserAction.DATA_CLEARED)
        }
    }

    private fun share(text: String) {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
        appContext.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    /** The open tabs' addresses, one a line, without their tracking parameters; private tabs stay out. */
    private fun exportTabs() {
        val urls = app.allTabs.filter { it.url.isNotEmpty() && !it.private }.map { cleanUrl(it.url) }
        if (urls.isEmpty()) return
        share(urls.joinToString("\n"))
    }

    private companion object {
        /** `ClipDescription.EXTRA_IS_SENSITIVE`, which phones before Android 13 already read by its name. */
        const val SENSITIVE = "android.content.extra.IS_SENSITIVE"

        fun freshChoice() = clearChoice(null, null, null, false)
    }
}
