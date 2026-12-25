package bay.design

import androidx.compose.runtime.MonotonicFrameClock
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class SteadyClockTest {
    /** Hands out the given frame times, in milliseconds. */
    private class Frames(vararg times: Long) : MonotonicFrameClock {
        private val left = times.toMutableList()
        override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R = onFrame(left.removeAt(0) * 1_000_000)
    }

    private fun seen(vararg times: Long) = runBlocking {
        val clock = SteadyClock(Frames(*times))
        times.map { clock.withFrameNanos { it / 1_000_000 } }
    }

    @Test
    fun framesOnTimePassAsTheyAre() = assertEquals(listOf(100L, 116L, 133L, 150L), seen(100, 116, 133, 150))

    @Test
    fun aLateFrameCountsAsOneStep() = assertEquals(listOf(100L, 134L, 150L), seen(100, 230, 246))

    @Test
    fun twoAnimationsInOneFrameSeeTheSameTime() = assertEquals(listOf(100L, 134L, 134L), seen(100, 300, 300))
}
