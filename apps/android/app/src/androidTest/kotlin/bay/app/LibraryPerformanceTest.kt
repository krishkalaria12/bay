package bay.app

import android.util.Log
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.BrowserModel
import bay.app.browser.LibraryPart
import bay.app.browser.libraryActions
import bay.core.Action
import bay.core.HistoryEntry
import bay.core.ImportedTab
import kotlin.system.measureNanoTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Measure the synchronous work of the Library buttons, excluding page loads and the next frame. */
@RunWith(AndroidJUnit4::class)
class LibraryPerformanceTest {
    @Test
    fun openHistoryAndRestoreArchive() {
        assumeTrue(BuildConfig.BAY_LAB)
        withFixture("<title>Test</title>") { origin ->
            seedSession(InstrumentationRegistry.getInstrumentation().targetContext, origin, count = 100)
            ActivityScenario.launch(MainActivity::class.java).use { session ->
                session.onActivity { activity ->
                    val browser = activity.browser
                    val app = browser.app
                    val space = app.activeSpaceId
                    val original = app.activeTabId
                    val urls = (1..100).map { "$origin/history/$it" }
                    val now = AppModel.now()
                    assertTrue(app.dispatch(Action.ImportHistory(urls.mapIndexed { i, url ->
                        HistoryEntry(space, url, "Entry $i", null, 1, now - i)
                    })))
                    val archived = (1..100).map { ImportedTab("$origin/archive/$it", "Archive $it") }
                    assertEquals(100, app.importTabs(archived, archive = true))
                    val entries = app.store.archive(space)
                    fun runSelection(part: LibraryPart, ids: List<String>, action: String) {
                        browser.openLibrary(part)
                        // Pick in reverse order. The action must respect the list's order.
                        ids.asReversed().forEach(browser.library::toggle)
                        val button = libraryActions(browser, emptyList()).single { it.id == action }
                        val elapsed = measureNanoTime { button.run() }
                        Log.i("BayBenchmark", "Library $action ${ids.size} rows: ${elapsed / 1e6} ms")
                        assertTrue(!browser.drawerOpen && !browser.library.selecting)
                        assertEquals(app.store.sideTabs(), app.tabs)
                    }
                    runSelection(LibraryPart.HISTORY, urls, "open")
                    assertEquals(original, app.activeTabId)
                    assertEquals(urls, app.tabs.drop(100).map { it.url })
                    runSelection(LibraryPart.ARCHIVE, entries.map { it.tab.id }, "restore")
                    assertEquals(entries.map { it.tab.url }, app.tabs.drop(200).map { it.url })
                    assertEquals(app.tabs.last().id, app.activeTabId)
                    // Only the last restored page should be mounted, regardless of how many were selected.
                    val restored = app.tabs.drop(200).map { it.id }.toSet()
                    assertEquals(listOf(app.activeTabId), browser.mounted.filter { it in restored })
                    assertTrue(app.store.archive(space).isEmpty())
                    assertEquals(1, app.spacePages("work").size)

                    // Repeated reads as the toolbar recomposes with unchanged tabs.
                    val expected = app.tabs.filter { it.id != app.activeTabId }.sortedByDescending { it.lastVisit }.take(2)
                    val samples = List(7) {
                        measureNanoTime {
                            repeat(100) {
                                assertEquals(300, browser.switcherTabs.size)
                                assertEquals(expected, browser.recentTabs)
                            }
                        }
                    }
                    Log.i("BayBenchmark", "Toolbar 100 reads: ${samples.sorted()[3] / 1e6} ms")

                    // The toolbar's cached cards must follow Private, including its empty and locked states.
                    assertTrue(app.showPrivate())
                    assertEquals(app.store.sideTabs(), app.tabs)
                    assertTrue(browser.activeTab == null && browser.recentTabs.isEmpty())
                    val secret = BrowserModel.blankTab(space, "$origin/private", privately = true)
                    assertTrue(app.dispatch(Action.NewTab(secret, false)))
                    assertEquals(app.store.sideTabs(), app.tabs)
                    assertEquals(1, app.privateTabCount)
                    assertEquals(app.tabs, browser.switcherTabs)
                    assertEquals(app.tabs, browser.recentTabs)
                    browser.locked = true
                    assertTrue(browser.recentTabs.isEmpty())
                    assertTrue(app.leavePrivate())
                    assertEquals(app.store.sideTabs(), app.tabs)
                    assertEquals(expected, browser.recentTabs)
                    assertEquals(300, browser.switcherTabs.size)
                    assertEquals(1, app.closePrivateTabs(listOf(secret.id)))
                    assertEquals(0, app.privateTabCount)
                }
            }
        }
    }
}
