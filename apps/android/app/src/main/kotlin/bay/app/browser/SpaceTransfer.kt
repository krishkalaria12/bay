package bay.app.browser

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.window.Dialog
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.core.SpacePreview
import bay.design.*
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val MAX_SPACE_BYTES = 2 * 1024 * 1024
private data class SpaceReview(val preview: SpacePreview, val exporting: Boolean)

// A document provider may not know the length. Bound the stream itself and reject invalid UTF-8.
private fun readSpace(context: Context, uri: Uri): String? =
    context.contentResolver.openInputStream(uri)?.use { input ->
        val bytes = ByteArrayOutputStream()
        val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            if (count == 0 || bytes.size() + count > MAX_SPACE_BYTES) return null
            bytes.write(buffer, 0, count)
        }
        bytes.toByteArray().decodeToString(throwOnInvalidSequence = true)
    }

@Composable
internal fun SpaceTransfer(app: AppModel, spaceId: String, strings: Strings) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<String?>(null) }
    var review by remember { mutableStateOf<SpaceReview?>(null) }
    var pending by remember { mutableStateOf<String?>(null) }

    fun show(preview: SpacePreview?, exporting: Boolean) {
        status = if (preview == null) "spaceTransfer.error" else null
        review = preview?.let { SpaceReview(it, exporting) }
    }

    val choose = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            val preview = withContext(Dispatchers.IO) {
                runCatching { readSpace(context, uri)?.let(app.store::previewSpaceImport) }.getOrNull()
            }
            busy = false
            show(preview, false)
        }
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val document = pending
        pending = null
        if (uri == null || document == null) return@rememberLauncherForActivityResult
        busy = true
        scope.launch {
            val saved = withContext(Dispatchers.IO) {
                runCatching {
                    checkNotNull(context.contentResolver.openOutputStream(uri, "wt")).use { it.write(document.encodeToByteArray()) }
                }.isSuccess
            }
            busy = false
            if (saved) app.telemetry.browserAction(BrowserAction.SPACE_EXPORT, AppModel.now())
            else status = "spaceTransfer.error"
        }
    }

    RowGroup {
        ActionRow(strings.t("spaceTransfer.export"), "space-export", enabled = !busy) {
            show(app.store.previewSpaceExport(spaceId), true)
        }
        RowDivider()
        ActionRow(strings.t("spaceTransfer.import"), "space-import", enabled = !busy) {
            status = null
            runCatching { choose.launch(arrayOf("application/json", "text/plain", "application/octet-stream")) }
                .onFailure { status = "spaceTransfer.error" }
        }
    }
    status?.let { BayText(strings.t(it), variant = TextVariant.FOOTNOTE) }
    review?.let { item ->
        val p = item.preview
        Dialog(onDismissRequest = { review = null }) {
            Column(
                Modifier.fillMaxWidth().background(Theme.colors.background, RoundedCornerShape(Radius.card)).padding(Space.lg),
                verticalArrangement = Arrangement.spacedBy(Space.md),
            ) {
                LazyColumn(Modifier.weight(1f, fill = false), verticalArrangement = Arrangement.spacedBy(Space.md)) {
                    item { BayText(p.name, variant = TextVariant.TITLE) }
                    item {
                        BayText(strings.t("spaceTransfer.summary", mapOf(
                            "tabs" to p.tabs.toString(), "pins" to p.pins.toString(), "folders" to p.folders.toString(),
                            "groups" to p.groups.toString(), "layouts" to p.layouts.toString(), "skipped" to p.skipped.toString(),
                            "flattened" to p.flattened.toString(),
                        )), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
                    }
                    item { BayText(strings.t(if (item.exporting) "spaceTransfer.share" else "spaceTransfer.copy")) }
                    if (p.review.isNotEmpty()) {
                        item { BayText(strings.t("spaceTransfer.review"), variant = TextVariant.HEADLINE, tone = TextTone.DANGER) }
                        items(p.review) { BayText(it, variant = TextVariant.FOOTNOTE) }
                    }
                    if (p.addresses.isNotEmpty()) {
                        item { BayText(strings.t("spaceTransfer.other"), variant = TextVariant.HEADLINE) }
                        items(p.addresses) { BayText(it, variant = TextVariant.FOOTNOTE) }
                    }
                }
                RowGroup {
                    ActionRow(strings.t(if (item.exporting) "save.done" else "spaceTransfer.add"), "space-transfer-confirm") {
                        review = null
                        if (item.exporting) {
                            pending = p.document
                            runCatching { save.launch("Bay Space.json") }.onFailure {
                                pending = null
                                status = "spaceTransfer.error"
                            }
                        } else if (app.store.importSpace(p.document, p.name, AppModel.now())) {
                            status = "spaceTransfer.done"
                            app.telemetry.browserAction(BrowserAction.SPACE_IMPORT, AppModel.now())
                        } else status = "spaceTransfer.error"
                    }
                    RowDivider()
                    ActionRow(strings.t("tabs.cancel"), "space-transfer-cancel") { review = null }
                }
            }
        }
    }
}
