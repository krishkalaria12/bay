package bay.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

// UniFFI polls on the caller's dispatcher. Keep mutations ordered, but let leave run while a
// relay call is suspended. PhoneSync guards the full cycle across those suspension points.
internal val syncDispatcher = Dispatchers.IO.limitedParallelism(1)

/** Once started, a cycle or a poll that can join must finish even if its caller goes away. */
internal suspend fun <T> finishSync(block: suspend CoroutineScope.() -> T): T =
    withContext(NonCancellable + syncDispatcher, block)
