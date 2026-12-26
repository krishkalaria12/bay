package bay.app.browser

import android.text.format.DateUtils
import bay.app.AppModel
import bay.core.SyncedTabMatch
import bay.core.SyncedTabSource

internal fun AppModel.syncedTabMatches(query: String): List<SyncedTabMatch> =
    if (syncView.types.tabs && syncView.devices.isNotEmpty() && query.isNotBlank()) {
        sync.tabMatches(activeSpaceId, query, AppModel.now())
    } else {
        emptyList()
    }

/** Its devices, how long ago it was read there, and its address. */
internal val SyncedTabMatch.where: String
    get() = listOfNotNull(sources.joinToString(", ") { it.name }, sources.firstOrNull()?.age, displayUrl(url)).joinToString(" · ")

internal val SyncedTabSource.age: String
    get() = DateUtils.getRelativeTimeSpanString(activeMs, AppModel.now(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()
