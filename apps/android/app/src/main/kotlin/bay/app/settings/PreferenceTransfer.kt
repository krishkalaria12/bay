package bay.app.settings

import android.content.ContentResolver
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import bay.app.Strings
import bay.app.browser.sheetWords
import bay.core.BrowserAction
import bay.core.PreferencePlan
import bay.core.RowStatus
import bay.design.ActionRow
import bay.design.BarSize
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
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

private const val IMPORT = "importPreferences"
private const val EXPORT = "exportPreferences"

/**
 * Importing and exporting preferences: picking the file, and a sheet to choose what of it goes over. How it went shows
 * in the row that began it.
 */
@Composable
internal fun PreferenceTransfer(settings: SettingsModel) {
    val resolver = LocalContext.current.contentResolver
    val app = settings.app
    val strings = settings.strings
    val scope = rememberCoroutineScope()
    var importing by remember { mutableStateOf(false) }
    // Kept while the picker is in front, which can end this activity.
    var pending by rememberSaveable { mutableStateOf<ByteArray?>(null) }
    fun failed(row: String, word: String) = settings.report(row, RowStatus.FAILED, strings.t(word))
    fun done(row: String, word: String) = settings.report(row, RowStatus.DONE, strings.t(word))

    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        settings.report(IMPORT, RowStatus.BUSY)
        scope.launch {
            val bytes = withContext(Dispatchers.IO) { runCatching { readPreferences(resolver, uri) }.getOrNull() }
            importing = true
            settings.transfer = bytes?.let { app.store.preferencePreview(it) }
            if (settings.transfer == null) failed(IMPORT, "preferences.invalid") else settings.forgetReport(IMPORT)
        }
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val bytes = pending
        pending = null
        if (uri == null || bytes == null) return@rememberLauncherForActivityResult
        settings.report(EXPORT, RowStatus.BUSY)
        scope.launch {
            val saved = withContext(Dispatchers.IO) {
                runCatching { requireNotNull(resolver.openOutputStream(uri, "wt")).use { it.write(bytes) } }.isSuccess
            }
            if (saved) {
                settings.count(BrowserAction.PREFERENCES_EXPORTED)
                done(EXPORT, "preferences.saved")
            } else {
                failed(EXPORT, "preferences.failed")
            }
        }
    }
    DisposableEffect(settings, open) {
        settings.importPreferences = {
            settings.forgetReport(IMPORT)
            runCatching { open.launch(arrayOf("application/json", "text/plain")) }.onFailure { failed(IMPORT, "preferences.invalid") }
        }
        settings.exportPreferences = {
            settings.forgetReport(EXPORT)
            importing = false
            settings.transfer = app.store.preferenceExport()
        }
        onDispose {
            settings.importPreferences = null
            settings.exportPreferences = null
        }
    }
    ReviewSheet(settings.transfer, importing, strings, onClose = { settings.transfer = null }) { chosen ->
        val picked = settings.transfer ?: return@ReviewSheet
        settings.transfer = null
        if (importing) {
            if (app.store.applyPreferences(picked, chosen)) {
                settings.count(BrowserAction.PREFERENCES_IMPORTED)
                done(IMPORT, "preferences.applied")
            } else {
                failed(IMPORT, "preferences.stale")
            }
        } else {
            pending = picked.exportFile(chosen)
            runCatching { save.launch("Bay preferences.json") }.onFailure {
                pending = null
                failed(EXPORT, "preferences.failed")
            }
        }
    }
}

/** What a file changes, or what goes into one, each with a switch. */
@Composable
private fun ReviewSheet(plan: PreferencePlan?, importing: Boolean, strings: Strings, onClose: () -> Unit, onConfirm: (List<String>) -> Unit) {
    val kept = remember { arrayOfNulls<PreferencePlan>(1) }
    if (plan != null) kept[0] = plan
    val shown = plan ?: kept[0] ?: return
    val rows = remember(shown, strings.locale) { shown.rows(strings.locale) }
    var selected by remember(shown) { mutableStateOf(rows.map { it.key }.toSet()) }
    val title = strings.t(if (importing) "preferences.review" else "preferences.export")
    PanelSheet(plan != null, title, "preferences-sheet", strings.sheetWords(title), onClose) {
        if (rows.isEmpty()) {
            BayText(strings.t("preferences.unchanged"), Modifier.fillMaxWidth().padding(vertical = Space.lg), tone = TextTone.MUTED, textAlign = TextAlign.Center)
        } else {
            RowGroup {
                rows.forEach { row ->
                    val on = row.key in selected
                    ActionRow(
                        row.label, "preferences-choice-${row.key}", detail = row.before?.let { "$it → ${row.value}" } ?: row.value,
                        detailLines = Int.MAX_VALUE, toggle = on,
                    ) { selected = if (on) selected - row.key else selected + row.key }
                }
            }
        }
        if (shown.skipped() > 0u) SmallPrint(strings.t("preferences.skipped", mapOf("count" to shown.skipped().toString())))
        Column(Modifier.padding(top = Space.lg), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            val button = Modifier.fillMaxWidth().heightIn(min = BarSize.target)
            if (rows.isNotEmpty()) {
                PillButton(strings.t(if (importing) "preferences.apply" else "save.done"), button.testTag("preferences-confirm"), enabled = selected.isNotEmpty()) {
                    onConfirm(selected.toList())
                }
            }
            PillButton(strings.t("save.cancel"), button.testTag("preferences-cancel"), onClick = onClose)
        }
    }
}
