package bay.app.settings

import android.content.ContentResolver
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import bay.app.AppModel
import bay.core.BrowserAction
import bay.core.PreferencePlan
import bay.design.ActionRow
import bay.design.BayText
import bay.design.PillButton
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** OpenDocument grants access to just the chosen file. Never buffer an unbounded provider stream. */
private fun readPreferences(resolver: ContentResolver, uri: Uri): ByteArray? =
    resolver.openInputStream(uri)?.use { input ->
        val buffer = ByteArray(64 * 1024 + 1)
        var used = 0
        while (used < buffer.size) {
            val count = input.read(buffer, used, buffer.size - used)
            if (count < 0) return@use buffer.copyOf(used)
            if (count == 0) return@use null
            used += count
        }
        null
    }

@Composable
fun PreferenceTransfer(settings: SettingsModel) {
    val resolver = LocalContext.current.contentResolver
    val app = settings.app
    val strings = settings.strings
    val scope = rememberCoroutineScope()
    var plan by remember { mutableStateOf<PreferencePlan?>(null) }
    var importing by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var pending by rememberSaveable { mutableStateOf<ByteArray?>(null) }

    fun record(action: BrowserAction) {
        if (app.tabs.firstOrNull { it.id == app.activeTabId }?.private == false) {
            app.telemetry.browserAction(action, AppModel.now())
        }
    }

    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            val bytes = withContext(Dispatchers.IO) { runCatching { readPreferences(resolver, uri) }.getOrNull() }
            importing = true
            plan = bytes?.let { app.store.preferencePreview(it) }
            if (plan == null) status = "preferences.invalid"
            busy = false
        }
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val bytes = pending
        pending = null
        if (uri == null || bytes == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            val saved = withContext(Dispatchers.IO) {
                runCatching { requireNotNull(resolver.openOutputStream(uri, "wt")).use { it.write(bytes) } }.isSuccess
            }
            busy = false
            if (saved) {
                record(BrowserAction.PREFERENCES_EXPORTED)
                plan = null
            }
            status = if (saved) "preferences.saved" else "preferences.failed"
        }
    }
    BackHandler(enabled = plan != null && !busy) { plan = null }
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.md)) {
        val preview = plan
        if (preview == null) {
            RowGroup {
                ActionRow(strings.t("preferences.import"), "preferences-import", enabled = !busy) {
                    status = null
                    runCatching { open.launch(arrayOf("application/json", "text/plain")) }.onFailure { status = "preferences.invalid" }
                }
                ActionRow(strings.t("preferences.export"), "preferences-export", enabled = !busy) {
                    status = null
                    importing = false
                    plan = app.store.preferenceExport()
                }
            }
        } else {
            val rows = remember(preview, strings.locale) { preview.rows(strings.locale) }
            var selected by remember(preview) { mutableStateOf(rows.map { it.key }.toSet()) }
            RowGroup(strings.t(if (importing) "preferences.review" else "preferences.export")) {
                rows.forEach { row ->
                    val on = row.key in selected
                    ActionRow(
                        row.label, "preferences-choice-${row.key}",
                        detail = row.before?.let { "$it → ${row.value}" } ?: row.value,
                        toggle = on, enabled = !busy,
                    ) { selected = if (on) selected - row.key else selected + row.key }
                }
            }
            if (rows.isEmpty()) BayText(strings.t("preferences.unchanged"), tone = TextTone.MUTED)
            if (preview.skipped() > 0u) {
                BayText(strings.t("preferences.skipped", mapOf("count" to preview.skipped().toString())), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
                PillButton(strings.t("save.cancel"), Modifier.testTag("preferences-cancel"), enabled = !busy) { plan = null }
                if (rows.isNotEmpty()) {
                    PillButton(
                        strings.t(if (importing) "preferences.apply" else "save.done"),
                        Modifier.testTag("preferences-confirm"), enabled = !busy && selected.isNotEmpty(),
                    ) {
                        if (importing) {
                            val applied = app.store.applyPreferences(preview, selected.toList())
                            plan = null
                            status = if (applied) "preferences.applied" else "preferences.stale"
                            if (applied) record(BrowserAction.PREFERENCES_IMPORTED)
                        } else {
                            pending = preview.exportFile(selected.toList())
                            runCatching { save.launch("Bay preferences.json") }.onFailure {
                                pending = null
                                status = "preferences.failed"
                            }
                        }
                    }
                }
            }
        }
        status?.let { BayText(strings.t(it), Modifier.testTag("preferences-status"), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED) }
    }
}
