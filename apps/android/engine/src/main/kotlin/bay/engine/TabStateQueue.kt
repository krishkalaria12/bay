package bay.engine

import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/** One serial worker for the whole store. Only scheduling and claiming a save need the lock. */
internal class TabStateQueue(
  private val worker: Executor = Executors.newSingleThreadExecutor { Thread(it, "BayTabStates") },
) {
  private class Save(var write: () -> Unit)
  private val pending = mutableMapOf<String, Save>()

  @Synchronized
  fun save(key: String, write: () -> Unit) {
    val previous = pending[key]
    if (previous != null) {
      previous.write = write
      return
    }
    val save = Save(write)
    pending[key] = save
    worker.execute {
      synchronized(this) {
        if (pending[key] === save) pending.remove(key)
      }
      save.write()
    }
  }

  /** Freeze earlier saves in place. A later save must never move ahead of a read, removal or flush. */
  @Synchronized
  fun ordered(work: () -> Unit) {
    pending.clear()
    worker.execute(work)
  }

  fun flush() {
    val drained = CountDownLatch(1)
    ordered { drained.countDown() }
    drained.await()
  }
}
