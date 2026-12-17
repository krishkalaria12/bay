package bay.app.browser

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SleepProbeBackoffTest {
    @Test fun anUnansweredOrInvalidFrameDoesNotReleaseTheTabOrBlockOtherCandidates() {
        val probes = SleepProbeBackoff()
        assertFalse(probes.verified("timeout", null, 1_000))
        assertFalse(probes.verified("invalid", false, 2_000))
        assertTrue(probes.blocks("timeout"))
        assertTrue(probes.blocks("invalid"))
        assertTrue(probes.verified("idle", true, 2_100))
        assertFalse(probes.blocks("idle"))
        probes.expire(10_999)
        assertTrue(probes.blocks("timeout"))
        probes.expire(11_000)
        assertFalse(probes.blocks("timeout"))
        assertTrue(probes.blocks("invalid"))
        probes.remove("invalid")
        assertFalse(probes.pending())
    }
}
