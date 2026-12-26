import BayCore
import XCTest
@testable import Bay

@MainActor
final class TabGridTests: XCTestCase {
  func testAPhoneShowsTwoColumnsAndATabletMore() {
    XCTAssertEqual(TabGridLayout(width: 370, caption: 16).columns, 2)
    XCTAssertGreaterThan(TabGridLayout(width: 1000, caption: 16).columns, 3)
  }

  func testTheCardsFillTheWidth() {
    for width in [320, 370, 408, 768] as [CGFloat] {
      let layout = TabGridLayout(width: width, caption: 16)
      let used = layout.card.width * CGFloat(layout.columns) + TabGridLayout.gap * CGFloat(layout.columns - 1)
      XCTAssertLessThanOrEqual(used, width)
      XCTAssertGreaterThan(used, width - CGFloat(layout.columns))
    }
  }

  func testTheNewestOfAFewTabsStandsNearestThePlus() {
    let layout = TabGridLayout(width: 370, caption: 16)
    XCTAssertEqual(layout.leading(cards: 1, above: 0, room: 700), 1)
    XCTAssertEqual(layout.leading(cards: 2, above: 0, room: 700), 0)
    XCTAssertEqual(layout.leading(cards: 3, above: 0, room: 700), 1)
    // Cards that scroll begin at the start of their row.
    XCTAssertEqual(layout.leading(cards: 201, above: 0, room: 700), 0)
    XCTAssertEqual(layout.leading(cards: 0, above: 0, room: 700), 0)
  }

  func testPairChoicesKeepGridOrderAndSkipPinsEmptyCardsAndBothSidesOfPairs() {
    let tabs = [
      card("z"), card("pin"), card("left"), card("held"), card("empty", url: ""),
      card("right"), card("a"),
    ]
    let pair = TabPair(spaceId: "", leftId: "left", rightId: "right", focusedRight: false, ratio: 0.5)
    let choices = TabPair.choices(for: "held", tabs: tabs, pinTabs: ["site": "pin"], pairs: [pair])
    XCTAssertEqual(choices.map(\.id), ["z", "a"])
  }

  func testPairChoicesRequireTheHeldCardToStillBeSelectableAndUnpaired() {
    let tabs = [card("other"), card("pin"), card("empty", url: ""), card("left"), card("right")]
    let pair = TabPair(spaceId: "", leftId: "left", rightId: "right", focusedRight: false, ratio: 0.5)
    for held in ["missing", "pin", "empty", "left", "right", "other"] {
      XCTAssertTrue(TabPair.choices(for: held, tabs: tabs, pinTabs: ["site": "pin"], pairs: [pair]).isEmpty, held)
    }
  }

  private func card(_ id: String, url: String = "https://example.org/") -> BrowserTab {
    BrowserTab(
      id: id, url: url, title: id, favicon: nil, createdAt: 0, lastVisit: 0, snapshot: nil, private: false, spaceId: "", folderId: nil)
  }

  func testASiteIsNamedOnlyWhenTwoTitlesMatch() {
    let tab = { (id: String, title: String, url: String) in
      BrowserTab(
        id: id, url: url, title: title, favicon: nil, createdAt: 0, lastVisit: 0, snapshot: nil, private: false, spaceId: "", folderId: nil)
    }
    let names = CardNames().of([
      tab("a", "Home", "https://one.example/"), tab("b", "Home", "https://two.example/"), tab("c", "News", "https://three.example/"),
    ])
    XCTAssertEqual(names["a"]?.site, "one.example")
    XCTAssertEqual(names["b"]?.site, "two.example")
    XCTAssertNil(names["c"]?.site)
  }
}
