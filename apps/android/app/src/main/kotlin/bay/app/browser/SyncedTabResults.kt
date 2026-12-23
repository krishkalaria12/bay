package bay.app.browser

import android.text.format.DateUtils
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import bay.app.AppModel
import bay.app.Strings
import bay.core.SyncedTabMatch
import bay.core.SyncedTabSource
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme

internal fun AppModel.syncedTabMatches(query: String): List<SyncedTabMatch> =
    if (syncView.types.tabs && syncView.devices.isNotEmpty() && query.isNotBlank()) {
        sync.tabMatches(activeSpaceId, query, AppModel.now())
    } else {
        emptyList()
    }

/** Use a local icon. Merely searching the cache must not contact a site visited on another device. */
@Composable
internal fun SyncedTabResults(browser: BrowserModel, strings: Strings, matches: List<SyncedTabMatch>) {
    var expanded by remember { mutableStateOf<String?>(null) }
    BayText(
        strings.t("search.otherDevices"),
        Modifier.padding(horizontal = Space.md).padding(top = Space.sm),
        variant = TextVariant.FOOTNOTE,
        color = Theme.colors.muted,
    )
    matches.forEachIndexed { index, match ->
        val first = match.sources.first()
        val choices = match.sources.size > 1 || first.percent > 0
        val devices = match.sources.joinToString(", ") { it.name }
        ActionRow(
            match.title, "synced-tab-$index", icon = BayIcon.SYNC,
            detail = "$devices · ${age(first)} · ${bay.core.displayUrl(match.url)}", chevron = choices,
        ) {
            if (choices) {
                expanded = if (expanded == match.url) null else match.url
            } else {
                browser.openSyncedTab(match, first)
            }
        }
        if (choices && expanded == match.url) {
            match.sources.forEachIndexed { offset, source ->
                val id = "synced-tab-$index-$offset"
                ActionRow(
                    strings.t("search.openSynced", mapOf("device" to source.name)), id,
                    icon = BayIcon.LINK, detail = age(source).toString(),
                ) { browser.openSyncedTab(match, source) }
                if (source.percent > 0) {
                    ActionRow(
                        strings.t("search.resumeSynced", mapOf("percent" to source.percent.toString())),
                        "$id-resume", icon = BayIcon.READER, detail = source.name,
                    ) { browser.openSyncedTab(match, source, resume = true) }
                }
            }
        }
    }
}

private fun age(source: SyncedTabSource): CharSequence = DateUtils.getRelativeTimeSpanString(
    source.activeMs, AppModel.now(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE,
)
