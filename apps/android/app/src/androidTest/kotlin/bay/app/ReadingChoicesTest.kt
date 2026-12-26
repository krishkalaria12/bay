package bay.app

import android.util.Log
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.BrowserModel
import bay.app.browser.continueReadingTabs
import bay.app.browser.readingPercent
import bay.core.BrowserTab
import bay.core.ImportedTab
import bay.core.ReadingProgress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ReadingChoicesTest {
    @Test
    fun mostRecentThreeKeepTabOrderForTiesAndShowTheirOwnPercent() {
        val tabs = listOf(10L, 20L, 30L, 20L, 20L, 40L, 50L).mapIndexed { i, visit ->
            BrowserTab("tab-$i", "https://example.test/", "", null, 0, visit, null, i == 6, "personal", null)
        }
        ReadingProgress("").use { reading ->
            // Seed a matching public mark even for the tab now flagged private.
            tabs.forEachIndexed { i, tab ->
                reading.resumeSynced(tab.spaceId, tab.id, tab.url, false, if (i == 5) 98 else 10 + i)
            }
            assertEquals(listOf(tabs[2] to 12, tabs[1] to 11, tabs[3] to 13), continueReadingTabs(tabs, reading))
            reading.setEnabled(false)
            assertTrue(continueReadingTabs(tabs, reading).isEmpty())
        }
    }

    /** Time the menu's synchronous selection and displayed percentages, excluding composition and setup. */
    @Test
    fun compareIndividualAndBatchedReads() {
        assumeTrue(BuildConfig.BAY_LAB)
        withFixture("<title>Test</title>") { origin ->
            seedSession(InstrumentationRegistry.getInstrumentation().targetContext, origin, count = 10)
            ActivityScenario.launch(MainActivity::class.java).use { session ->
                for (count in listOf(10, 1050)) {
                    session.onActivity { activity ->
                        val app = activity.browser.app
                        app.reading.setEnabled(true)
                        if (count > 10) {
                            val more = (11..count).map { ImportedTab("$origin/more/$it", "Entry $it") }
                            assertEquals(more.size, app.importTabs(more, archive = false))
                        }
                        assertEquals(count, app.tabs.size)
                        app.reading.clearSpace(null)
                        compareReads(activity.browser, marks = 0)
                    }
                    session.onActivity { activity ->
                        val app = activity.browser.app
                        val marked = app.tabs.take(if (count == 10) 5 else 200)
                        marked.forEachIndexed { i, tab ->
                            app.reading.resumeSynced(tab.spaceId, tab.id, tab.url, false, if (i % 5 == 0) 98 else i % 97 + 1)
                        }
                        compareReads(activity.browser, marked.size)
                    }
                }
            }
        }
    }

    private fun compareReads(browser: BrowserModel, marks: Int) {
        val app = browser.app
        fun individual() = app.tabs.filter { browser.readingPercent(it, unfinishedOnly = true) > 0 }
            .sortedByDescending { it.lastVisit }.take(3).map { it to browser.readingPercent(it) }
        fun batched() = continueReadingTabs(app.tabs, app.reading)

        val expected = individual()
        assertEquals(if (marks == 0) 0 else 3, expected.size)
        fun sample(times: MutableList<Long>, read: () -> List<Pair<BrowserTab, Int>>) {
            val start = System.nanoTime()
            val result = read()
            times += System.nanoTime() - start
            assertEquals(expected, result)
        }
        val old = mutableListOf<Long>()
        val batch = mutableListOf<Long>()
        repeat(10) { i ->
            if (i % 2 == 0) sample(old, ::individual)
            sample(batch, ::batched)
            if (i % 2 != 0) sample(old, ::individual)
        }
        for ((label, times) in listOf("individual" to old, "batched" to batch)) {
            val ms = times.drop(3).sorted().map { it / 1e6 }
            Log.i("BayBenchmark", "Reading $label tabs=${app.tabs.size} marks=$marks median=${ms[3]} ms range=${ms.first()}..${ms.last()}")
        }
    }
}
