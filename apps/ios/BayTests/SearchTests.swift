import BayCore
import SwiftUI
import XCTest

@testable import Bay

/// The arithmetic under search: how many rows fit, where the arrow keys go, what waits in the field and what is asked
/// of the store.
@MainActor
final class SearchTests: XCTestCase {
  func testEightRowsOrAsManyAsFit() {
    XCTAssertEqual(SearchSheet.rows(room: 900, rowHeight: 56), 8)
    XCTAssertEqual(SearchSheet.rows(room: 56 * 5 + 40, rowHeight: 56), 5)
    // The best match shows however little is left.
    XCTAssertEqual(SearchSheet.rows(room: 20, rowHeight: 56), 1)
    XCTAssertEqual(SearchSheet.rows(room: -80, rowHeight: 56), 1)
  }

  func testARowGrowsWithTheText() {
    XCTAssertEqual(SearchSheet.rowHeight(.large), 56)
    XCTAssertGreaterThan(SearchSheet.rowHeight(.accessibility3), 56)
  }

  func testMorePinsThanFitShowHalfOfTheNext() {
    XCTAssertEqual(SearchSheet.pinWidth(room: 380, count: 5), 76)
    let width = SearchSheet.pinWidth(room: 380, count: 9)
    XCTAssertEqual(380 / width, 4.5, accuracy: 0.001)
    XCTAssertGreaterThanOrEqual(width, SearchSheet.pinStep)
  }

  func testArrowsWalkUpFromTheField() {
    // Best match first; the third is only words.
    let opens = [true, true, false, true]
    XCTAssertEqual(SearchKeys.moved(nil, up: true, opens: opens), 0)
    XCTAssertEqual(SearchKeys.moved(1, up: true, opens: opens), 3)
    XCTAssertEqual(SearchKeys.moved(3, up: true, opens: opens), 3, "It stays on the furthest line")
    XCTAssertEqual(SearchKeys.moved(3, up: false, opens: opens), 1)
    XCTAssertNil(SearchKeys.moved(0, up: false, opens: opens), "Down from the nearest goes back to the field")
    XCTAssertNil(SearchKeys.moved(nil, up: false, opens: opens))
    XCTAssertNil(SearchKeys.moved(nil, up: true, opens: [false]))
  }

  func testTypedWordsWaitAMinute() {
    let typed = SearchDraft(text: "evening ferry", at: Date(timeIntervalSince1970: 1000))
    XCTAssertEqual(typed.text(at: Date(timeIntervalSince1970: 1059)), "evening ferry")
    XCTAssertNil(typed.text(at: Date(timeIntervalSince1970: 1060)))
  }

  func testAnAddressOpensWithItselfAndANewSearchWithWhatWaited() {
    var page = SearchSession(inNewTab: false, privately: false, origin: .page, address: "https://example.com/")
    page.draft = "evening ferry"
    var words = SearchWords(page)
    XCTAssertEqual(words.text, "https://example.com/")
    XCTAssertTrue(words.untouched)
    words.text = ""
    XCTAssertFalse(words.untouched)

    let new = SearchWords(SearchSession(inNewTab: true, privately: false, origin: .page, draft: "evening ferry"))
    XCTAssertEqual(new.text, "evening ferry")
    XCTAssertFalse(new.untouched)
  }

  func testTheStoreIsAskedOnceForTheSameWords() {
    let found = SearchFound()
    let session = SearchSession(inNewTab: true, privately: false, origin: .start)
    var asked = 0
    func look(_ text: String, space: String = "home") {
      var words = SearchWords(session)
      words.text = text
      let question = SearchFound.Question(session: session, words: words, asking: false, engine: [], site: [], page: nil, locked: false, space: space, sync: nil)
      _ = found.answer(to: question) {
        asked += 1
        return .init(search: AddressSearch(scope: .web, query: text, commands: [], localOnly: false), rows: .init(), synced: [])
      }
    }
    look("a")
    look("a")
    XCTAssertEqual(asked, 1)
    look("ab")
    XCTAssertEqual(asked, 2)
    look("ab", space: "work")
    XCTAssertEqual(asked, 3)
  }

  func testAFloatingKeyboardLiftsNothing() {
    let window = CGRect(x: 0, y: 0, width: 402, height: 874)
    XCTAssertEqual(KeyboardRise.height(of: CGRect(x: 0, y: 546, width: 402, height: 328), in: window), 328)
    XCTAssertEqual(KeyboardRise.height(of: CGRect(x: 0, y: 874, width: 402, height: 328), in: window), 0)
    XCTAssertEqual(KeyboardRise.height(of: CGRect(x: 40, y: 400, width: 320, height: 240), in: window), 0)
  }
}
