package bay.app

import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertContentDescriptionContains
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsDisplayed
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
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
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
import bay.app.browser.createSpace
import bay.app.browser.deleteSpace
import bay.app.browser.jumpTab
import bay.app.browser.newFolder
import bay.app.browser.suggestSpace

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
    fun bestMatchStandsOnTheField() {
        openSearchCard()
        // GitHub has no remote suggestion endpoint. With no matching history this leaves exactly one row.
        tag("address-input").performTextReplacement("!gh ")
        await("scope-chip")
        tag("address-input").performTextReplacement("baylayoutfixture")
        await("suggestion-0")
        tag("suggestion-1").assertDoesNotExist()
        val row = tag("suggestion-0").getUnclippedBoundsInRoot()
        // As tall as the field it ends.
        val field = tag("private-toggle").getUnclippedBoundsInRoot()
        assertEquals(8f, (field.top - row.bottom).value, 1f)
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
            go()
            await("bar-more")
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
            // Park A and open a second preview on B. Neither child may be recreated or stay active offscreen.
            tag("link-show-tabs").performClick()
            await("tab-view-menu")
            rule.runOnIdle { assertEquals(true, child.isSuspended) }
            tag("bar-new-tab").performClick()
            await("address-input")
            tag("address-input").performTextReplacement("$host/second")
            go()
            rule.waitUntil(15_000) { loaded("second") }
            val other = checkNotNull(active())
            rule.waitUntil(10_000) { draws(other) }
            peek(other)
            val sibling = checkNotNull(active())
            for ((forward, expected) in listOf(false to child, true to sibling, false to child)) {
                tag("link-show-tabs").performClick()
                await("tab-view-menu")
                rule.runOnIdle { rule.activity.browser.jumpTab(forward) }
                rule.waitUntil(10_000) { exists("link-preview") && active() === expected }
                rule.waitUntil(10_000) { draws(expected) }
                rule.runOnIdle {
                    assertEquals(false, expected.isSuspended)
                    assertEquals(true, (if (child === expected) sibling else child).isSuspended)
                }
                assertEquals(3, requests.get())
            }
            tag("link-open-tab").performScrollTo()
            assertEquals(scroll.toDouble(), read(child, "return scrollY").toDouble(), 3.0)
            tag("link-open-tab").performClick()
            rule.waitUntil(10_000) { !exists("link-preview") && loaded("child") }
            assertSame(child, active())
            rule.waitUntil(10_000) { draws(child) }
            assertEquals(3, requests.get())
            assertEquals("true", read(child, "return document.querySelector('input').value === 'kept'"))
            runCatching {
                rule.waitUntil(3_000) { kotlin.math.abs(read(child, "return scrollY").toDouble() - scroll.toDouble()) < 3.0 }
            }.onFailure { cause ->
                val state = read(child, "return { y: scrollY, height: innerHeight, viewport: visualViewport?.height, armed: !!window.__bayPreviewOffset }")
                throw AssertionError("Preview scroll changed on promotion. Expected $scroll, observed $state", cause)
            }

            // Reuse the origin so an accidental switch back to the regular profile is observable.
            read(child, "localStorage.previewStore = 'regular'; return true")
            tag("bar-new-tab").performClick()
            await("private-toggle")
            tag("private-toggle").performClick()
            await("private-notice")
            tag("address-input").performTextReplacement("$host/private")
            go()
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
            assertEquals(4, requests.get())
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
        go()
        await("bar-new-tab")
        tag("bar-new-tab").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("@tabs $marker")
        await("suggestion-0")
        tag("suggestion-1").assertDoesNotExist()
        tag("suggestion-0").performTouchInput { longClick() }
        await("suggestion-new-tab-0")
        assertEquals("@tabs $marker", tag("address-input").fetchSemanticsNode().config[SemanticsProperties.EditableText].text)
        tag("suggestion-new-tab-0").performClick()
        await("bar-new-tab")
        tag("bar-new-tab").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("@tabs $marker")
        await("suggestion-1")
        tag("suggestion-2").assertDoesNotExist()
    }

    @Test
    fun siteLinkRoute() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-more")
        tag("bar-more").performClick()
        for (id in listOf("page-site-settings", "site-routes", "route-space-personal", "site-routes", "route-remove-example.com")) {
            await(id)
            tag(id).performScrollTo().performClick()
        }
        rule.waitUntil(5_000) { !exists("route-remove-example.com") }
        await("route-current")
    }

    @Test
    fun untouchedAddressOffersItsPage() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu-url")
        tag("page-menu-url").performClick()
        await("search-this-page")
        tag("search-site-share").assertExists()
        tag("search-site-copy").performClick()
        tag("search-site-copy").assertContentDescriptionContains("Copied")
        tag("address-input").performTextReplacement(">reader")
        await("search-command-reader")
        tag("search-this-page").assertDoesNotExist()
        tag("clear-address").performClick()
        rule.waitUntil(5_000) { !exists("search-command-reader") }
        tag("search-this-page").assertDoesNotExist()
    }

    @Test
    fun findOptionsKeepQuery() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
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
    fun tabsButtonWalksBothWaysWithoutNavigatingThePage() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-more")
        tag("bar-tabs").performClick()
        await("tab-view-menu")
        tag("bar-new-tab").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("https://example.org")
        go()
        await("bar-more")
        for ((action, host) in listOf("Back through tabs" to "example.com", "Forward through tabs" to "example.org")) {
            // The action TalkBack offers; a hold and slide does the same.
            val offered = tag("bar-tabs").fetchSemanticsNode().config[SemanticsActions.CustomActions].single { it.label == action }
            rule.runOnUiThread { offered.action() }
            rule.waitForIdle()
            val label = tag("bar-search").fetchSemanticsNode().config[SemanticsProperties.ContentDescription]
            org.junit.Assert.assertTrue(label.any { host in it })
        }
    }

    @Test
    fun dismissTabAndUndo() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-tabs")
        tag("bar-tabs").performClick()
        await("tab-view-menu")
        val selected = rule.onAllNodes(isSelected(), useUnmergedTree = true).fetchSemanticsNodes()
            .mapNotNull { it.config.getOrNull(SemanticsProperties.TestTag) }
            .single { it.startsWith("tab-card-") }
        tag(selected.replace("tab-card-", "tab-close-")).performClick()
        await("toast-action")
        tag("toast-action").performClick()
        await(selected)
        tag(selected).assertIsSelected()
    }

    private fun View.pages(): List<BayEngineView> = when (this) {
        is BayEngineView -> listOf(this)
        is ViewGroup -> (0 until childCount).flatMap { getChildAt(it).pages() }
        else -> emptyList()
    }

    /** The test range is identified by the active card, independent of the tabs already in this install. */
    private fun addRegularCard(url: String, opened: ((BayEngineView) -> Unit)? = null): String {
        // Editing a restored pin would leave the page in Pinned, outside the grid.
        if (exists("welcome-skip")) tag("welcome-skip").performClick()
        ctrl(KeyEvent.KEYCODE_T)
        await("address-input")
        if (exists("private-notice")) tag("private-toggle").performClick()
        tag("address-input").performTextReplacement(url)
        go()
        await("bar-tabs")
        if (opened != null) rule.runOnIdle { opened(rule.activity.window.decorView.pages().single { it.isActive }) }
        tag("bar-tabs").performClick()
        await("tab-switcher-count")
        val card = isSelected() and androidx.compose.ui.test.SemanticsMatcher("regular tab card") {
            it.config.getOrNull(SemanticsProperties.TestTag)?.startsWith("tab-card-") == true
        }
        rule.waitUntil(10_000) { rule.onAllNodes(card, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        return rule.onNode(card, useUnmergedTree = true).fetchSemanticsNode().config[SemanticsProperties.TestTag]
    }

    private fun tagsStartingWith(prefix: String): Set<String> =
        rule.onAllNodes(androidx.compose.ui.test.SemanticsMatcher("tag begins with $prefix") {
            it.config.getOrNull(SemanticsProperties.TestTag)?.startsWith(prefix) == true
        }, useUnmergedTree = true).fetchSemanticsNodes().map { it.config[SemanticsProperties.TestTag] }.toSet()

    // The floating bar can overlap a scrolled card's center. Exercise the TalkBack
    // actions as the grid reflows and pinned rows disappear during selection.
    private fun selectCards(vararg cards: String) {
        tapTabMenu("tab-select")
        await("tab-select-cancel")
        for (card in cards) {
            showCard(card).performSemanticsAction(SemanticsActions.OnClick)
            tag(card).assertIsSelected()
        }
    }

    @Test
    fun tabSelectionMoveAndUndo() {
        val marker = java.util.UUID.randomUUID()
        val pages = mutableListOf<BayEngineView>()
        val first = addRegularCard("https://example.com/?first=$marker") { pages.add(it) }
        val middle = addRegularCard("https://example.com/?middle=$marker") { pages.add(it) }
        val third = addRegularCard("https://example.com/?third=$marker") { pages.add(it) }
        val source = rule.runOnIdle { pages.last().profile }
        val identities = rule.runOnIdle { pages.map { checkNotNull(it.stateKey) } }
        assertEquals(3, identities.distinct().size)
        val existing = tagsStartingWith("bar-space-")
        newSpace()
        rule.waitUntil(10_000) { (tagsStartingWith("bar-space-") - existing).size == 1 }
        val added = (tagsStartingWith("bar-space-") - existing).single()
        val destination = added.removePrefix("bar-space-")
        tag("bar-space-$source").performSemanticsAction(SemanticsActions.OnClick)
        await(third)
        selectCards(first, third)
        tag(middle).assertIsNotSelected()
        tag("tab-select-actions").performClick()
        await("tab-selection-move")
        tag("tab-selection-move").performClick()
        val target = "tab-selection-space-$destination"
        await(target)
        tag(target).performScrollTo().performClick()
        await("tab-selection-confirm")
        fun assertProfiles(expected: List<String>) = rule.runOnIdle {
            assertEquals(identities, pages.map { it.stateKey })
            assertEquals(expected, pages.map { it.profile })
        }
        assertProfiles(listOf(source, source, source))
        tag("tab-selection-confirm").performScrollTo().performClick()
        await("toast-action")
        tag(added).assertIsSelected()
        assertEquals(3, tagsStartingWith("tab-card-").size)
        assertProfiles(listOf(destination, source, destination))
        tag("toast-action").performClick()
        await(third)
        tag("bar-space-$source").assertIsSelected()
        tag(first).assertIsNotSelected()
        tag(middle).assertIsNotSelected()
        tag(third).assertIsSelected()
        assertProfiles(listOf(source, source, source))
    }

    @Test
    fun tabSelectionGroupsArchiveAndUndo() {
        val marker = java.util.UUID.randomUUID()
        val first = addRegularCard("https://example.com/?first=$marker")
        val middle = addRegularCard("https://example.com/?middle=$marker")
        val third = addRegularCard("https://example.com/?third=$marker")
        val before = tagsStartingWith("tab-group-menu-")
        selectCards(first)
        tag("tab-select-cancel").performClick()
        await("tab-view-menu")
        tag(third).assertIsSelected()
        selectCards(first, third)
        tag(middle).assertIsNotSelected()
        tag("tab-select-actions").performClick()
        await("tab-selection-group")
        tag("tab-selection-group").performClick()
        await("tab-group-new")
        tag("tab-group-new").performClick()
        await("tab-group-name")
        tag("tab-group-name").performTextReplacement("Pinned research")
        tag("tab-group-color-green").performClick()
        tag("tab-group-save").performScrollTo().performClick()
        rule.waitUntil(10_000) { (tagsStartingWith("tab-group-menu-") - before).size == 1 }
        val menu = (tagsStartingWith("tab-group-menu-") - before).single()
        val stack = menu.replace("tab-group-menu-", "tab-group-")
        tag(stack).assertContentDescriptionContains("Pinned research", substring = true)
        tag(menu).performScrollTo().performClick()
        await("tab-selection-archive")
        tag("tab-selection-archive").performScrollTo().performClick()
        rule.waitUntil(10_000) { !exists(stack) && exists("toast-action") }
        tag("toast-action").performClick()
        await(stack)
        tag(stack).assertContentDescriptionContains("Pinned research", substring = true)
        tag(stack).performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        await(first)
        tag(middle).assertIsSelected()
        // Expanding the group can leave the menu behind the floating bar.
        tag(menu).performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        await("tab-group-ungroup")
        tag("tab-group-ungroup").performClick()
        rule.waitUntil(10_000) { !exists(stack) }
    }

    @Test
    fun pinDropAndHome() {
        val marker = java.util.UUID.randomUUID()
        val card = addRegularCard("https://example.com/?home=$marker")
        // The pins are at the top of the grid, which opens at the current tab's card.
        tag("tab-grid").performScrollToIndex(0)
        val before = tagsStartingWith("tab-pinned-") + "tab-pinned-new-folder"
        val source = showCard(card)
        val root = rule.onRoot(useUnmergedTree = true)
        val cardCenter = source.fetchSemanticsNode().boundsInRoot.center
        root.performTouchInput {
            down(cardCenter)
            advanceEventTime(800)
            moveTo(cardCenter - androidx.compose.ui.geometry.Offset(0f, centerY * 0.1f))
        }
        await("tab-pin-drop")
        // The header shows a drop place during the hold.
        val slot = tag("tab-pin-drop").fetchSemanticsNode().boundsInRoot
        root.performTouchInput {
            moveTo(slot.center)
            up()
        }
        await("tab-view-menu")
        tag("tab-grid").performScrollToIndex(0)
        rule.waitUntil(10_000) { (tagsStartingWith("tab-pinned-") - before).size == 1 }
        val pinned = (tagsStartingWith("tab-pinned-") - before).single()
        tag(pinned).performScrollTo().performClick()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu-url")
        tag("page-menu-url").performClick()
        await("address-input")
        tag("address-input").performTextReplacement("https://example.com/?deep=$marker")
        go()
        await("bar-tabs")
        tag("bar-tabs").performClick()
        await(pinned)
        tag(pinned).assertIsSelected()
        tag(pinned).performScrollTo().performTouchInput { longClick() }
        val home = pinned.replace("tab-pinned-", "pin-home-")
        await(home)
        tag(home).performClick()
        androidx.test.espresso.Espresso.onView(androidx.test.espresso.matcher.ViewMatchers.withId(android.R.id.button1))
            .perform(androidx.test.espresso.action.ViewActions.click())
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu-url")
        tag("page-menu-url").assertContentDescriptionContains("home=$marker", substring = true)
        androidx.test.espresso.Espresso.pressBack()
        tag("bar-tabs").performClick()
        await(pinned)
        tag(pinned).performScrollTo().performTouchInput { longClick() }
        await("hold-menu")
        tag(home).assertDoesNotExist()
    }

    @Test
    fun spaceOverviewCancelsMoveAndOpensOriginalTab() {
        addRegularCard("https://example.com/?overview=" + java.util.UUID.randomUUID())
        newSpace()
        tapTabMenu("space-overview-open")
        await("space-overview")
        for (space in tagsStartingWith("overview-open-")) tag(space).performScrollTo().performClick()
        val move = tagsStartingWith("overview-move-").first()
        val id = move.replace("overview-move-", "overview-tab-")
        tag(move).performScrollTo().performClick()
        val destination = tagsStartingWith("overview-target-").first()
        tag(destination).performScrollTo().performClick()
        await("overview-cancel")
        tag("overview-cancel").performClick()
        tag("space-overview-back").performClick()
        await(id)
        tag(id).performScrollTo().performClick()
        await("bar-more")
    }

    @Test
    fun privateHasNoCardOfTheSpacesAndLeadsBack() {
        val card = addRegularCard("https://example.com/?beside=" + java.util.UUID.randomUUID())
        tag("bar-private").performClick()
        await("tab-switcher-private")
        assertEquals(emptySet<String>(), tagsStartingWith("tab-card-"))
        tag("bar-spaces").assertDoesNotExist()
        tag("private-back").performClick()
        await(card)
        tag(card).assertIsSelected()
        assertEquals(emptySet<String>(), tagsStartingWith("tab-private-"))
    }

    private fun ctrl(code: Int, shift: Boolean = false) =
        pressKey(code, KeyEvent.META_CTRL_ON or (if (shift) KeyEvent.META_SHIFT_ON else 0))

    private fun pressKey(code: Int, modifiers: Int = 0) = rule.runOnIdle {
        for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
            check(rule.activity.dispatchKeyEvent(KeyEvent(0, 0, action, code, 0, modifiers)))
        }
    }

    @Test
    fun keyboardHistoryTakesFocusFromSearch() {
        openSearchCard()
        ctrl(KeyEvent.KEYCODE_H)
        await("history-screen")
        pressKey(KeyEvent.KEYCODE_ESCAPE)
        rule.waitUntil(10_000) { !exists("history-screen") }
        tag("address-input").assertDoesNotExist()

        ctrl(KeyEvent.KEYCODE_J)
        await("downloads-panel")
        tag("drawer-close").performClick()
        rule.waitUntil(10_000) { !exists("downloads-panel") }
        tag("bar-search").assertIsDisplayed()
    }

    @Test
    fun keyboardKeepsNewTabsPrivateAndLeavesTheOriginalTabAlone() {
        val card = addRegularCard("https://example.com/?keyboard=" + java.util.UUID.randomUUID())
        tag("bar-private").performClick()
        await("tab-switcher-private")
        val app = rule.activity.browser.app
        val original = rule.runOnIdle { app.allTabs.filterNot { it.private }.map { it.id } }
        val count = rule.runOnIdle { app.privateTabCount }
        ctrl(KeyEvent.KEYCODE_T)
        await("search-card-private")
        tag("address-input").performTextReplacement("https://example.org/?private=" + java.util.UUID.randomUUID())
        go()
        await("bar-tabs")
        rule.runOnIdle {
            assertEquals(count + 1, app.privateTabCount)
            assertEquals(original, app.allTabs.filterNot { it.private }.map { it.id })
        }
        ctrl(KeyEvent.KEYCODE_T, shift = true)
        rule.runOnIdle {
            check(app.showingPrivate)
            assertEquals(original, app.allTabs.filterNot { it.private }.map { it.id })
        }
        ctrl(KeyEvent.KEYCODE_W)
        rule.waitUntil(10_000) { rule.runOnUiThread { app.privateTabCount == count } }
        tag("bar-tabs").performClick()
        if (count > 0) {
            await("private-back")
            tag("private-back").performClick()
        }
        await(card)
        tag(card).assertIsSelected()
    }

    @Test
    fun mainScreens() {
        // Keep Pinned and the current card fully visible regardless of the previous
        // test's scroll position. The audit measures only the visible part of a target.
        if (exists("welcome-skip")) tag("welcome-skip").performClick()
        val browser = rule.activity.browser
        val space = rule.runOnIdle { browser.suggestSpace() }
        try {
            rule.runOnIdle {
                browser.createSpace(space)
                check(browser.app.activeSpaceId == space.id)
                browser.newFolder("Reading")
            }
            auditScreens()
        } finally {
            rule.runOnIdle { browser.deleteSpace(space.id) }
        }
    }

    private fun auditScreens() {
        rule.enableAccessibilityChecks(validator)
        openSearchCard()
        check("search card")

        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-more")
        tag("bar-more").performClick()
        await("page-menu")
        check("page menu")
        // All of it is there at once: the lists at the top, what's done to the page at the bottom, and the bar's row.
        for (id in listOf("page-bookmarks", "page-more-tools", "page-bookmark", "page-menu-url", "page-menu-close")) tag(id).assertIsDisplayed()
        for ((row, page) in listOf("page-more-tools" to "page-more", "page-site-settings" to "site-settings")) {
            tag(row).performClick()
            await(page)
            check(page)
            androidx.test.espresso.Espresso.pressBack()
            rule.waitUntil(5_000) { !exists(page) }
        }

        // Sheets have no close button: Back closes them.
        androidx.test.espresso.Espresso.pressBack()
        await("bar-tabs")
        tag("bar-tabs").performClick()
        await("tab-view-menu")
        await("tab-pinned-new-folder")
        check("tab switcher")

        tag("tab-view-menu").performClick()
        await("tab-switcher-settings")
        check("tab view menu")
        tag("tab-switcher-settings").performScrollTo().performClick()
        await("settings-page-general")
        check("Settings")
        for (page in listOf("general", "appearance", "websites")) {
            tag("settings-page-$page").performScrollTo().performClick()
            await("settings-screen-$page")
            check("Settings $page")
            androidx.test.espresso.Espresso.pressBack()
            rule.waitUntil(5_000) { !exists("settings-screen-$page") }
        }

        // Clearing what is missed asks first. Back takes the question away, then the pages, and nothing is cleared.
        tag("settings-page-privacy").performScrollTo().performClick()
        await("settings-clear-data")
        tag("settings-clear-data").performScrollTo().performClick()
        await("settings-clear-bookmarks")
        tag("settings-clear-bookmarks").performScrollTo().performClick()
        check("clear data page")
        tag("settings-clear-now").performScrollTo().performClick()
        await("clear-data-confirm")
        check("clear data question")
        androidx.test.espresso.Espresso.pressBack()
        rule.waitUntil(5_000) { !exists("clear-data-confirm") }
        tag("settings-clear-now").assertExists()
        androidx.test.espresso.Espresso.pressBack()
        await("settings-clear-data")
        androidx.test.espresso.Espresso.pressBack()
        rule.waitUntil(5_000) { !exists("settings-clear-data") }

        tag("settings-screen-close").performClick()
        // With every page gone, leaving the tab view goes to the start page.
        tapTabMenu("tab-switcher-archive-all")
        await("tabs-empty")
        androidx.test.espresso.Espresso.pressBack()
        await("start-page")
        // The archive Undo message covers part of the first recent page.
        rule.waitUntil(10_000) { !exists("toast-action") }
        check("start page")
    }

    /** What search, the tab view and Settings lie over is out of a screen reader's way. */
    @Test
    fun coveredScreensAreOutOfReach() {
        openSearchCard()
        tag("address-input").performTextReplacement("https://example.com")
        go()
        await("bar-more")
        rule.waitUntil(20_000) { pageInReach() }

        tag("bar-search").performClick()
        await("search-site-copy")
        assertOnly("search", "address-input", "bar-tabs", "bar-more", "bar-new-tab")
        closeSearch()
        rule.waitUntil(10_000) { pageInReach() }

        tag("bar-tabs").performClick()
        await("tab-view-menu")
        assertOnly("the tab view", "tab-view-menu", "bar-search", "bar-more")
        tag("bar-new-tab").performClick()
        await("address-input")
        assertOnly("search over the tab view", "address-input", "tab-view-menu", "tab-card-0", "bar-new-tab")
        closeSearch()

        tapTabMenu("tab-switcher-settings")
        await("settings-page-general")
        assertOnly("Settings", "settings-page-general", "tab-view-menu", "tab-card-0", "bar-new-tab")
    }

    /** Waits until a screen reader can reach [shown], and neither the page nor anything in [covered]. */
    private fun assertOnly(screen: String, shown: String, vararg covered: String) {
        await(shown)
        // The merged tree, as TalkBack gets it: the other one keeps what a cleared parent hides.
        fun left() = covered.filter { rule.onAllNodes(hasTestTag(it)).fetchSemanticsNodes().isNotEmpty() } + if (pageInReach()) listOf("the page") else emptyList()
        runCatching { rule.waitUntil(10_000) { left().isEmpty() } }.onFailure { throw AssertionError("$screen leaves ${left()} in reach", it) }
    }

    private fun pageInReach() = rule.runOnIdle {
        rule.activity.window.decorView.pages().any { page ->
            generateSequence<View>(page) { it.parent as? View }
                .none { it.importantForAccessibility == View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS }
        }
    }

    private fun closeSearch() {
        rule.waitUntil(10_000) {
            if (exists("address-input")) androidx.test.espresso.Espresso.pressBack()
            !exists("address-input")
        }
    }

    private fun openSearchCard() {
        tag("welcome-skip").takeIf { exists("welcome-skip") }?.performClick()
        // Bay opens ready to type; else the bar's address opens the card, or the tab view's +.
        if (!exists("address-input")) tag(if (exists("bar-search")) "bar-search" else "bar-new-tab").performClick()
        await("address-input")
    }

    /** Opens what's typed and waits for search to have left the bar, which is under it all along. */
    private fun go() {
        tag("address-input").performImeAction()
        rule.waitUntil(15_000) { !exists("address-input") }
    }

    private fun tag(tag: String): SemanticsNodeInteraction = rule.onNode(hasTestTag(tag), useUnmergedTree = true)

    /** A row of the tab view's menu. */
    private fun tapTabMenu(row: String) {
        await("tab-view-menu")
        tag("tab-view-menu").performClick()
        await(row)
        tag(row).performScrollTo().performClick()
    }

    /** Makes a space with the look it's offered, and goes back to the tab view. */
    private fun newSpace() {
        tapTabMenu("bar-new-space")
        await("space-new-create")
        tag("space-new-create").performScrollTo().performClick()
        await("start-page")
        tag("bar-tabs").performClick()
        // Its blank tab has no card while it's the only one.
        await("tabs-empty")
    }

    /** The grid is built as it scrolls, so a card may not be there until it's scrolled to. */
    private fun showCard(card: String): SemanticsNodeInteraction {
        tag("tab-grid").performScrollToNode(hasTestTag(card))
        return tag(card)
    }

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
