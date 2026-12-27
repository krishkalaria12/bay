package bay.app

import android.app.KeyguardManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.text.format.DateUtils
import android.view.View
import android.view.WindowManager
import android.widget.RemoteViews
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import bay.app.browser.BrowserModel
import bay.app.browser.Overlay
import bay.app.browser.openSyncedTab
import bay.app.browser.privateShowing
import bay.app.browser.shelveRequest
import bay.app.browser.spaceName
import bay.app.browser.switchSpace
import bay.app.settings.SettingsModel
import bay.core.SettingsPage
import bay.design.BayText
import bay.design.BayTheme
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import org.json.JSONArray
import org.json.JSONObject

private const val PREFIX = "bay://synced/"
private const val CACHE = "groups"
private fun Context.widgetPrefs() = getSharedPreferences("bay.widget.tabs", Context.MODE_PRIVATE)
private fun Context.locked(): Boolean {
    val keyguard = getSystemService(KeyguardManager::class.java) ?: return true
    return keyguard.isDeviceLocked || keyguard.isKeyguardLocked
}
private fun Context.groups(): List<JSONObject>? {
    val value = widgetPrefs().getString(CACHE, null) ?: return null
    return runCatching {
        val array = JSONArray(value)
        List(array.length()) { array.getJSONObject(it) }
    }.getOrNull()
}

/** Only the display projection and opaque choices are cached. App backup is disabled. */
internal fun AppModel.publishWidgetTabs(context: Context, strings: Strings, refresh: Boolean = false) {
    val groups = if (leavingSync) null else sync.widgetGroups(AppModel.now())
    if (groups == null) return clearWidgetTabs(context, refresh)
    val array = JSONArray()
    for (group in groups) {
        val space = spaces.firstOrNull { it.id == group.spaceId } ?: continue
        val rows = JSONArray()
        for (row in group.rows) {
            val detail = if (row.percent > 0) strings.t("reading.percent", mapOf("percent" to row.percent.toString())) else strings.t("widget.recent")
            rows.put(JSONObject().put("id", row.key).put("title", row.title).put("detail", detail))
        }
        array.put(
            JSONObject().put("id", group.key).put("label", "${group.device} · ${spaceName(space, strings)}")
                .put("seen", group.seenMs).put("rows", rows),
        )
    }
    val data = array.toString()
    val prefs = context.widgetPrefs()
    if (data == prefs.getString(CACHE, null)) {
        if (refresh) refreshWidgets(context)
        return
    }
    prefs.edit().putString(CACHE, data).apply()
    refreshWidgets(context)
}

internal fun clearWidgetTabs(context: Context, refresh: Boolean = false) {
    val prefs = context.widgetPrefs()
    if (!refresh && !prefs.contains(CACHE)) return
    prefs.edit().remove(CACHE).apply()
    refreshWidgets(context)
}

private fun refreshWidgets(context: Context) {
    val manager = AppWidgetManager.getInstance(context)
    val ids = manager.getAppWidgetIds(ComponentName(context, SyncedTabsWidget::class.java))
    if (ids.isNotEmpty()) SyncedTabsWidget().onUpdate(context, manager, ids)
}

private fun command(context: Context, key: String): PendingIntent {
    val intent = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW).setData(Uri.parse(PREFIX + key))
    return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
}

class SyncedTabsWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val strings = Strings(context)
        for (id in ids) {
            val options = manager.getAppWidgetOptions(id)
            manager.updateAppWidget(id, views(context, id, options, strings))
        }
    }

    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) {
        manager.updateAppWidget(id, views(context, id, options, Strings(context)))
    }

    override fun onDeleted(context: Context, ids: IntArray) {
        val edit = context.widgetPrefs().edit()
        ids.forEach { edit.remove(it.toString()) }
        edit.apply()
    }

    private fun views(context: Context, id: Int, options: Bundle, strings: Strings): RemoteViews {
        val views = RemoteViews(context.packageName, R.layout.widget_tabs)
        val slots = listOf(R.id.widget_tab_0, R.id.widget_tab_1, R.id.widget_tab_2)
        slots.forEach {
            views.setTextViewText(it, "")
            views.setOnClickPendingIntent(it, null)
            views.setViewVisibility(it, View.GONE)
        }
        fun action(text: String, key: String): RemoteViews {
            views.setTextViewText(R.id.widget_tabs_header, strings.t(text))
            views.setOnClickPendingIntent(R.id.widget_tabs_header, command(context, key))
            return views
        }
        // A host without a known home-screen category cannot guarantee title redaction.
        val category = options.getInt(AppWidgetManager.OPTION_APPWIDGET_HOST_CATEGORY)
        if (!canShowWidgetTabs(context.locked(), category == AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN)) {
            return action("settings.start.devices", "locked")
        }
        val groups = context.groups() ?: return action("widget.enable", "enable")
        val selected = context.widgetPrefs().getString(id.toString(), null)
        val group = groups.getOrNull(pinnedIndex(groups.map { it.getString("id") }, selected))
            ?: return action("widget.unavailable", "devices")
        val rows = group.getJSONArray("rows")
        if (rows.length() == 0) return action("widget.empty", "refresh")
        val age = DateUtils.getRelativeTimeSpanString(group.getLong("seen"), AppModel.now(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE)
        views.setTextViewText(R.id.widget_tabs_header, "${group.getString("label")} · $age")
        views.setOnClickPendingIntent(R.id.widget_tabs_header, command(context, "devices"))
        val config = context.resources.configuration
        val height = if (config.orientation == Configuration.ORIENTATION_LANDSCAPE) {
            AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT
        } else {
            AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT
        }
        val limit = widgetRowLimit(options.getInt(height), config.fontScale)
        slots.take(minOf(rows.length(), limit)).forEachIndexed { index, slot ->
            val row = rows.getJSONObject(index)
            views.setViewVisibility(slot, View.VISIBLE)
            views.setTextViewText(slot, "${row.getString("title")} · ${row.getString("detail")}")
            views.setOnClickPendingIntent(slot, command(context, row.getString("id")))
        }
        return views
    }
}

/** Runs in the launcher configuration flow, without creating a second browser or sync service. */
class ChooseWidgetTabs : ComponentActivity() {
    @OptIn(ExperimentalComposeUiApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(RESULT_CANCELED)
        val id = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
        val manager = AppWidgetManager.getInstance(this)
        if (locked() || manager.getAppWidgetInfo(id)?.provider != ComponentName(this, SyncedTabsWidget::class.java)) {
            finish()
            return
        }
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        val strings = Strings(this)
        val choices = groups().orEmpty()
        fun choose(key: String?) {
            widgetPrefs().edit().putString(id.toString(), key).apply()
            SyncedTabsWidget().onUpdate(this, manager, intArrayOf(id))
            setResult(RESULT_OK, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id))
            finish()
        }
        if (choices.isEmpty()) {
            choose(null)
            return
        }
        setContent {
            BayTheme {
                Column(
                    Modifier.fillMaxSize().background(Theme.colors.background).safeDrawingPadding()
                        .verticalScroll(rememberScrollState()).padding(Space.lg).semantics { testTagsAsResourceId = true },
                ) {
                    BayText(strings.t("widget.choose"), Modifier.semantics { heading() }, variant = TextVariant.TITLE)
                    choices.forEachIndexed { index, choice ->
                        BayText(
                            choice.getString("label"),
                            Modifier.fillMaxWidth().testTag("widget-source-$index")
                                .clickable(role = Role.Button) { choose(choice.getString("id")) }.padding(vertical = Space.lg),
                        )
                    }
                }
            }
        }
        window.decorView.announceContentChangesToUiAutomator()
    }
}

internal fun BrowserModel.handleWidget(value: String, settings: SettingsModel): Boolean {
    if (!value.startsWith(PREFIX)) return false
    if (privateShowing || searching?.privately == true) return true
    if (context.locked()) {
        app.telemetry.featureOutcome("widget_open_result", "locked")
        return true
    }
    shelveRequest()
    settings.close()
    panel = null
    closeDrawer()
    overlay = Overlay.NONE
    link = null
    val key = value.removePrefix(PREFIX)
    if (key == "refresh") app.syncNow()
    val target = if (!app.leavingSync && key.length == 64) app.sync.resolveWidgetTab(key, AppModel.now()) else null
    val source = target?.tab?.sources?.firstOrNull()
    if (target != null && source != null) {
        switchSpace(target.spaceId)
        if (app.activeSpaceId == target.spaceId) {
            val current = openSyncedTab(target.tab, source, resume = true)
            if (current != null) {
                app.telemetry.featureOutcome("widget_open_result", if (current.percent > 0) "resumed" else "opened")
                return true
            }
        }
    }
    when (key) {
        "locked" -> app.telemetry.featureOutcome("widget_open_result", "locked")
        "devices", "enable", "refresh" -> Unit
        else -> app.telemetry.featureOutcome("widget_open_result", "stale")
    }
    settings.open()
    settings.stack.show(listOf(SettingsPage.SYNC))
    return true
}
