package bay.app.browser

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced
import java.util.WeakHashMap
import kotlin.math.roundToInt
import kotlinx.coroutines.channels.Channel

/** Session-only. No query, history URL or view reference survives a panel being closed. */
private data class PanelKey(val panel: String, val filter: Int)
private val sessions = WeakHashMap<BrowserModel, LinkedHashMap<PanelKey, PanelPosition>>()

internal class PanelPosition {
    var top = 0
    var rows: Map<Int, Int> = emptyMap()

    /** On deletion, prefer the following row over an equally close preceding one. */
    fun restore(next: Map<Int, Int>): Int {
        if (top <= 0 || rows.isEmpty() || rows == next) return top
        val ordered = rows.entries.sortedBy { it.value }
        val at = ordered.indexOfLast { it.value <= top }.coerceAtLeast(0)
        val offset = top - ordered[at].value
        for (distance in ordered.indices) {
            val after = ordered.getOrNull(at + distance)?.let { next[it.key] }
            val before = ordered.getOrNull(at - distance)?.let { next[it.key] }
            val y = after ?: before ?: continue
            return (y + offset).coerceAtLeast(0)
        }
        return 0
    }
}

/** Measure in content coordinates, independent of status bars, sheet drags and window insets. */
internal class PanelScroll(private val saved: PanelPosition, private val focus: String?) {
    private val scroll = ScrollState(saved.top)
    private var content: LayoutCoordinates? = null
    private val rows = mutableMapOf<Int, LayoutCoordinates>()
    private val changes = Channel<Unit>(Channel.CONFLATED)
    /** How far down the list is. */
    val offset: Int get() = scroll.value
    val modifier = Modifier.verticalScroll(scroll).onPlaced { content = it }

    @Composable
    fun row(id: String): Modifier {
        val key = id.hashCode()
        DisposableEffect(this, key) {
            onDispose {
                rows.remove(key)
                changes.trySend(Unit)
            }
        }
        return Modifier.onPlaced {
            rows[key] = it
            changes.trySend(Unit)
        }
    }

    suspend fun follow() {
        var measured = false
        for (change in changes) {
            // Wait until siblings have been placed, including headers and any wrapped text.
            withFrameNanos { }
            val root = content?.takeIf { it.isAttached } ?: continue
            val next = rows.filterValues { it.isAttached }.mapValues { (_, row) ->
                root.localPositionOf(row, Offset.Zero).y.roundToInt()
            }
            if (measured) saved.top = scroll.value
            // An explicit search destination takes priority over the last reading position.
            val match = if (!measured && focus != null) next[focus.hashCode()] else null
            val target = match?.let { (it - scroll.viewportSize / 3).coerceAtLeast(0) } ?: saved.restore(next)
            measured = true
            saved.rows = next
            if (target != saved.top && !scroll.isScrollInProgress) scroll.scrollTo(target)
            saved.top = scroll.value
        }
    }

    fun save() {
        saved.top = scroll.value
    }
}

@Composable
internal fun rememberPanelScroll(
    browser: BrowserModel,
    panel: String,
    query: String = "",
    cleared: Boolean = false,
    focus: String? = null,
): PanelScroll {
    val key = PanelKey(panel, query.trim().lowercase().hashCode())
    val position = remember(browser, key, cleared, focus) {
        val cache = sessions.getOrPut(browser) { LinkedHashMap(32, 0.75f, true) }
        if (cleared) cache.keys.removeAll { it.panel == panel }
        val saved = cache.getOrPut(key) { PanelPosition() }
        if (cache.size > 32) cache.remove(cache.keys.first())
        PanelScroll(saved, focus)
    }
    DisposableEffect(position) { onDispose { position.save() } }
    LaunchedEffect(position) { position.follow() }
    return position
}
