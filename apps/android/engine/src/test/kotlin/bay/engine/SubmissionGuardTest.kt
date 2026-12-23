package bay.engine

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SubmissionGuardTest {
  @Test fun pendingPostAndCommittedPostBothBlockRecovery() {
    val guard = SubmissionGuard()
    guard.start(1, true)
    assertFalse(guard.safe)
    guard.finish(1, post = true, replaced = true)
    assertFalse(guard.safe)
    guard.start(2, false)
    guard.finish(2, post = false, replaced = false)
    assertFalse(guard.safe)
    guard.finish(3, post = false, replaced = true)
    assertTrue(guard.safe)
  }

  @Test fun unknownAndRestoredEntriesRequireExplicitReload() {
    val guard = SubmissionGuard()
    assertFalse(guard.safe)
    guard.finish(1, post = false, replaced = true, restored = true)
    assertFalse(guard.safe)
    guard.finish(2, post = false, replaced = true)
    assertTrue(guard.safe)
  }

  @Test fun staleCompletionCannotClearTheNewerPost() {
    val guard = SubmissionGuard()
    guard.finish(0, post = false, replaced = true)
    guard.start(1, true)
    guard.start(2, true)
    guard.finish(1, post = false, replaced = false)
    assertFalse(guard.safe)
    guard.finish(2, post = true, replaced = false)
    assertTrue(guard.safe)
  }

  @Test fun scriptSubmissionSurvivesSameDocumentChanges() {
    val guard = SubmissionGuard()
    guard.submitted()
    guard.finish(1, post = false, replaced = false)
    assertFalse(guard.safe)
    guard.finish(2, post = false, replaced = true)
    assertTrue(guard.safe)
  }
}
