package bay.app.browser

import bay.core.BrowserTab
import bay.core.MediaReport
import bay.core.siteHost
import bay.engine.Engine
import bay.engine.MediaControl
import bay.engine.PageScript
import bay.engine.runScript
import kotlinx.coroutines.launch

/** The tab whose media the mini player shows: the latest playing one on this side that isn't on screen. */
internal val BrowserModel.player: Pair<BrowserTab, TabMedia>?
    get() {
        val onScreen = if (overlay == Overlay.NONE && hasPage) app.activeTabId else null
        return latestMedia { it.id != onScreen && it.private == inPrivate && !tabChoicesLocked && keepsPlayer(it.url) }
    }

/** Media from this site goes on in the mini player once its tab is left (on unless the site turned it off). */
private fun BrowserModel.keepsPlayer(url: String) = app.preferences.siteSettings[siteHost(url)]?.miniPlayer != false

/**
 * Media left playing in a tab that's no longer showing, from a site with the mini player off, pauses. So does a
 * private tab's when Private is left, as nothing outside it may show that it plays.
 */
internal fun BrowserModel.pauseLeftMedia() {
    val onScreen = if (overlay == Overlay.NONE && hasPage) app.activeTabId else null
    val tabs = app.allTabs
    for ((id, state) in media.toMap()) {
        if (id == onScreen || !state.report.playing) continue
        val tab = tabs.firstOrNull { it.id == id } ?: continue
        if (!keepsPlayer(tab.url) || (tab.private && !inPrivate)) stopMedia(id)
    }
}

private fun BrowserModel.latestMedia(include: (BrowserTab) -> Boolean): Pair<BrowserTab, TabMedia>? {
    val tabs = app.allTabs
    return media.mapNotNull { (id, state) -> tabs.firstOrNull { it.id == id }?.takeIf(include)?.let { it to state } }
        .maxWithOrNull(compareBy<Pair<BrowserTab, TabMedia>> { it.second.report.playing }.thenBy { it.second.at })
}

/** The media notification shows the latest media outside private tabs. */
internal fun BrowserModel.updateMediaSession() {
    val session = latestMedia { !it.private }
    if (session == null) {
        Engine.setMediaSession(context, null, "", false)
        return
    }
    val (tab, state) = session
    Engine.setMediaSession(context, state.report.title.ifEmpty { tab.title }, hostOf(tab.url), state.report.playing)
}

internal fun BrowserModel.mediaControl(control: MediaControl) {
    val tab = latestMedia { !it.private }?.first ?: return
    when (control) {
        MediaControl.TOGGLE -> toggleMedia(tab.id)
        MediaControl.STOP -> stopMedia(tab.id)
        MediaControl.SKIP_FORWARD -> seekMedia(tab.id, 10)
        MediaControl.SKIP_BACKWARD -> seekMedia(tab.id, -10)
    }
}

internal fun BrowserModel.toggleMedia(tabId: String) = command(tabId, PageScript.TOGGLE_MEDIA)

internal fun BrowserModel.seekMedia(tabId: String, seconds: Int) = command(tabId, PageScript.SEEK_MEDIA, mapOf("seconds" to seconds))

internal fun BrowserModel.stopMedia(tabId: String) {
    stopped += tabId
    command(tabId, PageScript.PAUSE_MEDIA)
    media.remove(tabId)
    updateMediaSession()
}

internal fun BrowserModel.pictureInPicture(tabId: String) = command(tabId, PageScript.PIP_MEDIA)

/** Runs a media script on a tab's page; one that finds no media there forgets the tab's media. */
internal fun BrowserModel.command(tabId: String, script: PageScript, args: Map<String, Any?>? = null) {
    val view = views[tabId] ?: return
    scope.launch {
        val result = runCatching { view.runScript(script, args) }.getOrNull()
        if (result == "null") {
            media.remove(tabId)
            updateMediaSession()
        }
    }
}

internal fun BrowserModel.mediaReported(tabId: String, report: MediaReport) {
    if (!report.playing && tabId in stopped) return
    stopped -= tabId
    if (media[tabId]?.report?.playing != report.playing) lifecycle.changed()
    media[tabId] = TabMedia(report, System.currentTimeMillis())
    updateMediaSession()
}
