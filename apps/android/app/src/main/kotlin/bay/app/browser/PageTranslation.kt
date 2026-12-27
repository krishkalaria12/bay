package bay.app.browser

import android.app.PendingIntent
import android.os.Build
import android.os.CancellationSignal
import android.view.textclassifier.TextClassificationManager
import android.view.textclassifier.TextLanguage
import android.view.translation.TranslationCapability
import android.view.translation.TranslationContext
import android.view.translation.TranslationManager
import android.view.translation.TranslationRequest
import android.view.translation.TranslationRequestValue
import android.view.translation.TranslationResponse
import android.view.translation.TranslationResponseValue
import android.view.translation.TranslationSpec
import android.view.translation.Translator
import androidx.annotation.RequiresApi
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import bay.app.AppModel
import bay.app.Strings
import bay.app.featureOutcome
import bay.core.BrowserAction
import bay.core.locales
import bay.core.translationFallback
import bay.core.translationLanguage
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextVariant
import bay.engine.BayEngineView
import bay.engine.TranslationRequest as PageTranslationRequest
import bay.engine.translate
import java.util.Locale
import java.util.UUID
import java.util.concurrent.Executor
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONObject

/** Keep framework translation types out of the Android 10 and 11 path. No SDK or background downloads. */
@RequiresApi(31)
private class DeviceProvider(private val manager: TranslationManager, private val executor: Executor) {
    private val pairs = manager.getOnDeviceTranslationCapabilities(TranslationSpec.DATA_FORMAT_TEXT, TranslationSpec.DATA_FORMAT_TEXT)
    private fun language(spec: TranslationSpec) = translationLanguage(spec.locale.toLanguageTag())
    val languages = pairs.flatMap { listOf(language(it.sourceSpec), language(it.targetSpec)) }

    fun pair(source: String, target: String) = pairs.filter {
        language(it.sourceSpec) == source && language(it.targetSpec) == target
    }.maxByOrNull { it.state == TranslationCapability.STATE_ON_DEVICE }

    fun settings(): PendingIntent? = manager.onDeviceTranslationSettingsActivityIntent

    suspend fun open(pair: TranslationCapability): Translator {
        val options = TranslationContext.Builder(pair.sourceSpec, pair.targetSpec).build()
        return suspendCancellableCoroutine<Translator?> { continuation ->
            manager.createOnDeviceTranslator(options, executor) { translator ->
                continuation.resume(translator) { _, dropped, _ -> dropped?.destroy() }
            }
        } ?: error("No translator")
    }

    suspend fun translate(translator: Translator, texts: List<String>): List<String> {
        val request = TranslationRequest.Builder()
            .setTranslationRequestValues(texts.map(TranslationRequestValue::forText)).build()
        val response = suspendCancellableCoroutine<TranslationResponse> { continuation ->
            val signal = CancellationSignal()
            continuation.invokeOnCancellation { signal.cancel() }
            translator.translate(request, signal, executor) {
                if (it.isFinalResponse && continuation.isActive) continuation.resume(it)
            }
        }
        check(response.translationStatus == TranslationResponse.TRANSLATION_STATUS_SUCCESS)
        return texts.indices.map { index ->
            val item = response.translationResponseValues[index]
            check(item != null && item.statusCode == TranslationResponseValue.STATUS_SUCCESS)
            checkNotNull(item.text).toString()
        }
    }
}

internal class PageTranslation(
    private val view: BayEngineView,
    val tab: String,
    val url: String,
    locale: String,
    val automatic: Boolean = false,
) {
    enum class Status { CHECKING, INSTALLED, DOWNLOAD, UNAVAILABLE, FAILED, RUNNING }
    private data class Probe(val language: String, val sample: String)
    private data class Batch(val sequence: Int, val applied: Int, val texts: List<String>)

    private fun decodeBatch(json: String): Batch {
        val result = JSONObject(json)
        val sequence = result.get("sequence") as Int
        val applied = result.get("applied") as Int
        val texts = result.getJSONArray("texts")
        require(sequence > 0 && applied >= 0 && texts.length() <= 12)
        return Batch(sequence, applied, List(texts.length()) { texts.get(it) as String })
    }

    private val id = UUID.randomUUID().toString()
    private var provider: DeviceProvider? = null
    var reported by mutableStateOf(false)
        private set
    private var settings: PendingIntent? = null
    var languages by mutableStateOf(locales().map { it.id.substringBefore('-') })
    var source by mutableStateOf("")
    var target by mutableStateOf(translationLanguage(locale))
    var status by mutableStateOf(Status.CHECKING)
    var revision by mutableIntStateOf(0)
    val running get() = status == Status.RUNNING
    val fallback get() = translationFallback(url, target, view.isPrivate)

    fun current(browser: BrowserModel): Boolean {
        val active = browser.activeTab ?: return false
        return active.id == tab && active.url == url && active.spaceId == view.profile &&
            active.private == view.isPrivate && active.private == browser.app.showingPrivate &&
            !(active.private && browser.locked) && browser.translations[tab] === this &&
            browser.views[tab] === view && browser.navigation[tab]?.url == url
    }

    fun record(browser: BrowserModel, outcome: String) {
        if (!view.isPrivate && current(browser)) browser.app.telemetry.featureOutcome("translation_rule_result", outcome)
    }

    fun wake() { if (running) revision++ }

    suspend fun restore() {
        try {
            view.translate(PageTranslationRequest.Restore(id))
        } catch (_: Exception) {
            // A discarded document already lost its translation state.
            currentCoroutineContext().ensureActive()
        }
    }

    fun download() {
        runCatching { checkNotNull(settings).send() }.onFailure { status = Status.FAILED }
    }

    @RequiresApi(31)
    private suspend fun deviceProvider(): DeviceProvider? {
        val context = view.context.applicationContext
        return withContext(Dispatchers.IO) {
            context.getSystemService(TranslationManager::class.java)?.let { DeviceProvider(it, context.mainExecutor) }
        }
    }

    suspend fun checkPair(browser: BrowserModel) {
        if (!current(browser)) return
        status = Status.CHECKING
        if (Build.VERSION.SDK_INT < 31) {
            status = Status.UNAVAILABLE
            return
        }
        try {
            val probe = JSONObject(view.translate(PageTranslationRequest.Probe(id, url, hintOnly = automatic))).let {
                Probe(it.get("language") as String, it.get("sample") as String)
            }
            val context = view.context.applicationContext
            if (source.isEmpty()) {
                // Android does not guarantee that a system text classifier stays local.
                // Automatic matching uses the document language without passing a sample.
                val hint = translationLanguage(probe.language)
                source = if (automatic) hint else hint.ifEmpty {
                    withContext(Dispatchers.IO) {
                        val classifier = context.getSystemService(TextClassificationManager::class.java)?.textClassifier
                        val detection = classifier?.detectLanguage(TextLanguage.Request.Builder(probe.sample).build())
                        if (detection != null && detection.localeHypothesisCount > 0) translationLanguage(detection.getLocale(0).toLanguageTag()) else ""
                    }
                }
            }
            if (!current(browser)) return
            if (automatic) {
                val saved = browser.app.store.translationPlan(tab, url, source, null).target
                if (saved == null) {
                    browser.stopTranslation(tab)
                    return
                }
                target = saved
            }
            val device = deviceProvider()
            if (!current(browser)) return
            provider = device
            languages = (languages + device?.languages.orEmpty()).distinct()
            val state = device?.pair(source, target)?.state
            if (automatic) {
                val plan = browser.app.store.translationPlan(tab, url, source, target.takeIf { state == TranslationCapability.STATE_ON_DEVICE })
                if (plan.apply) {
                    status = Status.RUNNING
                    return
                }
                if (plan.excluded) record(browser, "excluded")
                if (plan.target != target) {
                    browser.stopTranslation(tab)
                    return
                }
                record(browser, "unsupported")
            }
            status = when (state) {
                TranslationCapability.STATE_ON_DEVICE -> Status.INSTALLED
                TranslationCapability.STATE_AVAILABLE_TO_DOWNLOAD, TranslationCapability.STATE_DOWNLOADING -> {
                    settings = if (automatic) null else withContext(Dispatchers.IO) { device.settings() }
                    if (automatic || settings != null) Status.DOWNLOAD else Status.UNAVAILABLE
                }
                else -> Status.UNAVAILABLE
            }
        } catch (_: Exception) {
            currentCoroutineContext().ensureActive()
            status = Status.FAILED
        }
    }

    @RequiresApi(31)
    suspend fun translate(browser: BrowserModel) {
        try {
            if (!current(browser)) return
            // The user may have removed a pack while this tab was in the background.
            val device = checkNotNull(if (automatic) deviceProvider() else provider)
            if (!current(browser)) return
            val pair = checkNotNull(device.pair(source, target))
            check(pair.state == TranslationCapability.STATE_ON_DEVICE)
            val translator = withTimeout(15_000) { device.open(pair) }
            try {
                var values = emptyList<String>()
                var sequence = 0
                while (true) {
                    currentCoroutineContext().ensureActive()
                    if (!current(browser)) return
                    if (automatic) {
                        val rule = browser.app.store.translationPlan(tab, url, source, target)
                        if (rule.excluded || (!reported && !rule.apply)) {
                            browser.stopTranslation(tab)
                            return
                        }
                    }
                    val result = decodeBatch(view.translate(PageTranslationRequest.Batch(id, sequence, values)))
                    if (!current(browser)) return
                    if (!reported && result.applied > 0) {
                        reported = true
                        if (automatic) record(browser, "applied")
                        if (!view.isPrivate) browser.app.telemetry.browserAction(BrowserAction.TRANSLATION_APPLIED, AppModel.now())
                    }
                    if (result.texts.isEmpty()) break
                    sequence = result.sequence
                    values = withTimeout(30_000) { device.translate(translator, result.texts) }
                }
            } finally {
                translator.destroy()
            }
        } catch (_: Exception) {
            currentCoroutineContext().ensureActive()
            if (!current(browser)) return
            restore()
            currentCoroutineContext().ensureActive()
            if (!current(browser)) return
            status = Status.FAILED
            if (automatic) {
                if (!reported) record(browser, "unsupported")
            } else if (browser.app.activeTabId == tab && browser.panel == null) {
                browser.panel = Panel.TRANSLATION
            }
        }
    }
}

@Composable
internal fun TranslationPanel(browser: BrowserModel, strings: Strings, page: PageTranslation) {
    if (page.current(browser)) key(page) { TranslationContent(browser, strings, page) }
}

@Composable
private fun TranslationContent(browser: BrowserModel, strings: Strings, page: PageTranslation) {
    if (page.running) {
        LaunchedEffect(page.revision) { if (Build.VERSION.SDK_INT >= 31) page.translate(browser) }
        return
    }
    if (page.automatic) {
        LaunchedEffect(page) { if (page.status == PageTranslation.Status.CHECKING) page.checkPair(browser) }
        return
    }
    if (browser.panel != Panel.TRANSLATION) return
    // Re-check after the system's language manager closes.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (page.status == PageTranslation.Status.DOWNLOAD) page.status = PageTranslation.Status.CHECKING
    }
    LaunchedEffect(page.status) { if (page.status == PageTranslation.Status.CHECKING) page.checkPair(browser) }
    var choosing by remember { mutableStateOf<String?>(null) }
    val locale = Locale.forLanguageTag(strings.locale)
    fun name(code: String) = if (code.isEmpty()) strings.t("translation.choose") else Locale.forLanguageTag(code).getDisplayName(locale)
    val title = strings.t("pageMenu.translatePage")
    PanelSheet(true, title, "translation", strings.sheetWords(title), onClose = { browser.panel = null },
        onBack = if (choosing != null) ({ choosing = null }) else null,
    ) {
        if (choosing != null) {
            RowGroup {
                page.languages.sortedBy(::name).forEach { code ->
                    val source = choosing == "source"
                    ActionRow(name(code), "translation-language-$code", selected = code == if (source) page.source else page.target) {
                        if (source) page.source = code else page.target = code
                        choosing = null
                        page.status = PageTranslation.Status.CHECKING
                    }
                }
            }
        } else {
            RowGroup {
                if (Build.VERSION.SDK_INT >= 31) {
                    ActionRow(strings.t("translation.source"), "translation-source", value = name(page.source), choice = true) { choosing = "source" }
                    RowDivider()
                }
                ActionRow(strings.t("translation.target"), "translation-target", value = name(page.target), choice = true) { choosing = "target" }
            }
            when (page.status) {
                PageTranslation.Status.CHECKING -> BayText(strings.t("tabLife.loading"), Modifier.padding(vertical = Space.md))
                PageTranslation.Status.INSTALLED -> RowGroup {
                    ActionRow(strings.t("translation.local"), "translation-start", icon = BayIcon.TRANSLATE) {
                        if (!page.current(browser)) return@ActionRow
                        page.status = PageTranslation.Status.RUNNING
                        browser.panel = null
                    }
                }
                PageTranslation.Status.DOWNLOAD, PageTranslation.Status.UNAVAILABLE, PageTranslation.Status.FAILED -> {
                    if (page.status == PageTranslation.Status.DOWNLOAD) {
                        RowGroup {
                            ActionRow(strings.t("translation.settings"), "translation-download") {
                                if (page.current(browser)) page.download()
                            }
                        }
                    } else {
                        val message = if (page.status == PageTranslation.Status.FAILED) "translation.failed" else "translation.unsupported"
                        BayText(strings.t(message), Modifier.padding(vertical = Space.md), variant = TextVariant.SUBHEAD)
                    }
                    if (page.status == PageTranslation.Status.FAILED) {
                        RowGroup {
                            ActionRow(strings.t("pageError.tryAgain"), "translation-retry") { page.status = PageTranslation.Status.CHECKING }
                        }
                    }
                    page.fallback?.let { fallback ->
                        BayText(strings.t("translation.disclosure"), Modifier.padding(vertical = Space.md), variant = TextVariant.SUBHEAD)
                        RowGroup {
                            ActionRow(strings.t("translation.web"), "translation-web") {
                                if (page.current(browser) && !page.automatic) {
                                    browser.panel = null
                                    browser.app.telemetry.browserAction(BrowserAction.TRANSLATION_WEB, AppModel.now())
                                    browser.navigate(page.tab, fallback)
                                }
                            }
                        }
                    }
                }
                PageTranslation.Status.RUNNING -> Unit
            }
        }
    }
}

/** The active tab's composition owns the worker. A sleeping tab gets a fresh
 * availability check when its newly mounted document finishes loading. */
internal fun BrowserModel.considerTranslation(tab: String, url: String) {
    if (Build.VERSION.SDK_INT < 31 || translations[tab] != null) return
    val view = views[tab] ?: return
    val plan = app.store.translationPlan(tab, url, "", null)
    if (plan.excluded && !view.isPrivate) app.telemetry.featureOutcome("translation_rule_result", "excluded")
    if (plan.detect) translations[tab] = PageTranslation(view, tab, url, strings.locale, automatic = true)
}

@Composable
internal fun TranslationMenuRows(browser: BrowserModel, strings: Strings) {
    val tab = browser.app.activeTabId
    val url = browser.activeUrl
    val page = browser.translations[tab]
    val store = browser.app.store
    var rule by remember(tab, url, page, page?.source) { mutableStateOf(store.translationPlan(tab, url, page?.source.orEmpty(), null)) }
    if (page != null && !rule.excluded && (rule.target == page.target || (page.running && page.reported))) {
        val locale = Locale.forLanguageTag(strings.locale)
        val title = strings.t("translation.always", mapOf(
            "source" to Locale.forLanguageTag(page.source).getDisplayName(locale),
            "target" to Locale.forLanguageTag(page.target).getDisplayName(locale),
        ))
        val enabled = rule.target == page.target
        ActionRow(title, "translation-always", toggle = enabled) {
            if (page.current(browser) && store.setTranslationPair(tab, url, page.source, page.target, !enabled)) {
                rule = store.translationPlan(tab, url, page.source, null)
                if (enabled && !page.running) browser.stopTranslation(tab)
            }
        }
    }
    if (page?.running == true || rule.excluded || rule.detect) {
        ActionRow(strings.t("translation.never"), "translation-never", toggle = rule.excluded) {
            if (browser.app.activeTabId == tab && browser.activeUrl == url && store.setTranslationExcluded(tab, url, !rule.excluded)) {
                browser.stopTranslation(tab)
                rule = store.translationPlan(tab, url, "", null)
                if (!rule.excluded) browser.considerTranslation(tab, url)
            }
        }
    }
}
