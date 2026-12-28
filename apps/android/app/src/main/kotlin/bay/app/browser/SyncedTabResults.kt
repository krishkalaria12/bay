package bay.app.browser

import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.window.Dialog
import bay.app.AppModel
import bay.app.featureOutcome
import bay.app.locked
import bay.core.BrowserAction
import bay.core.HandoffChoice
import bay.core.HandoffOffer
import bay.core.SyncView
import bay.core.SyncedTabMatch
import bay.core.SyncedTabSource
import bay.design.*
import java.util.UUID

internal val AppModel.spaceSyncView: SyncView
    get() = when {
        showingPrivate || leavingSync -> syncView.copy(remoteTabs = emptyList())
        activeSpaceId == "personal" -> syncView
        else -> sync.viewForSpace(activeSpaceId)
    }

internal fun AppModel.syncedTabMatches(query: String): List<SyncedTabMatch> =
    if (!leavingSync && syncView.types.tabs && syncView.devices.isNotEmpty() && query.isNotBlank()) {
        sync.tabMatches(activeSpaceId, query, AppModel.now())
    } else {
        emptyList()
    }

internal val SyncedTabMatch.where: String
    get() = listOfNotNull(sources.joinToString(", ") { it.name }, sources.firstOrNull()?.age, displayUrl(url)).joinToString(" · ")

internal fun snapshotAge(seen: Long): String =
    DateUtils.getRelativeTimeSpanString(seen, AppModel.now(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()

internal val SyncedTabSource.age: String get() = snapshotAge(seenMs)

internal fun BrowserModel.reviewHandoff(space: String, device: String, url: String, widgetKey: String? = null) {
    if (privateShowing || searching?.privately == true) return
    if (context.locked()) return handoffFailed(widgetKey != null, locked = true)
    handoff = if (app.leavingSync) null else app.sync.handoff(space, device, url, widgetKey, AppModel.now())
    if (handoff == null) handoffFailed(widgetKey != null)
}

internal fun BrowserModel.handoffFailed(widget: Boolean, locked: Boolean = false) {
    handoff = null
    showToast(strings.t(if (locked) "handoff.locked" else "handoff.stale"))
    if (widget) app.telemetry.featureOutcome("widget_open_result", if (locked) "locked" else "stale")
}

private fun BrowserModel.acceptHandoff(offer: HandoffOffer, choice: HandoffChoice) {
    if (handoff != offer) return
    handoff = null
    if (privateShowing || searching?.privately == true) return
    if (context.locked()) return handoffFailed(offer.widget, locked = true)
    val id = UUID.randomUUID().toString()
    val action = if (app.leavingSync) null else app.sync.handoffAction(offer, choice, id, AppModel.now())
    if (action == null) return handoffFailed(offer.widget)
    val blank = activeTab?.takeIf { !it.private && it.url.isEmpty() && it.spaceId == offer.spaceId }?.id
    if (choice != HandoffChoice.SWITCH_LOCAL || offer.localId != app.activeTabId) leaveCurrentTab()
    if (!app.dispatch(action)) return handoffFailed(offer.widget)
    if (choice == HandoffChoice.RESUME) app.reading.resumeSynced(offer.spaceId, id, offer.source.url, false, offer.source.percent)
    if (offer.localId == null) blank?.let(::close)
    didSelectTab()
    val event = when (choice) {
        HandoffChoice.SWITCH_LOCAL -> BrowserAction.REMOTE_TAB_SWITCHED
        HandoffChoice.RESUME -> BrowserAction.REMOTE_TAB_RESUMED
        HandoffChoice.FROM_START -> if (offer.localId == null) BrowserAction.REMOTE_TAB_OPENED else BrowserAction.REMOTE_TAB_COPIED
    }
    app.telemetry.browserAction(event, AppModel.now())
    if (offer.widget) {
        val outcome = when (choice) {
            HandoffChoice.SWITCH_LOCAL -> "switched"
            HandoffChoice.RESUME -> "resumed"
            HandoffChoice.FROM_START -> "opened"
        }
        app.telemetry.featureOutcome("widget_open_result", outcome)
    }
}

@OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
@Composable
internal fun HandoffDialog(browser: BrowserModel) {
    val offer = browser.handoff ?: return
    if (browser.privateShowing || browser.searching?.privately == true) {
        LaunchedEffect(offer) { browser.handoff = null }
        return
    }
    val sync = browser.app.syncView
    if (browser.app.activeSpaceId != offer.originId || !sync.types.tabs || sync.devices.none { it.id == offer.source.deviceId }) {
        LaunchedEffect(offer) { browser.handoffFailed(offer.widget) }
        return
    }
    val strings = browser.strings
    val source = offer.source
    val space = browser.app.spaces.firstOrNull { it.id == offer.spaceId }?.let { spaceName(it, strings) }
    val status = if (offer.offline) strings.t("sync.status.offline") else null
    Dialog(onDismissRequest = { browser.handoff = null }) {
        Column(
            Modifier.fillMaxWidth().background(Theme.colors.background, RoundedCornerShape(Radius.card))
                .verticalScroll(rememberScrollState()).padding(Space.lg).semantics { testTagsAsResourceId = true },
            verticalArrangement = Arrangement.spacedBy(Space.md),
        ) {
            BayText(listOfNotNull(status, source.name, space, source.age).joinToString(" · "), variant = TextVariant.HEADLINE)
            BayText(displayUrl(source.url), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 3)
            RowGroup {
                if (offer.localId != null) ActionRow(strings.t("handoff.switch"), "handoff-switch") {
                    browser.acceptHandoff(offer, HandoffChoice.SWITCH_LOCAL)
                }
                ActionRow(strings.t(if (offer.localId == null) "handoff.start" else "handoff.copy"), "handoff-start") {
                    browser.acceptHandoff(offer, HandoffChoice.FROM_START)
                }
                if (source.percent > 0) {
                    val label = strings.t("handoff.resume", mapOf("device" to source.name, "percent" to source.percent.toString()))
                    ActionRow(label, "handoff-resume") { browser.acceptHandoff(offer, HandoffChoice.RESUME) }
                }
                ActionRow(strings.t("tabs.cancel"), "handoff-cancel") { browser.handoff = null }
            }
        }
    }
}
