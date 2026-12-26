package bay.app.browser

import android.net.Uri
import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.DownloadEvent
import bay.core.DownloadEventState
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.core.TabUpdate
import bay.core.opensWhenFinished
import bay.design.style
import bay.engine.Engine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A settled download's toast stays this long. */
private const val DOWNLOAD_TOAST_MS = 6_000L

/** What the bar's menu button shows of the downloads on this side: private files only while a private tab shows. */
internal val BrowserModel.downloadMark: DownloadMark?
    get() {
        if (tabChoicesLocked) return null
        val privately = inPrivate
        return downloadMark(app.downloads.filter { it.private == privately }, freshDownloads)
    }

/** The list of downloads is open. It shows them all, so none is news any more. */
internal val BrowserModel.downloadsShow: Boolean get() = drawerOpen && library.part == LibraryPart.DOWNLOADS

internal fun BrowserModel.downloadsSeen() {
    freshDownloads = emptySet()
}

internal fun BrowserModel.dismissDownload() {
    downloadToastTimer?.cancel()
    downloadToastId = null
}

internal fun BrowserModel.showDownload(id: String) = openLibrary(LibraryPart.DOWNLOADS, download = id)

/** Consume at presentation, so progress ticks and remounting the toast never replay a flight. */
internal fun BrowserModel.takeDownloadCue(item: DownloadItem): Boolean {
    if (downloadCue != item.id) return false
    downloadCue = null
    if (item.state != DownloadState.DOWNLOADING && item.state != DownloadState.FINISHED) return false
    if (!item.private) app.telemetry.browserAction(BrowserAction.DOWNLOAD_CUE, AppModel.now())
    return true
}

internal fun BrowserModel.checkDownload(url: String, profile: String, private: Boolean, decide: (Boolean) -> Unit) {
    fun current() = activeTab?.private == private && (private || activeTab?.spaceId == profile.substringBefore('/'))
    val matches = app.store.downloadMatches(url, profile, private)
    if (matches.isNotEmpty() && !current()) return decide(false)
    val active = matches.firstOrNull { it.state == DownloadState.DOWNLOADING }
    if (active != null) {
        if (!private) app.telemetry.browserAction(BrowserAction.DOWNLOAD_ACTIVE, AppModel.now())
        downloadToastTimer?.cancel()
        downloadCue = null
        downloadToastId = active.id
        showDownload(active.id)
        return decide(false)
    }
    if (matches.isEmpty()) return decide(true)
    val key = profile to url.substringBefore('#')
    if (!pendingDownloads.add(key)) return decide(false)
    fun finish(action: BrowserAction?) {
        if (!pendingDownloads.remove(key)) return
        if (action != null && !private) app.telemetry.browserAction(action, AppModel.now())
        decide(action == null || action == BrowserAction.DOWNLOAD_AGAIN)
    }
    scope.launch {
        // MediaStore metadata can outlive the file, so verify the descriptor off the UI thread.
        val saved = withContext(Dispatchers.IO) {
            matches.firstOrNull { item ->
                val path = item.path?.takeIf { it.startsWith("content://") } ?: return@firstOrNull false
                runCatching { context.contentResolver.openFileDescriptor(Uri.parse(path), "r")?.use { true } == true }.getOrDefault(false)
            }
        }
        if (saved == null) return@launch finish(null)
        val activity = context as? android.app.Activity
        if (activity == null || activity.isFinishing || activity.isDestroyed || !current()) {
            return@launch finish(BrowserAction.DOWNLOAD_CANCEL)
        }
        android.app.AlertDialog.Builder(activity)
            .setTitle(strings.t("downloads.alreadySaved"))
            .setMessage(saved.filename)
            .setPositiveButton(strings.t("downloadToast.open")) { _, _ ->
                if (current()) {
                    finish(BrowserAction.DOWNLOAD_OPEN)
                    openDownload(saved)
                } else {
                    finish(BrowserAction.DOWNLOAD_CANCEL)
                }
            }
            .setNeutralButton(strings.t("downloads.again")) { _, _ -> finish(BrowserAction.DOWNLOAD_AGAIN) }
            .setNegativeButton(strings.t("downloads.cancel")) { _, _ -> finish(BrowserAction.DOWNLOAD_CANCEL) }
            .setOnDismissListener { finish(BrowserAction.DOWNLOAD_CANCEL) }
            .show()
    }
}

/** The download toast's item, while it has one. */
internal val BrowserModel.downloadToast: DownloadItem?
    get() = downloadToastId?.let { id -> app.downloads.firstOrNull { it.id == id && !(locked && it.private) } }

/** Shows the toast for a download's update; a Wallet-style pass or a calendar invitation opens itself once saved. */
internal fun BrowserModel.downloadUpdated(update: DownloadEvent) {
    // Progress is already observed through the store. Older transfers must not steal the latest toast.
    if (update.state == DownloadEventState.PROGRESS) return
    lifecycle.update(update)
    if (update.state == DownloadEventState.STARTED) downloadCue = update.id
    downloadToastId = update.id
    downloadToastTimer?.cancel()
    // A tab whose first navigation became this download has no page: it goes back to the start page instead of
    // keeping the file's address (and downloading it again when it's restored). The engine doesn't say so itself.
    if (update.state == DownloadEventState.STARTED) {
        navigation.filter { (_, state) -> state.url == update.url && !state.canGoBack }.keys.forEach { tabId ->
            navigation.remove(tabId)
            app.dispatch(Action.UpdateTab(tabId, TabUpdate("", "", null, null, null)))
        }
        refreshMounted()
    }
    if (update.state == DownloadEventState.FINISHED && opensWhenFinished(update.filename)) {
        app.downloads.firstOrNull { it.id == update.id }?.let(::openDownload)
    }
    if (update.state == DownloadEventState.FINISHED && !downloadsShow) freshDownloads += update.id
    // The ring on the bar's menu goes on saying how far a file is once its message is gone.
    downloadToastTimer = scope.launch {
        delay(DOWNLOAD_TOAST_MS)
        downloadToastId = null
    }
}

/** Opens a finished download in the phone's viewer for its kind. */
internal fun BrowserModel.openDownload(item: DownloadItem) {
    freshDownloads -= item.id
    val path = item.path?.takeIf { item.state == DownloadState.FINISHED } ?: return
    scope.launch {
        runCatching { Engine.openDownload(context, path) }.onFailure { showToast(strings.t("downloads.status.failed")) }
    }
}
