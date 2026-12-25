package bay.app.browser

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.DownloadItem
import bay.core.DownloadState
import bay.core.downloadInterrupted
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Elevation
import bay.design.IconSize
import bay.design.PillButton
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.pressFeedback
import java.text.NumberFormat
import java.util.Locale

/** The browser's sheets, drawn over Settings too, since its index opens them. */
@Composable
fun ListPanels(browser: BrowserModel, strings: Strings) = bay.design.BayTheme(privately = browser.inPrivate && !browser.covered) {
    SpaceOverview(browser, strings)
    SavePanel(browser, strings, browser.panel == Panel.SAVE)
    ImportPanel(browser, strings, browser.panel == Panel.IMPORT)
    StartCustomize(browser, strings, browser.panel == Panel.START_CUSTOMIZE)
    StartAdd(browser, strings, browser.panel == Panel.START_ADD)
}

/**
 * A running download's bar: it eases to each new fraction, and while the size is unknown or the download is waiting a
 * short segment sweeps across instead, so it never looks frozen. The status line says the percentage in words.
 */
@Composable
fun DownloadProgress(item: DownloadItem, modifier: Modifier = Modifier) {
    val colors = Theme.colors
    val known = item.total > 0 && item.waiting == null
    BoxWithConstraints(modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(colors.fill).clearAndSetSemantics {}) {
        if (known) {
            val fraction by animateFloatAsState((item.received.toFloat() / item.total).coerceIn(0f, 1f), tween(450), label = "download")
            Box(Modifier.fillMaxHeight().fillMaxWidth(fraction).background(colors.accent, CircleShape))
        } else if (!android.animation.ValueAnimator.areAnimatorsEnabled()) {
            Box(Modifier.fillMaxHeight().fillMaxWidth(0.35f).background(colors.accent, CircleShape))
        } else {
            val sweep = rememberInfiniteTransition(label = "sweep")
            val position by sweep.animateFloat(0f, 1f, infiniteRepeatable(tween(1100, easing = LinearEasing), RepeatMode.Restart), label = "position")
            val width = maxWidth
            Box(Modifier.fillMaxHeight().width(width * 0.35f).offset(x = width * (position * 1.35f - 0.35f)).background(colors.accent, CircleShape))
        }
    }
}

/** "1.2 MB", "340 KB", with the number written the current language's way. */
fun formatBytes(bytes: Long, strings: Strings): String {
    val format = NumberFormat.getNumberInstance(Locale.forLanguageTag(strings.locale))
    format.minimumFractionDigits = 1
    format.maximumFractionDigits = 1
    if (bytes >= 1_000_000_000) return "${format.format(bytes / 1_000_000_000.0)} GB"
    if (bytes >= 1_000_000) return "${format.format(bytes / 1_000_000.0)} MB"
    format.minimumFractionDigits = 0
    format.maximumFractionDigits = 0
    if (bytes >= 1_000) return "${format.format(Math.round(bytes / 1_000.0))} KB"
    return strings.t("downloads.size.bytes", mapOf("size" to format.format(bytes)))
}

/** What a download is doing, in a few words. */
fun downloadStatus(item: DownloadItem, strings: Strings): String = when (item.state) {
    DownloadState.DOWNLOADING -> when {
        item.waiting != null -> item.waiting!!
        item.total > 0 -> strings.t(
            "downloads.status.progress",
            mapOf(
                "percent" to "${item.received * 100 / item.total}",
                "received" to formatBytes(item.received, strings),
                "total" to formatBytes(item.total, strings),
            ),
        )
        item.received > 0 -> strings.t("downloads.status.soFar", mapOf("size" to formatBytes(item.received, strings)))
        else -> strings.t("downloads.status.starting")
    }
    DownloadState.FINISHED -> formatBytes(if (item.total > 0) item.total else item.received, strings)
    DownloadState.CANCELLED -> strings.t("downloads.status.cancelled")
    // Bay's own note is saved in English; the engine's messages arrive in the device's language already.
    DownloadState.FAILED -> if (downloadInterrupted(item)) strings.t("downloads.interrupted") else item.error ?: strings.t("downloads.status.failed")
}

/** The latest download, above the bar: its progress while it comes in, then Open once it's saved. A tap shows every download. */
@Composable
fun DownloadToast(browser: BrowserModel, strings: Strings, item: DownloadItem) {
    val colors = Theme.colors
    val status = downloadStatus(item, strings)
    val finished = item.state == DownloadState.FINISHED
    val heading = if (finished) strings.t("downloadToast.downloaded", mapOf("filename" to item.filename)) else item.filename
    val shape = androidx.compose.foundation.shape.RoundedCornerShape(bay.design.Radius.card)
    // It flies in from the menu's ring, when the bar is there to fly from.
    val fromBar = browser.barProgress < 1f
    val travel = remember(item.id) { Animatable(0f) }
    val active = item.state == DownloadState.DOWNLOADING
    LaunchedEffect(item.id) {
        if (browser.takeDownloadCue(item) && fromBar && android.animation.ValueAnimator.areAnimatorsEnabled()) {
            travel.snapTo(1f)
            travel.animateTo(0f, tween(340, easing = androidx.compose.animation.core.LinearOutSlowInEasing))
        }
    }
    val flying = travel.value > 0f && (active || finished)
    Column(
        Modifier.fillMaxWidth().elevated(Elevation.floating, shape).background(colors.surface, shape).padding(Space.md),
        verticalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Space.md), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(IconSize.row).graphicsLayer {
                val t = if (flying) travel.value else 0f
                translationX = t * t * 64.dp.toPx()
                translationY = -t * 96.dp.toPx()
                scaleX = 1f + t * 0.35f
                scaleY = scaleX
            }.drawBehind { if (flying) drawCircle(colors.surface, size.width / 2 + Space.sm.toPx()) }) {
                BayIconView(
                    if (flying) BayIcon.FILE else if (finished) BayIcon.CHECK else if (active) BayIcon.DOWNLOAD else BayIcon.ERROR,
                    size = IconSize.row,
                    color = if (item.state == DownloadState.FAILED) colors.danger else colors.accent,
                )
            }
            Column(
                Modifier.weight(1f).testTag("download-toast")
                    .pressFeedback { browser.showDownload(item.id) }
                    .clearAndSetSemantics {
                        liveRegion = LiveRegionMode.Polite
                        // The full row keeps the byte count. Announce only state transitions here.
                        contentDescription = if (active) strings.t("downloadToast.started", mapOf("filename" to item.filename))
                        else if (finished) heading
                        else strings.t("downloadToast.showAll", mapOf("filename" to item.filename, "status" to status))
                        role = Role.Button
                    },
            ) {
                BayText(heading, weight = androidx.compose.ui.text.font.FontWeight.Medium, maxLines = 1)
                BayText(status, Modifier.testTag("download-toast-status"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, maxLines = 1)
            }
            if (finished) {
                val label = strings.t("downloadToast.openLabel", mapOf("filename" to item.filename))
                PillButton(strings.t("downloadToast.open"), Modifier.testTag("download-toast-open").semantics { contentDescription = label }, compact = true) {
                    browser.openDownload(item)
                }
            }
        }
        if (active) DownloadProgress(item)
    }
}
