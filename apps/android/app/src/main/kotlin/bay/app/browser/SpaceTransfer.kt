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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.window.Dialog
import bay.app.AppModel
import bay.app.Strings
import bay.app.featureOutcome
import bay.core.SpaceCopyPreview
import bay.core.SpaceCopyUndo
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
    var copying by remember { mutableStateOf(false) }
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

    if (copying) SpaceCopyDialog(app, strings, spaceId, null) { copying = false }
    RowGroup {
        ActionRow(strings.t("spaceCopy.save"), "space-copy-save", enabled = !busy) { copying = true }
        RowDivider()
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

@OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
@Composable
internal fun SpaceCopyDialog(app: AppModel, strings: Strings, spaceId: String, folderId: String?, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var preview by remember { mutableStateOf<SpaceCopyPreview?>(null) }
    var undo by remember { mutableStateOf<SpaceCopyUndo?>(null) }
    var reviewing by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(true) }
    var failed by remember { mutableStateOf(false) }
    val title = strings.t(if (folderId == null) "spaceCopy.save" else "spaceCopy.create")

    fun record(outcome: String) {
        if (!app.showingPrivate) app.telemetry.featureOutcome("space_copy_result", outcome)
    }

    fun cancel() {
        if (busy) return
        if (!failed && undo == null) record("skipped")
        close()
    }

    fun fail() {
        failed = true
        record("failed")
    }

    LaunchedEffect(spaceId, folderId) {
        preview = withContext(Dispatchers.Default) { app.store.previewSpaceCopy(spaceId, folderId) }
        busy = false
        if (preview == null) fail()
    }

    fun applyCopy() {
        val plan = preview ?: return
        if (busy || app.showingPrivate) return
        busy = true
        scope.launch {
            val receipt = undo
            if (receipt == null) {
                undo = withContext(Dispatchers.IO) { app.store.commitSpaceCopy(plan, AppModel.now()) }
                if (undo != null) record("created") else fail()
            } else if (withContext(Dispatchers.IO) { app.store.undoSpaceCopy(receipt, AppModel.now()) }) {
                record("undone")
                close()
            } else {
                val updated = withContext(Dispatchers.Default) { app.store.reviewSpaceCopyUndo(receipt) }
                if (updated == null) fail() else {
                    undo = updated
                    preview = updated.preview()
                    reviewing = true
                }
            }
            busy = false
        }
    }

    Dialog(onDismissRequest = ::cancel) {
        Column(
            Modifier.fillMaxWidth().semantics { testTagsAsResourceId = true }.testTag("space-copy")
                .background(Theme.colors.background, RoundedCornerShape(Radius.card)).padding(Space.lg),
            verticalArrangement = Arrangement.spacedBy(Space.md),
        ) {
            val p = preview
            val done = undo != null && !reviewing
            LazyColumn(Modifier.weight(1f, fill = false), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
                item { BayText(title, variant = TextVariant.TITLE) }
                if (failed) item { BayText(strings.t("spaceCopy.error"), tone = TextTone.DANGER) }
                else if (p != null) {
                    item { BayText(p.name, variant = TextVariant.HEADLINE) }
                    if (done) item { BayText(strings.t("spaceCopy.created")) }
                    else {
                        item {
                            val note = when {
                                reviewing -> "spaceCopy.edited"
                                folderId == null -> "spaceCopy.reverse"
                                else -> "spaceCopy.forward"
                            }
                            BayText(strings.t(note))
                        }
                        item {
                            BayText(strings.t("spaceCopy.summary", mapOf(
                                "pins" to p.pins.toString(), "folders" to p.folders.toString(), "skipped" to p.skipped.toString(),
                            )), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
                        }
                        items(p.rows) { row ->
                            Row(Modifier.padding(start = Space.md * row.depth.toInt()), horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
                                BayIconView(if (row.url == null) BayIcon.FOLDER else BayIcon.LINK, size = IconSize.inline)
                                Column {
                                    if (row.title.isNotEmpty()) BayText(row.title)
                                    row.url?.let { BayText(it, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED) }
                                }
                            }
                        }
                    }
                }
            }
            RowGroup {
                if (!failed && p != null) {
                    if (done) ActionRow(strings.t("toast.undo"), "space-copy-undo", icon = BayIcon.UNDO, enabled = !busy, onClick = ::applyCopy)
                    else ActionRow(
                        if (reviewing) strings.t("spaceCopy.remove") else title, "space-copy-confirm",
                        destructive = reviewing, enabled = !busy, onClick = ::applyCopy,
                    )
                    RowDivider()
                }
                if (done || failed) ActionRow(strings.t("find.done"), "space-copy-done", enabled = !busy, onClick = close)
                else ActionRow(strings.t("tabs.cancel"), "space-copy-cancel", enabled = !busy, onClick = ::cancel)
            }
        }
    }
}
