import XCTest

@testable import BayEngine

final class VoiceTests: XCTestCase {
  func testVoiceSearchWaitsThroughShortPausesAndEndsAfterSilence() {
    var silence = VoiceSilence()
    XCTAssertFalse(silence.ended(level: 0, seconds: 2))
    XCTAssertFalse(silence.ended(level: 0.2, seconds: 0.5))
    XCTAssertFalse(silence.ended(level: 0.001, seconds: 1))
    XCTAssertFalse(silence.ended(level: 0.1, seconds: 0.5))
    XCTAssertFalse(silence.ended(level: 0, seconds: 1))
    XCTAssertTrue(silence.ended(level: 0, seconds: 0.6))
  }
}
