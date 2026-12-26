package bay.app.browser

import android.app.ActivityManager
import android.content.BroadcastReceiver
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.os.PowerManager
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import bay.app.AppModel
import bay.core.BrowserAction
import bay.core.BrowserTab
import bay.core.DownloadEvent
import bay.core.DownloadEventState
import bay.core.DownloadState
import bay.core.PageActivity
import bay.core.PagePressure
import bay.core.TabScheduler
import bay.engine.BayEngineView
import bay.engine.RendererState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

/** An unanswered frame is not proof that the page is idle. Give the queue a chance to try a different page. */
internal class SleepProbeBackoff {
    private val until = mutableMapOf<String, Long>()
    fun verified(id: String, answer: Boolean?, now: Long): Boolean {
        if (answer == true) until.remove(id) else until[id] = now + 10_000
        return answer == true
    }
    fun expire(now: Long) { until.entries.removeAll { now >= it.value } }
    fun blocks(id: String) = id in until
    fun pending() = until.isNotEmpty()
    fun remove(id: String) { until.remove(id) }
    fun clear() = until.clear()
}

/** One queue for all Spaces. The core decides which views to admit and which single view to release. */
internal class TabLifecycle(
    private val context: Context,
    private val browser: BrowserModel,
    private val scope: CoroutineScope,
    private val views: Map<String, BayEngineView>,
    private val capture: suspend (String) -> Unit,
    private val release: (String) -> Unit,
) : ComponentCallbacks2 {
    private val app get() = browser.app
    private val scheduler = TabScheduler()
    private val probes = SleepProbeBackoff()
    private val power = context.getSystemService(PowerManager::class.java)
    private val manager = context.getSystemService(ActivityManager::class.java)
    private val memory = ActivityManager.MemoryInfo().also { manager?.getMemoryInfo(it) }
    private val memoryMb = (memory.totalMem / (1024 * 1024)).toInt()
    private var pressure = PagePressure.NORMAL
    private var resetPressure: Job? = null
    private var retirement: Job? = null
    private var poll: Job? = null
    private var refresh: Job? = null
    private val kept = mutableStateMapOf<String, Boolean>()
    private val transfers = mutableMapOf<String, String>()
    private val pending = mutableMapOf<String, Pair<String, Long>>()
    private var reasons by mutableStateOf(emptyMap<String, String>())
    private val renderers = mutableStateMapOf<String, RendererState>()
    val renderer get() = renderers[app.activeTabId]

    private val powerChanges = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = changed()
    }

    init {
        context.registerComponentCallbacks(this)
        ContextCompat.registerReceiver(
            context, powerChanges, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED,
        )
    }

    override fun onConfigurationChanged(newConfig: Configuration) = Unit

    @Deprecated("Older devices still report memory pressure here.")
    override fun onLowMemory() = trim(PagePressure.CRITICAL)

    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        when {
            level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN -> return
            level >= ComponentCallbacks2.TRIM_MEMORY_MODERATE || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL ->
                trim(PagePressure.CRITICAL)
            level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE -> trim(PagePressure.WARNING)
        }
    }

    private fun trim(next: PagePressure) {
        if (pressure != PagePressure.CRITICAL) pressure = next
        changed()
        resetPressure?.cancel()
        resetPressure = scope.launch {
            delay(30_000)
            pressure = PagePressure.NORMAL
            changed()
        }
    }

    /** Let Chromium finish delivering callbacks before removing a view or starting another load. */
    fun changed() {
        if (refresh?.isActive == true) return
        refresh = scope.launch { browser.refreshMounted() }
    }

    fun request(id: String) = scheduler.request(id)

    fun requestMany(ids: List<String>) = scheduler.requestMany(ids)

    fun reason(id: String): String = when (val status = reasons[id]) {
        "visible" -> "active"
        null -> "sleeping"
        else -> status
    }

    fun kept(id: String) = kept[id] == true

    fun keep(id: String, value: Boolean) {
        if (id !in app.tabSpaces) return
        if (value) {
            kept[id] = true
            request(id)
            count(id, BrowserAction.TAB_KEEP_AWAKE)
        } else kept.remove(id)
        browser.refreshMounted()
    }

    fun wake(id: String) {
        if (id !in app.tabSpaces || reason(id) != "sleeping") return
        request(id)
        count(id, BrowserAction.TAB_WAKE)
        browser.refreshMounted()
    }

    fun sleep(id: String) {
        if (id == app.activeTabId || reason(id) != "warm") return
        scheduler.sleep(id)
        browser.refreshMounted()
    }

    private fun count(id: String, action: BrowserAction) {
        if (app.allTabs.any { it.id == id && !it.private }) app.telemetry.browserAction(action, AppModel.now())
    }

    fun rendererChanged(id: String, state: RendererState) {
        val previous = renderers[id]
        when (state) {
            RendererState.RECOVERING, RendererState.STOPPED -> renderers[id] = state
            RendererState.RECOVERED, RendererState.NAVIGATED -> renderers.remove(id)
        }
        if (state == RendererState.STOPPED && previous != state) count(id, BrowserAction.RENDERER_STOPPED)
        if (state == RendererState.RECOVERED) count(id, BrowserAction.RENDERER_RECOVERED)
        changed()
    }

    /** The per-view download callback and the engine-wide start can arrive in either order. */
    fun download(id: String, url: String) {
        val tab = app.allTabs.firstOrNull { it.id == id } ?: return
        val item = app.store.downloads().firstOrNull {
            it.state == DownloadState.DOWNLOADING && it.url == url && it.private == tab.private &&
                (it.profile == null || it.profile?.substringBefore('/') == tab.spaceId)
        }
        if (item != null) transfers[item.id] = id
        else pending[id] = url to SystemClock.elapsedRealtime()
        changed()
    }

    fun update(event: DownloadEvent) {
        if (event.state == DownloadEventState.STARTED) {
            val tab = app.allTabs.firstOrNull {
                pending[it.id]?.first == event.url && it.private == event.private &&
                    (event.profile == null || event.profile?.substringBefore('/') == it.spaceId)
            } ?: return
            pending.remove(tab.id)
            transfers[event.id] = tab.id
        } else if (transfers.remove(event.id) == null) return
        changed()
    }

    fun detached(id: String) {
        probes.remove(id)
        pending.remove(id)
        transfers.values.removeAll { it == id }
        renderers.remove(id)
    }

    /** Awake for now: it couldn't say it's idle, or its page waits on an answer that only a visit to the tab gives. */
    private fun held(id: String) = probes.blocks(id) || browser.requests.asks(id)

    private fun activity(tab: BrowserTab): PageActivity {
        val id = tab.id
        val work = views[id]?.work
        val resident = id == app.activeTabId || id in browser.mounted || id in views
        return PageActivity(
            id = id, visible = id == app.activeTabId, resident = resident,
            loading = resident && (renderers[id] == RendererState.RECOVERING || (browser.navigation[id]?.isLoading ?: true)),
            draft = work?.draft == true, transfer = work?.transfer == true || id in pending || id in transfers.values,
            call = work?.call == true, media = work?.media == true || browser.media[id]?.report?.playing == true,
            pip = work?.pip == true, kept = kept(id) || held(id), recent = tab.lastVisit,
        )
    }

    fun plan(): List<String> {
        val now = SystemClock.elapsedRealtime()
        probes.expire(now)
        probes.remove(app.activeTabId)
        pending.entries.removeAll { now - it.value.second >= 15_000 }
        kept.keys.retainAll(app.tabSpaces.keys)
        if (pressure == PagePressure.NORMAL && now - lastSample >= 2_000) {
            manager?.getMemoryInfo(memory)
            if (memory.lowMemory) trim(PagePressure.CRITICAL)
            lastSample = now
        }
        val pages = app.allTabs.filter { it.url.isNotEmpty() }.map(::activity)
        val plan = scheduler.plan(pages, pressure, memoryMb, power?.isPowerSaveMode == true, now)
        reasons = plan.reasons.mapValues { (id, reason) -> if (reason == "kept" && held(id) && !kept(id)) "protected" else reason }
        val active = app.activeTabId
        for (id in plan.live) {
            if (id != active && id !in browser.mounted && id !in views) count(id, BrowserAction.BACKGROUND_LOAD)
        }
        val id = plan.retire
        if (id != null && retirement?.isActive != true) {
            val view = views[id]
            val profile = app.tabSpaces[id]
            val document = view?.documentToken
            fun eligible(): Boolean {
                if (views[id] !== view || view?.documentToken !== document || app.tabSpaces[id] != profile) return false
                val current = app.allTabs.firstOrNull { it.id == id && it.url.isNotEmpty() } ?: return false
                return scheduler.canSleep(activity(current))
            }
            retirement = scope.launch {
                // Yield a frame between releases. A reselected page invalidates the core's retirement.
                delay(16)
                if (!eligible()) return@launch
                if (view != null) {
                    // Advance to another candidate when a child cannot confirm its state.
                    val current = withTimeoutOrNull(500) {
                        suspendCancellableCoroutine<Boolean> { check ->
                            view.checkFrames { if (check.isActive) check.resumeWith(Result.success(it)) }
                        }
                    }
                    if (!eligible() || !probes.verified(id, current, SystemClock.elapsedRealtime())) return@launch
                }
                if (plan.snapshot && pressure != PagePressure.CRITICAL && view != null) capture(id)
                if (isActive && eligible()) {
                    release(id)
                    count(id, BrowserAction.TAB_SLEEP)
                }
            }.also { job -> job.invokeOnCompletion { if (!job.isCancelled) changed() } }
        }
        if ((plan.waiting || pending.isNotEmpty() || probes.pending()) && poll?.isActive != true) {
            poll = scope.launch {
                delay(1_000)
                changed()
            }
        }
        return plan.live.sortedByDescending { it == active }
    }

    private var lastSample = -2_000L

    fun clear() {
        refresh?.cancel()
        poll?.cancel()
        retirement?.cancel()
        probes.clear()
        pending.clear()
        transfers.clear()
        renderers.clear()
        kept.clear()
        reasons = emptyMap()
        scheduler.plan(emptyList(), pressure, memoryMb, false, SystemClock.elapsedRealtime())
    }

    fun dispose() {
        context.unregisterComponentCallbacks(this)
        context.unregisterReceiver(powerChanges)
        scheduler.close()
    }
}
