package bay.app

import android.util.Log
import android.view.Choreographer
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import bay.app.browser.BOOKMARKS_TOP
import bay.app.browser.LibraryEdit
import bay.app.browser.LibraryPart
import bay.app.browser.bookmarksShown
import bay.app.browser.libraryActions
import bay.app.browser.switchSpace
import bay.core.Action
import bay.core.BookmarkNode
import kotlin.coroutines.resume
import kotlin.system.measureNanoTime
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class BookmarkSelectionTest {
    @Test
    fun selectionButtons() = withLibrary(tabCount = 50) { origin ->
        val app = browser.app
        val library = browser.library
        val now = AppModel.now()
        var from = 1
        for (size in listOf(100, 2000, 4999)) {
            val pages = (from..size).map { BookmarkNode.Url("page-$it", BOOKMARKS_TOP, "Title $it", "$origin/page/$it", now - it) }
            assertTrue(app.dispatch(Action.AddBookmarks(app.activeSpaceId, pages)))
            from = size + 1
            browser.openLibrary(LibraryPart.BOOKMARKS)
            // As in the panel, read once per revision, outside the selection timing.
            val rows = browser.bookmarksShown()
            assertEquals(size, rows.size)
            fun measure(label: String, toggle: (Int) -> Unit) {
                val samples = List(10) { i -> measureNanoTime { toggle(i) } }.drop(3).sorted()
                Log.i("BayBenchmark", "Bookmark footer $size $label: ${samples[3] / 1e6} ms")
            }
            measure("single") { i ->
                library.stopSelecting()
                library.toggle("page-${i + 1}")
                check(libraryActions(browser, rows).any { it.id == "share" })
            }
            library.toggle("page-20")
            measure("multi") { i ->
                library.toggle("page-${i + 30}")
                check(libraryActions(browser, rows).none { it.id == "share" })
            }
        }
    }

    private fun View.rootForTest(): ViewRootForTest? = when (this) {
        is ViewRootForTest -> this
        is ViewGroup -> (0 until childCount).firstNotNullOfOrNull { getChildAt(it).rootForTest() }
        else -> null
    }

    private fun MainActivity.findVisible(tag: String): SemanticsNode? {
        fun find(node: SemanticsNode): SemanticsNode? {
            if (node.config.getOrNull(SemanticsProperties.TestTag) == tag && !node.boundsInWindow.isEmpty) return node
            return node.children.firstNotNullOfOrNull(::find)
        }
        return window.decorView.rootForTest()?.semanticsOwner?.unmergedRootSemanticsNode?.let(::find)
    }

    private fun MainActivity.visible(tag: String) = findVisible(tag) != null

    private suspend fun frame() = suspendCancellableCoroutine<Long> { continuation ->
        Choreographer.getInstance().postFrameCallback { if (continuation.isActive) continuation.resume(it) }
    }

    private fun withLibrary(tabCount: Int = 15, test: suspend MainActivity.(String) -> Unit) {
        assumeTrue(BuildConfig.BAY_LAB)
        withFixture("<title>Test</title>") { origin ->
            seedSession(InstrumentationRegistry.getInstrumentation().targetContext, origin, count = tabCount)
            ActivityScenario.launch(MainActivity::class.java).use { session ->
                lateinit var activity: MainActivity
                session.onActivity { activity = it }
                runBlocking { withTimeout(60_000) { withContext(Dispatchers.Main) { activity.test(origin) } } }
            }
        }
    }

    /** Main-thread toggle until the correct actions appear in Compose semantics, excluding GPU presentation. */
    @Test
    fun selectionToSemantics() = withLibrary { origin ->
        val app = browser.app
        val now = AppModel.now()
        val pages = (1..4999).map { BookmarkNode.Url("page-$it", BOOKMARKS_TOP, "Title $it", "$origin/page/$it", now - it) }
        assertTrue(app.dispatch(Action.AddBookmarks(app.activeSpaceId, pages)))
        browser.openLibrary(LibraryPart.BOOKMARKS)
        while (!visible("bookmarks-screen")) frame()
        browser.library.toggle("page-1")
        while (!visible("library-select-share")) frame()
        repeat(12) { frame() }
        val samples = List(20) { i ->
            frame()
            val start = System.nanoTime()
            browser.library.toggle("page-2")
            val single = i % 2 == 1
            do { frame() } while (visible("library-select-share") != single || !visible("library-select-move"))
            (System.nanoTime() - start) / 1e6
        }
        Log.i("BayBenchmark", "Bookmark selection to semantics: ${samples.drop(3).sorted()[8]} ms")
    }

    @Test
    fun actionsFollowVisibleRows() = withLibrary { origin ->
        val app = browser.app
        val library = browser.library
        val space = app.activeSpaceId
        val now = AppModel.now()
        val folder = BookmarkNode.Folder("folder", BOOKMARKS_TOP, "Folder", listOf("link"), now)
        val link = BookmarkNode.Url("link", "folder", "Nested", "$origin/link", now)
        assertTrue(app.dispatch(Action.AddBookmarks(space, listOf(folder, link))))
        browser.openLibrary(LibraryPart.BOOKMARKS)
        suspend fun awaitActions(share: Boolean = false, preview: Boolean = false) {
            do { frame() } while (!visible("library-select-move") || visible("library-select-share") != share ||
                visible("library-select-preview") != preview || visible("library-select-rename") != (share || preview))
        }
        library.toggle("folder")
        awaitActions(preview = true)
        // A collapsed child must not turn a multi-selection into a single-folder action.
        library.toggle("link")
        awaitActions()
        library.toggle("folder")
        library.toggleFolder(space, "folder")
        awaitActions(share = true)
        val selectAll = checkNotNull(findVisible("library-select-all"))
        assertTrue(selectAll.config[SemanticsActions.OnClick].action?.invoke() == true)
        assertEquals(setOf("folder", "link"), library.selected.toSet())
        library.toggle("folder")
        // The footer must use the supplied rows even when the store still has the selected link.
        assertEquals(listOf("move", "remove"), libraryActions(browser, emptyList()).map { it.id })
        val move = libraryActions(browser, browser.bookmarksShown()).single { it.id == "move" }
        library.toggleFolder(space, "folder")
        awaitActions()
        // Move resolves the selection when tapped, even if the folder closed since composition.
        move.run()
        assertEquals(emptyList<String>(), (library.edit as LibraryEdit.Move).ids)
        library.edit = null
        library.search("Nested")
        library.toggle("link")
        awaitActions(share = true)
        val selectMatches = checkNotNull(findVisible("library-select-all"))
        assertTrue(selectMatches.config[SemanticsActions.OnClick].action?.invoke() == true)
        assertTrue(library.selected.isEmpty())
        library.toggle("link")
        browser.switchSpace("work", announce = false)
        awaitActions()
        browser.switchSpace(space, announce = false)
        awaitActions(share = true)
        assertTrue(app.dispatch(Action.RemoveBookmark(space, "link")))
        awaitActions()
    }
}
