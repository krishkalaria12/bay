package bay.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Test

class SyncWorkTest {
    @Test
    fun pollsOffMainAndFinishesAfterCancellation() = runBlocking {
        val main = Thread.currentThread()
        val started = CompletableDeferred<Unit>()
        val answer = CompletableDeferred<Unit>()
        val polls = mutableListOf<Thread>()
        val cycle = launch {
            finishSync {
                polls += Thread.currentThread()
                started.complete(Unit)
                answer.await()
                polls += Thread.currentThread()
            }
        }
        started.await()
        cycle.cancel()
        // A second operation (such as leave) can run before the relay answers.
        val other = finishSync { Thread.currentThread() }
        answer.complete(Unit)
        cycle.join()
        assertNotSame(main, other)
        assertSame(main, Thread.currentThread())
        assertEquals(2, polls.size)
        polls.forEach { assertNotSame(main, it) }
    }
}
