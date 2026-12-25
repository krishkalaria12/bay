package bay.app.browser

import bay.core.DownloadItem
import bay.core.DownloadState

/** What the bar's menu button says of the downloads: how far they are, or that one is there and hasn't been seen. */
internal class DownloadMark(val progress: Float?, val finished: Boolean)

/** Files still coming in go first, as one ring for all; without a size for each there's no telling how far they are. */
internal fun downloadMark(items: List<DownloadItem>, fresh: Set<String>): DownloadMark? {
    val coming = items.filter { it.state == DownloadState.DOWNLOADING }
    if (coming.isEmpty()) return if (items.any { it.id in fresh && it.state == DownloadState.FINISHED }) DownloadMark(1f, finished = true) else null
    if (coming.any { it.total <= 0 }) return DownloadMark(null, finished = false)
    return DownloadMark((coming.sumOf { it.received }.toFloat() / coming.sumOf { it.total }).coerceIn(0f, 1f), finished = false)
}
