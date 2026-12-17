package bay.app

import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.accessibility.enableAccessibilityChecks
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.tryPerformAccessibilityChecks
import androidx.test.ext.junit.runners.AndroidJUnit4
import bay.engine.BayEngineView
import bay.engine.EngineEvent
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResultUtils.matchesViews
import com.google.android.apps.common.testing.accessibility.framework.integrations.espresso.AccessibilityValidator
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.hamcrest.Description
import org.hamcrest.TypeSafeMatcher
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The accessibility audit (plan N6): runs Google's Accessibility Test Framework, the checks behind Android's
 * Accessibility Scanner, over the main screens: the search card, a page's menu, the tab switcher, Settings and the start
 * page. Any error (an unlabelled control, a touch target under 48dp, low contrast, duplicate labels) fails the test.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class AccessibilityAuditTest {
    @get:Rule
    val rule = createAndroidComposeRule<MainActivity>()

    private val validator = AccessibilityValidator()
        .setRunChecksFromRootView(true)
        // The page is the site's own content, which Bay can't fix: the engine's views are left out.
        .setSuppressingResultMatcher(matchesViews(engineViews))

    @Test
    fun shortSearchSheetEndsAtLastRow() {
        openSearchCard()
        // GitHub has no remote suggestion endpoint. With no matching history this leaves exactly one row.
        tag("address-input").performTextReplacement("!gh ")
        await("scope-chip")
        tag("address-input").performTextReplacement("baylayoutfixture")
        await("suggestion-0")
        tag("suggestion-1").assertDoesNotExist()
        val row = tag("suggestion-0").getUnclippedBoundsInRoot()
        val sheet = tag("search-sheet").getUnclippedBoundsInRoot()
        assertEquals(8f, (sheet.bottom - row.bottom).value, 1f)
    }

    @Test
    fun liveLinkPreview() {
        val requests = AtomicInteger()
        ServerSocket(0, 8, InetAddress.getByName("127.0.0.1")).use { server ->
            val host = "http://127.0.0.1:${server.localPort}"
            thread(isDaemon = true) {
                while (!server.isClosed) {
                    val client = runCatching { server.accept() }.getOrNull() ?: break
                    thread(isDaemon = true) {
                        client.use {
                            val path = it.getInputStream().bufferedReader().readLine()?.split(" ")?.getOrNull(1) ?: return@use
                            if (path == "/child") requests.incrementAndGet()
                            val body = """<meta name="viewport" content="width=device-width"><body style="height:5000px;background:#f8c932"><input id="draft"><a href="/child">Preview</a></body>"""
                            it.getOutputStream().write(("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: ${body.length}\r\n\r\n" + body).toByteArray())
                        }
                    }
                }
            }
            openSearchCard()
            tag("address-input").performTextReplacement("$host/parent")
            tag("address-input").performImeAction()
            await("bar-more")
            fun View.pages(): List<BayEngineView> = when (this) {
                is BayEngineView -> listOf(this)
                is ViewGroup -> (0 until childCount).flatMap { getChildAt(it).pages() }
                else -> emptyList()
            }
            fun active() = rule.runOnIdle { rule.activity.window.decorView.pages().singleOrNull { it.isActive } }
            fun read(view: BayEngineView, script: String) = runBlocking {
                withTimeout(5_000) { kotlinx.coroutines.withContext(Dispatchers.Main) { view.evaluate(script) } }
            }
            fun loaded(path: String) = active()?.let {
                runCatching { read(it, "return location.pathname === '/$path' && !!document.querySelector('input')") == "true" }.getOrDefault(false)
            } == true
            rule.waitUntil(15_000) { loaded("parent") }
            // A successful DOM query alone does not prove the compositor returned a visible frame.
            fun draws(view: BayEngineView) = runBlocking {
                withTimeout(5_000) {
                    kotlinx.coroutines.withContext(Dispatchers.Main) {
                        view.edgeColors()?.first?.let { (r, g, b) -> r > 220 && g > 170 && b < 80 } == true
                    }
                }
            }
            val owner = checkNotNull(active())
            rule.waitUntil(10_000) { draws(owner) }
            read(owner, "window.scrollTo(0,300); return true")
            fun peek(parent: BayEngineView = owner) {
                rule.runOnIdle { parent.onEvent?.invoke(EngineEvent.LinkPress("$host/child", "Preview", null, null, false)) }
                await("link-preview")
                rule.waitUntil(15_000) { loaded("child") }
            }
            peek()
            val temporary = checkNotNull(active())
            tag("link-close").performClick()
            rule.waitUntil(10_000) { active() === owner && !exists("link-preview") }
            rule.waitUntil(10_000) { draws(owner) }
            assertEquals("true", read(owner, "return scrollY >= 295"))
            rule.runOnIdle { assertEquals(null, temporary.onEvent) }
            peek()
            val child = checkNotNull(active())
            assertEquals(2, requests.get())
            rule.waitUntil(10_000) { draws(child) }
            val scroll = read(child, "document.querySelector('input').value='kept'; window.scrollTo(0,500); return scrollY")
            assertEquals(500.0, scroll.toDouble(), 2.0)
            tag("link-open-tab").performScrollTo()
            assertEquals(scroll.toDouble(), read(child, "return scrollY").toDouble(), 3.0)
            tag("link-open-tab").performClick()
            rule.waitUntil(10_000) { !exists("link-preview") && loaded("child") }
            assertSame(child, active())
            rule.waitUntil(10_000) { draws(child) }
            assertEquals(2, requests.get())
            assertEquals("true", read(child, "return document.querySelector('input').value === 'kept'"))
            rule.waitUntil(3_000) { kotlin.math.abs(read(child, "return scrollY").toDouble() - scroll.toDouble()) < 3.0 }

            // Reuse the origin so an accidental switch back to the regular profile is observable.
            read(child, "localStorage.previewStore = 'regular'; return true")
            tag("bar-search").performClick()
            await("private-toggle")
            tag("private-toggle").performClick()
            await("private-notice")
            tag("address-input").performTextReplacement("$host/private")
            tag("address-input").performImeAction()
            rule.waitUntil(15_000) { loaded("private") }
            val privateParent = checkNotNull(active())
            rule.waitUntil(10_000) { draws(privateParent) }
            assertEquals("true", read(privateParent, "return !localStorage.previewStore"))
            read(privateParent, "localStorage.previewStore = 'private'; return true")
            peek(privateParent)
            val privateChild = checkNotNull(active())
            assertEquals("true", read(privateChild, "return localStorage.previewStore === 'private'"))
            tag("link-open-background").performScrollTo().performClick()
            rule.waitUntil(10_000) { !exists("link-preview") && active() === privateParent }
            rule.waitUntil(10_000) { draws(privateParent) }
            rule.runOnIdle {
                assertEquals(true, privateChild.isPrivate)
                assertEquals(null, privateChild.stateKey)
            }
            assertEquals(3, requests.get())
        }
    }

    @Test
    fun addressCommandsAndWebQueries() {
        openSearchCard()
        tag("address-input").performTextReplacement("downloads nearby")
        await("suggestion-0")
        tag("search-command-downloads").assertDoesNotExist()
        tag("address-input").performTextReplacement(">downloads")
        await("search-command-downloads")
        tag("suggestion-0").assertDoesNotExist()
        tag("search-command-downloads").performClick()
        await("downloads-panel")
    }

    @Test
    fun openTabMatchSeparately() {
        openSearchCard()
        val marker = java.util.UUID.randomUUID().toString()
        tag("address-input").performTextReplacement("https://example.com/?$marker")
        tag("address-input").performImeAction()
        await("bar-search")
        tag("bar-search").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("@tabs $marker")
        await("suggestion-0")
        tag("suggestion-1").assertDoesNotExist()
        tag("suggestion-0").performTouchInput { longClick() }
        await("suggestion-new-tab-0")
        assertEquals("@tabs $marker", tag("address-input").fetchSemanticsNode().config[SemanticsProperties.EditableText].text)
        tag("suggestion-new-tab-0").performClick()
        await("bar-search")
        tag("bar-search").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("@tabs $marker")
        await("suggestion-1")
        tag("suggestion-2").assertDoesNotExist()
    }

    @Test
    fun editingAddressRestoresSiteControlsOnClear() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        tag("address-input").performImeAction()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu-url")
        tag("page-menu-url").performClick()
        await("search-site-settings")
        await("page-zoom-in")
        tag("address-input").performTextReplacement(">reader")
        await("search-command-reader")
        tag("search-site-settings").assertDoesNotExist()
        tag("clear-address").performClick()
        await("search-site-settings")
    }

    @Test
    fun findOptionsKeepQuery() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        tag("address-input").performImeAction()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-find")
        tag("page-find").performClick()
        await("find-input")
        tag("find-input").performTextReplacement("xam")
        for (option in listOf("find-whole-words", "find-match-case")) {
            tag("find-options").performClick()
            await(option)
            tag(option).performClick()
            tag("find-options").assertIsSelected()
            assertEquals("xam", tag("find-input").fetchSemanticsNode().config[SemanticsProperties.EditableText].text)
        }
        tag("find-done").performClick()
        await("bar-more")
    }

    @Test
    fun recentTabsMenuWalksBothWaysWithoutNavigatingThePage() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        tag("address-input").performImeAction()
        await("bar-more")
        tag("bar-tabs").performClick()
        await("tab-switcher-settings")
        tag("bar-search").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("https://example.org")
        tag("address-input").performImeAction()
        await("bar-more")
        for ((action, host) in listOf("tab-trail-back" to "example.com", "tab-trail-forward" to "example.org")) {
            tag("bar-tabs").performClick()
            await("recent-tabs")
            tag("recent-tabs").performClick()
            await(action)
            tag(action).performClick()
            await("bar-more")
            val label = tag("bar-search").fetchSemanticsNode().config[SemanticsProperties.ContentDescription]
            org.junit.Assert.assertTrue(label.any { host in it })
        }
    }

    @Test
    fun dismissTabAndUndo() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        tag("address-input").performImeAction()
        await("bar-tabs")
        tag("bar-tabs").performClick()
        await("tab-switcher-settings")
        val selected = rule.onAllNodes(isSelected(), useUnmergedTree = true).fetchSemanticsNodes()
            .mapNotNull { it.config.getOrNull(SemanticsProperties.TestTag) }
            .single { it.startsWith("tab-card-") }
        tag(selected.replace("tab-card-", "tab-close-")).performClick()
        await("toast-action")
        tag("toast-action").performClick()
        await(selected)
        tag(selected).assertIsSelected()
    }

    @Test
    fun mainScreens() {
        rule.enableAccessibilityChecks(validator)
        openSearchCard()
        check("search card")

        tag("address-input").performTextReplacement("https://example.com")
        tag("address-input").performImeAction()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu")
        check("page menu")

        // Sheets have no close button: Back closes them.
        androidx.test.espresso.Espresso.pressBack()
        await("bar-tabs")
        tag("bar-tabs").performClick()
        await("tab-switcher-settings")
        check("tab switcher")

        tag("tab-switcher-settings").performClick()
        await("settings-general")
        check("Settings")

        tag("settings-screen-close").performClick()
        await("tab-close-0")
        tag("tab-close-0").performClick()
        await("tab-card-0")
        tag("tab-card-0").performClick()
        await("start-screen")
        check("start page")
    }

    private fun openSearchCard() {
        tag("welcome-skip").takeIf { exists("welcome-skip") }?.performClick()
        // Bay opens ready to type; else the bar's field opens the card.
        if (!exists("address-input")) tag("bar-search").performClick()
        await("address-input")
    }

    private fun tag(tag: String): SemanticsNodeInteraction = rule.onNode(hasTestTag(tag), useUnmergedTree = true)

    private fun exists(tag: String) = rule.onAllNodes(hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    private fun await(tag: String) = rule.waitUntil(15_000) { exists(tag) }

    private fun check(screen: String) {
        rule.waitForIdle()
        runCatching { rule.onRoot(useUnmergedTree = true).tryPerformAccessibilityChecks() }
            .onFailure { throw AssertionError("$screen: ${it.message}", it) }
    }
}

/** The page engine's views, and what's inside them. */
private val engineViews = object : TypeSafeMatcher<View>() {
    override fun describeTo(description: Description) {
        description.appendText("a view of the page engine")
    }

    override fun matchesSafely(view: View) =
        generateSequence(view) { it.parent as? View }.any { it is BayEngineView || it.javaClass.name.startsWith("org.chromium.") }
}
