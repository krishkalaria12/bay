import BayCore
import XCTest

@testable import Bay

@MainActor
final class TabGridPairTests: XCTestCase {
  private func tab(_ id: String) -> BrowserTab {
    BrowserTab(
      id: id, url: "https://example.org/", title: id, favicon: nil, createdAt: 0, lastVisit: 0,
      snapshot: nil, private: false, spaceId: "s", folderId: nil)
  }

  private func pair(_ left: String, _ right: String) -> TabPair {
    TabPair(spaceId: "s", leftId: left, rightId: right, focusedRight: true, ratio: 0.6)
  }

  func testPairAppearsAtItsLeftTabEvenWhenTheRightTabComesFirst() {
    let tabs = ["b", "c", "a", "d"].map(tab)
    let joined = pair("a", "b")
    let items = TabGridItem.items(tabs, groups: [], pairs: [joined])
    XCTAssertEqual(items.map(\.id), ["c", "pair-a", "d"])
    XCTAssertEqual(items.compactMap(\.pair), [joined])
    XCTAssertEqual(TabGridItem.items(tabs, groups: [], pairs: [pair("a", "missing")]).map(\.id), tabs.map(\.id))
    XCTAssertEqual(items.filter { $0.tab != nil }.map(\.index), [1, 3])
  }

  func testMissingAndGroupedPartnersDoNotClaimTabs() {
    let tabs = ["a", "b", "c", "d"].map(tab)
    let group = TabGroup(id: "g", spaceId: "s", title: "Group", color: .blue, collapsed: false, tabIds: ["b", "c"])
    let joined = pair("a", "d")
    let items = TabGridItem.items(tabs, groups: [group], pairs: [
      pair("a", "missing"), pair("b", "a"), pair("d", "c"), joined,
    ])
    XCTAssertEqual(items.map(\.id), ["pair-a", "stack-g", "b", "c"])
    XCTAssertEqual(items.compactMap(\.pair), [joined])
    XCTAssertEqual(items.compactMap(\.group), [group, group, group])
  }

  func testOverlappingPairsUseTheFirstValidMatchForEachTab() {
    let tabs = ["a", "b", "c", "d"].map(tab)
    let first = pair("a", "b")
    let last = pair("d", "b")
    let items = TabGridItem.items(tabs, groups: [], pairs: [first, pair("a", "c"), pair("b", "c"), last])
    XCTAssertEqual(items.map(\.id), ["pair-a", "pair-d"])
    XCTAssertEqual(items.compactMap(\.pair), [first, last])
  }

  func testNoPairsKeepsCollapsedGroupsAndOriginalTabIndices() {
    let tabs = ["a", "b", "c", "d"].map(tab)
    let group = TabGroup(id: "g", spaceId: "s", title: "Group", color: .blue, collapsed: true, tabIds: ["b", "c"])
    let items = TabGridItem.items(tabs, groups: [group], pairs: [])
    XCTAssertEqual(items.map(\.id), ["a", "stack-g", "d"])
    XCTAssertEqual(items.compactMap(\.tab), [tabs[0], tabs[3]])
    XCTAssertEqual(items.last?.index, 3)
  }
}
