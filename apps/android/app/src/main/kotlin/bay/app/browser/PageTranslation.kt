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
import bay.core.BrowserAction
import bay.core.locales
import bay.core.translationFallback
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextVariant
import bay.engine.BayEngineView
import bay.engine.PageScript
import bay.engine.runScript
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
    val languages = pairs.flatMap { listOf(it.sourceSpec.locale.language, it.targetSpec.locale.language) }

    fun pair(source: String, target: String) = pairs.filter {
        it.sourceSpec.locale.language == source && it.targetSpec.locale.language == target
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

internal class PageTranslation(private val view: BayEngineView, val tab: String, val url: String, locale: String) {
    enum class Status { CHECKING, INSTALLED, DOWNLOAD, UNAVAILABLE, FAILED, RUNNING }
    private val id = UUID.randomUUID().toString()
    private var provider: DeviceProvider? = null
    private var reported = false
    private var settings: PendingIntent? = null
    var languages by mutableStateOf(locales().map { it.id.substringBefore('-') })
    var source by mutableStateOf("")
    var target by mutableStateOf(locale.substringBefore('-'))
    var status by mutableStateOf(Status.CHECKING)
    var revision by mutableIntStateOf(0)
    val running get() = status == Status.RUNNING
    val fallback get() = translationFallback(url, target, view.isPrivate)

    fun wake() { if (running) revision++ }

    suspend fun restore() {
        try {
            view.runScript(PageScript.TRANSLATE_PAGE, mapOf("op" to "restore", "id" to id))
        } catch (_: Exception) {
            // A discarded document already lost its translation state.
            currentCoroutineContext().ensureActive()
        }
    }

    fun download() {
        runCatching { checkNotNull(settings).send() }.onFailure { status = Status.FAILED }
    }

    suspend fun checkPair() {
        status = Status.CHECKING
        if (Build.VERSION.SDK_INT < 31) {
            status = Status.UNAVAILABLE
            return
        }
        try {
            val probe = JSONObject(view.runScript(PageScript.TRANSLATE_PAGE, mapOf("op" to "probe", "id" to id)))
            val context = view.context.applicationContext
            if (source.isEmpty()) {
                val hint = Locale.forLanguageTag(probe.optString("language")).language
                source = hint.ifEmpty {
                    withContext(Dispatchers.IO) {
                        val classifier = context.getSystemService(TextClassificationManager::class.java)?.textClassifier
                        val detection = classifier?.detectLanguage(TextLanguage.Request.Builder(probe.getString("sample")).build())
                        if (detection != null && detection.localeHypothesisCount > 0) detection.getLocale(0).language else ""
                    }
                }
            }
            val device = withContext(Dispatchers.IO) {
                context.getSystemService(TranslationManager::class.java)?.let { DeviceProvider(it, context.mainExecutor) }
            }
            provider = device
            languages = (languages + device?.languages.orEmpty()).distinct()
            status = when (device?.pair(source, target)?.state) {
                TranslationCapability.STATE_ON_DEVICE -> Status.INSTALLED
                TranslationCapability.STATE_AVAILABLE_TO_DOWNLOAD, TranslationCapability.STATE_DOWNLOADING -> {
                    settings = withContext(Dispatchers.IO) { device.settings() }
                    if (settings != null) Status.DOWNLOAD else Status.UNAVAILABLE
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
            val device = checkNotNull(provider)
            val pair = checkNotNull(device.pair(source, target))
            check(pair.state == TranslationCapability.STATE_ON_DEVICE)
            val translator = withTimeout(15_000) { device.open(pair) }
            try {
                var values = emptyList<String>()
                var sequence = 0
                while (true) {
                    currentCoroutineContext().ensureActive()
                    val args = mapOf("op" to "batch", "id" to id, "sequence" to sequence, "values" to values)
                    val result = JSONObject(view.runScript(PageScript.TRANSLATE_PAGE, args))
                    if (!reported && result.getInt("applied") > 0) {
                        reported = true
                        if (!view.isPrivate) browser.app.telemetry.browserAction(BrowserAction.TRANSLATION_APPLIED, AppModel.now())
                    }
                    val texts = result.getJSONArray("texts")
                    if (texts.length() == 0) break
                    sequence = result.getInt("sequence")
                    values = withTimeout(30_000) { device.translate(translator, List(texts.length(), texts::getString)) }
                }
            } finally {
                translator.destroy()
            }
        } catch (_: Exception) {
            currentCoroutineContext().ensureActive()
            if (browser.translations[tab] !== this) return
            restore()
            currentCoroutineContext().ensureActive()
            if (browser.translations[tab] !== this) return
            status = Status.FAILED
            if (browser.app.activeTabId == tab && browser.panel == null) browser.panel = Panel.TRANSLATION
        }
    }
}

@Composable
internal fun TranslationPanel(browser: BrowserModel, strings: Strings, page: PageTranslation) {
    key(page) { TranslationContent(browser, strings, page) }
}

@Composable
private fun TranslationContent(browser: BrowserModel, strings: Strings, page: PageTranslation) {
    if (page.running) {
        LaunchedEffect(page.revision) { if (Build.VERSION.SDK_INT >= 31) page.translate(browser) }
        return
    }
    if (browser.panel != Panel.TRANSLATION) return
    // Re-check after the system's language manager closes.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (page.status == PageTranslation.Status.DOWNLOAD) page.status = PageTranslation.Status.CHECKING
    }
    LaunchedEffect(page.status) { if (page.status == PageTranslation.Status.CHECKING) page.checkPair() }
    var choosing by remember { mutableStateOf<String?>(null) }
    val locale = Locale.forLanguageTag(strings.locale)
    fun name(code: String) = if (code.isEmpty()) strings.t("translation.choose") else Locale.forLanguageTag(code).getDisplayLanguage(locale)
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
                    ActionRow(strings.t("translation.source"), "translation-source", value = name(page.source), chevron = true) { choosing = "source" }
                    RowDivider()
                }
                ActionRow(strings.t("translation.target"), "translation-target", value = name(page.target), chevron = true) { choosing = "target" }
            }
            when (page.status) {
                PageTranslation.Status.CHECKING -> BayText(strings.t("tabLife.loading"), Modifier.padding(vertical = Space.md))
                PageTranslation.Status.INSTALLED -> RowGroup {
                    ActionRow(strings.t("translation.local"), "translation-start", icon = BayIcon.TRANSLATE) {
                        page.status = PageTranslation.Status.RUNNING
                        browser.panel = null
                    }
                }
                PageTranslation.Status.DOWNLOAD, PageTranslation.Status.UNAVAILABLE, PageTranslation.Status.FAILED -> {
                    if (page.status == PageTranslation.Status.DOWNLOAD) {
                        RowGroup { ActionRow(strings.t("translation.settings"), "translation-download", onClick = page::download) }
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
                                if (browser.app.activeTabId == page.tab && browser.activeUrl == page.url && browser.translations[page.tab] === page) {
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
