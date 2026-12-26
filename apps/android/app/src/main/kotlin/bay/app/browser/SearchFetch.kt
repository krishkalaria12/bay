package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.app.AppModel
import bay.core.HttpRequest
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Answers that follow typing, asked a moment after it stops with the latest kept: the engine's suggestions, or the
 * site's own results while the field shows its chip (IMDb's titles, Wikipedia's articles).
 */
internal class TypingFetch<Item>(private val app: AppModel, private val scope: CoroutineScope) {
    var items by mutableStateOf(emptyList<Item>())
        private set

    private var asking: Job? = null

    /** Asks `url`, reading its answer with `parse`; no address (nothing typed, suggestions off) clears the answer. */
    fun request(url: String?, parse: (String) -> List<Item>) {
        asking?.cancel()
        if (url == null) {
            items = emptyList()
            return
        }
        asking = scope.launch {
            delay(PAUSE_MS)
            val response = runCatching { app.http.send(HttpRequest("GET", url, emptyMap(), null, true, TIMEOUT_MS)) }.getOrNull()
            if (isActive && response?.status?.toInt() == 200) items = parse(response.body.decodeToString())
        }
    }

    private companion object {
        /** How long typing has to pause before anything is asked. */
        const val PAUSE_MS = 120L
        const val TIMEOUT_MS = 4000u
    }
}
