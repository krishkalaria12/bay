package bay.engine

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PreviewDownloadRefusalsTest {
  private val refusals = PreviewDownloadRefusals()
  private val attachment = "https://example.org/attachment"

  @Test fun lateCallbackAfterDismissalIsDeniedOnce() {
    refusals.record("$attachment#file", "work", false)
    // The preview has been disposed before the global callback. Legacy engines send no profile.
    assertFalse(refusals.consume(attachment, "", true))
    assertFalse(refusals.consume(attachment, "home", false))
    assertTrue(refusals.consume(attachment, "", false))
    assertFalse(refusals.consume(attachment, "", false))
  }

  @Test fun evictionDoesNotReplaceAnEarlierRefusalOrCrossSessions() {
    val lost = refusals.record(attachment, "work", false)
    refusals.record(attachment, "work", false)
    refusals.record(attachment, "work", true)
    refusals.forget(lost)
    assertTrue(refusals.consume(attachment, "work", false))
    assertFalse(refusals.consume(attachment, "work", false))
    assertTrue(refusals.consume(attachment, "", true))
  }
}
