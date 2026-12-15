package bay.app

import android.content.ComponentCallbacks2
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.BrowserModel
import bay.app.browser.Overlay
import bay.engine.BayEngineView
import bay.engine.RendererState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.bay.engine.BayTabClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The application has no test control endpoint. Use the real page and inject losses only from the test APK. */
@RunWith(AndroidJUnit4::class)
class TabLifecycleTest {
    @get:Rule val rule = createEmptyComposeRule()

    private val page = """<!doctype html><title>Ready</title><body style="background:coral">
        <form><input id="draft" name="draft"></form><h1>Visible page</h1></body>"""

    private fun fixture(test: (BrowserModel, String) -> Unit) {
        assumeTrue(BuildConfig.BAY_LAB)
        withFixture(page) { origin ->
            seedSession(InstrumentationRegistry.getInstrumentation().targetContext, origin, count = 4)
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                lateinit var browser: BrowserModel
                scenario.onActivity { browser = it.browser }
                await { browser.activeNavigation.title == "Ready" && !browser.activeNavigation.isLoading }
                test(browser, origin)
            }
        }
    }

    private fun await(check: () -> Boolean) = rule.waitUntil(20_000) { rule.runOnUiThread(check) }

    private fun script(view: BayEngineView, source: String) = runBlocking {
        withTimeout(5_000) { withContext(Dispatchers.Main) { view.evaluate(source) } }
    }

    @Test fun outlineNavigatesRepeatedNestedHeadings() = fixture { browser, _ ->
        val view = rule.runOnUiThread { browser.view(checkNotNull(browser.activeTab)) }
        script(view, """
            document.body.insertAdjacentHTML('beforeend', '<h2>Topic</h2><p style="height:160vh">Before</p>' +
                '<h3>Topic</h3><p style="height:120vh">After</p>');
            return true;
        """.trimIndent())
        val visible = "const r = document.querySelector('h3').getBoundingClientRect(); return r.top >= -1 && r.bottom < innerHeight;"
        assertEquals("false", script(view, visible))
        rule.onNodeWithTag("bar-more").performClick()
        rule.waitUntil(10_000) { rule.onNodeWithTag("page-outline").isDisplayed() }
        rule.onNodeWithTag("page-outline").performScrollTo().performClick()
        rule.onNodeWithTag("outline-2").assertTextEquals("Topic (2)").performClick()
        rule.waitUntil(10_000) { script(view, visible) == "true" }
    }

    @Suppress("DEPRECATION")
    @Test fun pressureProtectsEditsAndSelectionAndDropsClosedQueueEntries() = fixture { browser, _ ->
        val owner = rule.runOnUiThread { browser.view(checkNotNull(browser.activeTab)) }
        script(owner, """const input = document.querySelector('#draft');
            input.value = 'unfinished'; input.dispatchEvent(new Event('input', {bubbles:true})); return true;""")
        await { owner.work.draft }
        rule.runOnUiThread {
            browser.activate("bay-3")
            browser.lifecycle.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
            browser.lifecycle.wake("bay-2")
            browser.lifecycle.wake("bay-1")
            assertEquals("queued", browser.lifecycle.reason("bay-2"))
            browser.close("bay-2")
            browser.activate("bay-1")
        }
        await {
            browser.mounted.toSet() == setOf("bay-4", "bay-1") && browser.lifecycle.reason("bay-4") == "draft" &&
                browser.navigation["bay-1"]?.title == "Ready"
        }
        assertEquals("true", script(owner, "return document.querySelector('#draft').value === 'unfinished'"))
        rule.runOnUiThread {
            assertFalse("bay-2" in browser.app.tabSpaces)
            assertTrue("bay-3" in browser.app.tabSpaces)
            assertEquals("sleeping", browser.lifecycle.reason("bay-3"))
        }
    }

    @Suppress("DEPRECATION")
    @Test fun hiddenChildFrameDraftSurvivesCriticalPressure() = fixture { browser, _ ->
        val owner = rule.runOnUiThread { browser.view(checkNotNull(browser.activeTab)) }
        script(owner, """
            const child = document.createElement('iframe');
            child.srcdoc = '<input>';
            const ready = new Promise(resolve => child.onload = resolve);
            document.body.appendChild(child);
            await ready;
            child.contentDocument.querySelector('input').value = 'unfinished';
            return true;
        """.trimIndent())
        rule.runOnUiThread {
            browser.activate("bay-1")
            browser.lifecycle.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        }
        await { browser.lifecycle.reason("bay-4") == "draft" && browser.navigation["bay-1"]?.title == "Ready" }
        assertEquals("true", script(owner, "return document.querySelector('iframe').contentDocument.querySelector('input').value === 'unfinished'"))
    }

    @Test fun manuallySleepingAndWakingRestoresHistory() = fixture { browser, origin ->
        rule.runOnUiThread { browser.navigate("bay-4", "$origin/next") }
        await { browser.activeNavigation.canGoBack && !browser.activeNavigation.isLoading }
        rule.runOnUiThread {
            browser.activate("bay-3")
            browser.overlay = Overlay.TABS
            browser.showPinMenu(browser.app.tabs.single { it.id == "bay-4" })
        }
        await { browser.lifecycle.reason("bay-4") == "warm" }
        fun press(action: String) = rule.onNodeWithTag("tab-life-$action").performScrollTo().performClick()
        press("keep")
        await { browser.lifecycle.reason("bay-4") == "kept" }
        press("allow")
        press("sleep")
        await { browser.lifecycle.reason("bay-4") == "sleeping" }
        press("wake")
        await { browser.navigation["bay-4"]?.let { it.canGoBack && !it.isLoading } == true }
        rule.runOnUiThread {
            browser.panel = null
            browser.activate("bay-4")
            browser.goBack()
        }
        await { browser.activeNavigation.url == "$origin/4" && !browser.activeNavigation.isLoading }
    }

    private fun client(view: BayEngineView) =
        BayEngineView::class.java.getDeclaredField("client").apply { isAccessible = true }.get(view) as BayTabClient

    @Test fun explicitNavigationCancelsQueuedRetryAndRepeatedLossStops() = fixture { browser, origin ->
        rule.runOnUiThread {
            val client = client(browser.view(checkNotNull(browser.activeTab)))
            client.onRendererGone(false)
            browser.navigate("bay-4", "$origin/another")
            assertEquals(null, browser.lifecycle.renderer)
        }
        await { browser.activeNavigation.url == "$origin/another" && !browser.activeNavigation.isLoading }
        rule.runOnUiThread {
            val client = client(browser.view(checkNotNull(browser.activeTab)))
            repeat(3) { client.onRendererGone(false) }
            assertEquals(RendererState.STOPPED, browser.lifecycle.renderer)
        }
    }

    @Test fun recoveryRequiresPaintAndAFormSubmissionBlocksAutomaticRetry() = fixture { browser, _ ->
        val owner = rule.runOnUiThread { browser.view(checkNotNull(browser.activeTab)) }
        val client = client(owner)
        script(owner, "window.__beforeLoss = true; return true")
        rule.runOnUiThread {
            client.onRendererGone(false)
            assertEquals(RendererState.RECOVERING, browser.lifecycle.renderer)
        }
        await { browser.lifecycle.renderer == null && !browser.activeNavigation.isLoading }
        assertEquals("true", script(owner, "return !window.__beforeLoss && !!window.__bayActivity"))
        script(owner, """const form = document.querySelector('form');
            form.addEventListener('submit', e => e.preventDefault()); form.requestSubmit(); return true;""")
        rule.runOnUiThread {
            client.onRendererGone(true)
            assertEquals(RendererState.STOPPED, browser.lifecycle.renderer)
        }
        rule.onNodeWithTag("tab-life-reload").performClick()
        await { browser.lifecycle.renderer == null && browser.activeNavigation.title == "Ready" }
    }
}
