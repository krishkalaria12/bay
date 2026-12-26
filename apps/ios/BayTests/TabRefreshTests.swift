import BayCore
import XCTest

@testable import Bay

@MainActor
final class TabRefreshTests: XCTestCase {
  private func tab(_ id: String, in space: String, isPrivate: Bool = false) -> BrowserTab {
    BrowserTab(
      id: id, url: "", title: id, favicon: nil, createdAt: 0, lastVisit: 0,
      snapshot: nil, private: isPrivate, spaceId: space, folderId: nil)
  }

  func testOneSpaceReadsTabsOnceAndKeepsListOrder() {
    let store = CountingStore(noHandle: .init())
    store.rows = [tab("z", in: "s"), tab("a", in: "s")]
    let tabs = store.tabsForRefresh(spaceCount: 1, activeSpaceId: "s", showingPrivate: false, revision: 1)
    XCTAssertEqual(tabs.side, store.rows)
    XCTAssertEqual(tabs.all, store.rows)
    XCTAssertEqual(store.allReads, 1)
    XCTAssertEqual(store.sideReads, 0)
  }

  func testPrivateOrByteDistinctSpaceRequiresTheCoreEvenWithOneSpace() {
    let store = CountingStore(noHandle: .init())
    let active = "é"
    let first = tab("visible", in: active)
    for other in [tab("private", in: active, isPrivate: true), tab("foreign", in: "e\u{301}")] {
      store.rows = [first, other]
      let tabs = store.tabsForRefresh(spaceCount: 1, activeSpaceId: active, showingPrivate: false, revision: 1)
      XCTAssertEqual(tabs.side, [first])
      XCTAssertEqual(tabs.all, [first, other])
    }
    XCTAssertEqual(store.sideReads, 2)
  }

  func testRefreshFollowsTheCoreAcrossPrivateAndSpaceChanges() throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = BrowserStore.open(documentsDir: directory.path, newTabId: "normal", now: 0)
    let space = store.activeSpaceId()
    func check(_ expected: [String]) {
      let tabs = store.tabsForRefresh(
        spaceCount: store.spaces().count, activeSpaceId: store.activeSpaceId(),
        showingPrivate: store.showingPrivate(), revision: store.revision())
      XCTAssertEqual(tabs.side.map(\.id), expected)
      XCTAssertEqual(tabs.side, store.sideTabs())
      XCTAssertEqual(tabs.all, store.tabs())
    }

    let seen = store.revision()
    XCTAssertTrue(store.showPrivate())
    // Private became visible after the refresh read the space but before it read the tabs.
    XCTAssertTrue(store.tabsForRefresh(spaceCount: 1, activeSpaceId: space, showingPrivate: false, revision: seen).side.isEmpty)
    check([])
    XCTAssertTrue(store.dispatch(action: .newTab(tab: tab("secret", in: space, isPrivate: true), background: false)))
    check(["secret"])
    XCTAssertTrue(store.leavePrivate())
    check(["normal"])
    XCTAssertEqual(store.closeAllPrivateTabs(), 1)
    check(["normal"])
    let other = BrowserSpace(id: "other", name: "Other", color: .blue, icon: nil)
    XCTAssertTrue(store.dispatch(action: .createSpace(space: other, blankTab: tab("second", in: other.id))))
    check(["second"])
    XCTAssertTrue(store.dispatch(action: .selectSpace(id: space, blankTab: nil)))
    check(["normal"])
  }
}

private final class CountingStore: BrowserStore, @unchecked Sendable {
  var rows: [BrowserTab] = []
  var allReads = 0
  var sideReads = 0

  override func revision() -> UInt64 { 1 }

  override func tabs() -> [BrowserTab] {
    allReads += 1
    return rows
  }

  override func sideTabs() -> [BrowserTab] {
    sideReads += 1
    return Array(rows.prefix(1))
  }
}
