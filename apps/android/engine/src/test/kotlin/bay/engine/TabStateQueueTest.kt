package bay.engine

import java.util.concurrent.Executors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Test

class TabStateQueueTest {
  @Test fun rapidSwitchesKeepOnePendingSavePerTab() {
    val work = ArrayDeque<Runnable>()
    val queue = TabStateQueue { work.add(it) }
    val writes = mutableListOf<Int>()
    repeat(20) { index -> queue.save("tab${index % 5}") { writes += index } }

    assertEquals(5, work.size)
    work.forEach { it.run() }
    assertEquals((15..19).toList(), writes)
  }

  @Test fun laterSavesNeverCrossAReadOrDeletion() {
    val work = ArrayDeque<Runnable>()
    val queue = TabStateQueue { work.add(it) }
    val seen = mutableListOf<String?>()
    var value: String? = null
    queue.save("a") { value = "first" }
    queue.ordered { seen += value }
    queue.save("a") { value = "second" }
    queue.ordered { value = null }
    queue.ordered { seen += value }
    queue.save("a") { value = "last" }

    work.forEach { it.run() }
    assertEquals(listOf("first", null), seen)
    assertEquals("last", value)
  }

  @Test fun backgroundFlushWaitsForTheWorker() {
    val worker = Executors.newSingleThreadExecutor()
    try {
      val queue = TabStateQueue(worker)
      var writer: Thread? = null
      val seen = mutableListOf<Int>()
      repeat(20) { index ->
        queue.save("tab$index") {
          writer = Thread.currentThread()
          seen += index
        }
      }
      queue.flush()
      assertNotSame(Thread.currentThread(), writer)
      assertEquals((0..19).toList(), seen)
    } finally {
      worker.shutdown()
    }
  }
}
