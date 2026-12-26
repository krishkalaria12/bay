import XCTest

@testable import Bay

final class MenuTests: XCTestCase {
  func testAPrivateTabOffersNothingThatWouldBeKept() {
    XCTAssertEqual(HeldOffer.offers(privately: true, pinned: false, pairable: true, spaces: 3), [.copy, .more, .close])
  }

  func testAPinnedTabStaysOutOfGroupsAndCloseIsNearestTheThumb() {
    XCTAssertEqual(HeldOffer.offers(privately: false, pinned: true, pairable: false, spaces: 2), [.pin, .space, .copy, .more, .close])
    XCTAssertEqual(HeldOffer.offers(privately: false, pinned: false, pairable: true, spaces: 1), [.pin, .group, .pair, .copy, .more, .close])
  }

  func testAPageLostForWantOfAConnectionLoadsOnceItIsBack() {
    var retry = ConnectionRetry()
    XCTAssertFalse(retry.loadsAgain(offline: true, up: false, age: 0))
    XCTAssertTrue(retry.loadsAgain(offline: false, up: true, age: 1))
  }

  func testAPageThatFailsOnAWorkingConnectionIsNotLoadedOverAndOver() {
    var site = ConnectionRetry()
    XCTAssertFalse(site.loadsAgain(offline: false, up: true, age: 60))
    var fresh = ConnectionRetry()
    XCTAssertFalse(fresh.loadsAgain(offline: true, up: true, age: 0), "It failed just now, with a connection")
    var old = ConnectionRetry()
    XCTAssertTrue(old.loadsAgain(offline: true, up: true, age: 60), "It failed while another tab showed")
  }
}
