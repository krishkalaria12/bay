import BayCore
import XCTest

@testable import Bay

final class SettingsTests: XCTestCase {
  func testConfirmIgnoresTheSecondTapOfADoubleTap() {
    let start = Date()
    var guarding = ConfirmGuard()
    XCTAssertFalse(guarding.accepts(at: start))
    guarding.open(at: start)
    XCTAssertFalse(guarding.accepts(at: start.addingTimeInterval(0.3)))
    XCTAssertTrue(guarding.accepts(at: start.addingTimeInterval(0.5)))
  }

  func testEachThemeHasItsLookAndMatchPhoneHandsItBack() {
    XCTAssertEqual(ThemeChoice.dark.interfaceStyle, .dark)
    XCTAssertEqual(ThemeChoice.light.interfaceStyle, .light)
    XCTAssertEqual(ThemeChoice.system.interfaceStyle, .unspecified)
  }
}
