package bay.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BayPullMotionTest {
  private val threshold = 168f

  @Test
  fun `the page slows past the trigger and never stops dead`() {
    var last = 0f
    var step = Float.MAX_VALUE
    for (finger in 10..3_000 step 10) {
      val offset = BayPull.offset(finger.toFloat(), threshold)
      assertTrue(offset > last)
      assertTrue(offset - last <= step + 0.01f)
      step = offset - last
      last = offset
    }
    assertTrue(last < threshold * 2)
    assertEquals(0f, BayPull.offset(-40f, threshold), 0f)
  }

  @Test
  fun `a pull can start from where the page already is`() {
    for (offset in listOf(0f, 40f, threshold, threshold * 1.4f)) {
      assertEquals(offset, BayPull.offset(BayPull.finger(offset, threshold), threshold), 0.1f)
    }
  }

  @Test
  fun `a release starts at the finger's speed`() {
    val settle = BaySettle(from = 220f, to = threshold, velocity = 900f)
    assertEquals(220f, settle.at(0f), 0.001f)
    assertEquals(900f, (settle.at(0.001f) - settle.at(0f)) / 0.001f, 40f)
  }

  @Test
  fun `the page comes to rest on its mark`() {
    for (velocity in listOf(-2_000f, 0f, 2_000f)) {
      val settle = BaySettle(from = 200f, to = 0f, velocity = velocity)
      assertFalse(settle.settled(0f))
      assertTrue(settle.settled(1f))
      assertEquals(0f, settle.at(1f), 0.5f)
    }
  }

  @Test
  fun `the spinner gathers speed`() {
    assertEquals(0f, BayPull.spin(0f), 0f)
    val first = BayPull.spin(0.05f)
    val later = BayPull.spin(1.05f) - BayPull.spin(1f)
    assertTrue(first > 0f && first < later / 3)
  }
}
