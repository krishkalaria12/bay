package bay.app

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.PinnedRows
import bay.app.browser.groupPinnedRows
import bay.core.BrowserFolder
import bay.core.PinKind
import bay.core.PinnedSite
import kotlin.system.measureNanoTime
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Compare grouping on the main thread, excluding Compose layout, drawing and input handling. */
@RunWith(AndroidJUnit4::class)
class PinnedRowsPerformanceTest {
    @Test
    fun groupPinnedRowsByFolder() {
        assumeTrue(BuildConfig.BAY_LAB)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        for ((numRows, numFolders) in listOf(100 to 10, 1000 to 100, 5000 to 500)) {
            val folders = List(numFolders) { BrowserFolder("folder-$it", "personal", "Folder $it") }
            val rows = List(numRows) {
                PinnedSite("pin-$it", "https://example.com/$it", "site $it", null, "personal", PinKind.ROW, "folder-${it % numFolders}")
            }
            fun nestedFilters(): PinnedRows {
                val loose = rows.filter { it.folderId == null }
                val grouped = folders.map { folder -> folder to rows.filter { it.folderId == folder.id } }
                return PinnedRows(loose, grouped)
            }

            val before = mutableListOf<Long>()
            val after = mutableListOf<Long>()
            repeat(10) { round ->
                lateinit var old: PinnedRows
                lateinit var new: PinnedRows
                instrumentation.runOnMainSync {
                    fun baseline() { before += measureNanoTime { old = nestedFilters() } }
                    fun singlePass() { after += measureNanoTime { new = groupPinnedRows(rows, folders) } }
                    // Alternate which implementation goes first. Check the whole result outside the timers.
                    if (round % 2 == 0) {
                        baseline()
                        singlePass()
                    } else {
                        singlePass()
                        baseline()
                    }
                }
                assertEquals(old, new)
            }
            fun stats(samples: List<Long>): String {
                val ms = samples.drop(3).sorted().map { it / 1e6 }
                return "median=${ms[3]} ms range=${ms.first()}..${ms.last()} ms"
            }
            Log.i("BayBenchmark", "Pins $numRows rows $numFolders folders: nested ${stats(before)}, grouped ${stats(after)}")
        }
    }
}
