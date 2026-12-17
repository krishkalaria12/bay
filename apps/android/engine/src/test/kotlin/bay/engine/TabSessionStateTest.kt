package bay.engine

import java.io.ByteArrayOutputStream
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TabSessionStateTest {
  private val bytes = byteArrayOf(0, 1, 2, -1, 42)
  private val saved = ByteArrayOutputStream().also { TabSessionState.write(it, "work", bytes) }.toByteArray()

  @Test fun restoresOnlyInTheProfileThatWroteTheSession() {
    assertArrayEquals(bytes, TabSessionState.read(saved.inputStream(), "work"))
    assertNull(TabSessionState.read(saved.inputStream(), "personal"))
    assertNull(TabSessionState.read(saved.inputStream(), "work-2"))
  }

  @Test fun fallsBackToTheSavedUrlForLegacyAndIncompleteSessions() {
    assertNull(TabSessionState.read(bytes.inputStream(), "work"))
    for (length in saved.indices) {
      assertNull(TabSessionState.read(saved.inputStream(0, length), "work"))
    }
  }
}
