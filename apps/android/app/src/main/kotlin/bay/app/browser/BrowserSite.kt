package bay.app.browser

import bay.core.Action
import bay.core.PinnedSite
import bay.core.SiteFont
import bay.core.SiteSetting
import bay.core.SiteSettingInput
import bay.core.siteHost
import bay.engine.Engine
import kotlin.math.roundToInt

/**
 * What the page showing follows: its site's own setting, else every global choice. Read through the preferences,
 * which views observe, before the store: read from the store alone, a sheet showing it never heard it change, so
 * a toggle or the zoom kept its old value until the sheet was opened again.
 */
internal val BrowserModel.siteSetting: SiteSetting
    get() {
        app.preferences.siteSettings
        return app.store.siteSetting(activeUrl)
    }

/** The page's zoom in percent: its site's own, else Bay's. */
internal val BrowserModel.pageZoom: Int get() = (siteSetting.textSize ?: app.preferences.textSize).toInt()

internal fun BrowserModel.setZoom(zoom: Int) {
    val global = app.preferences.textSize.toInt()
    changeSiteSetting { it.copy(textSize = if (zoom == global) null else zoom.toDouble()) }
}

/** The least and the most a page is zoomed, in percent. */
internal const val ZOOM_MIN = 80
internal const val ZOOM_MAX = 200

/** A tenth larger or smaller, on the tens. */
internal fun BrowserModel.stepZoom(way: Int) = setZoom(((pageZoom / 10.0).roundToInt() * 10 + way * 10).coerceIn(ZOOM_MIN, ZOOM_MAX))

internal fun BrowserModel.setDesktop(on: Boolean) = changeSiteSetting { it.copy(desktopMode = on) }

/** The font this site shows in, or none for the one set for all websites. */
internal fun BrowserModel.setSiteFont(font: SiteFont?) = changeSiteSetting { it.copy(font = font) }

internal fun BrowserModel.changeSiteSetting(pin: PinnedSite? = null, change: (SiteSettingInput) -> SiteSettingInput) {
    val url = pin?.url ?: activeUrl
    val host = siteHost(url)
    if (host.isEmpty()) return
    val setting = app.store.siteSetting(url)
    val input = SiteSettingInput(
        textSize = setting.textSize?.toDouble(), reader = setting.reader, desktopMode = setting.desktopMode,
        blockOff = setting.blockOff, swipe = setting.swipe, font = setting.font, fullscreen = setting.fullscreen,
        forceDark = setting.forceDark, miniPlayer = setting.miniPlayer, hideUnread = setting.hideUnread,
    )
    app.dispatch(Action.SiteSettings(host, change(input)))
    if (pin == null) preferencesChanged()
}

internal val BrowserModel.blocking: PageBlocking
    get() {
        if (!app.preferences.blockContent) return PageBlocking.OFF
        val host = hostOf(activeUrl)
        return when {
            pausedEntry(host) != null -> PageBlocking.PAUSED
            host.isNotEmpty() && host == restoredHost -> PageBlocking.RESTORED
            else -> PageBlocking.ON
        }
    }

/** The paused host this site falls under: itself or a domain it's part of. */
private fun BrowserModel.pausedEntry(host: String): String? =
    if (host.isEmpty()) null else app.preferences.blockingPausedHosts.firstOrNull { host == it || host.endsWith(".$it") }

internal fun BrowserModel.toggleBlocking() {
    val host = hostOf(activeUrl).ifEmpty { return }
    if (restoredHost == host) {
        restoredHost = null
    } else {
        val entry = pausedEntry(host)
        app.dispatch(Action.PauseBlocking(entry ?: host, entry == null))
    }
    applyBlockingPauses()
    // The change applies to new loads; reload so this page shows it.
    reload()
}

/**
 * The page again without blocking, and the question whether that fixed it: yes keeps blocking off for the site;
 * otherwise it comes back when the tab leaves.
 */
internal fun BrowserModel.restoreOriginal() {
    val host = hostOf(activeUrl).ifEmpty { return }
    restoredHost = host
    applyBlockingPauses()
    reload()
    showToast(strings.t("toast.restoredBlocking"), strings.t("toast.keepBlockingOff")) {
        app.dispatch(Action.PauseBlocking(host, true))
        restoredHost = null
        applyBlockingPauses()
    }
}

internal fun BrowserModel.applyBlockingPauses() = Engine.setBlockingPausedHosts(app.preferences.blockingPausedHosts + listOfNotNull(restoredHost))
