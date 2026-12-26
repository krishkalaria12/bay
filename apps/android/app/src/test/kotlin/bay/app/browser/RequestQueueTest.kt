package bay.app.browser

import bay.engine.PageRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RequestQueueTest {
    private val queue = RequestQueue()

    private fun ask(tab: String, id: String) = queue.add(tab, PageRequest(id, "alert", "", "https://$tab.example"))

    private fun shown() = queue.shown?.request?.id

    @Test
    fun aBackgroundTabsQuestionWaitsForItsTab() {
        ask("mail", "a")
        assertNull(shown())
        assertFalse(queue.show("news"))
        assertTrue(queue.asks("mail"))
        assertTrue(queue.show("mail"))
        assertEquals("a", shown())
    }

    @Test
    fun aTabsQuestionsComeInTheOrderAsked() {
        ask("mail", "a")
        ask("news", "b")
        ask("mail", "c")
        val order = buildList {
            while (queue.show("mail")) queue.take()?.let { add(it.request.id) }
        }
        assertEquals(listOf("a", "c"), order)
        assertTrue(queue.asks("news"))
    }

    @Test
    fun aNewQuestionLeavesTheOneShowing() {
        ask("mail", "a")
        queue.show("mail")
        ask("mail", "b")
        assertEquals("a", shown())
    }

    @Test
    fun aShelvedQuestionComesBackFirst() {
        ask("mail", "a")
        ask("mail", "b")
        queue.show("mail")
        queue.shelve()
        assertNull(queue.take())
        queue.show("mail")
        assertEquals("a", shown())
    }

    @Test
    fun aClosedTabAsksNothingMore() {
        ask("mail", "a")
        ask("mail", "b")
        ask("news", "c")
        queue.show("news")
        assertFalse(queue.drop("mail"))
        assertFalse(queue.asks("mail"))
        assertEquals("c", shown())
        assertTrue(queue.drop("news"))
        assertNull(shown())
    }
}
