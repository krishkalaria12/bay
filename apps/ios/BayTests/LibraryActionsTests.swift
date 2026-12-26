#if BAY_LAB
import BayCore
import BayEngine
import Combine
import QuartzCore
import XCTest

@testable import Bay

@MainActor
final class LibraryActionsTests: XCTestCase {
  private func fixture(tabs: Int, rows: Int, run: (BrowserModel) throws -> Void) throws {
    try XCTSkipUnless(Bundle.main.bundleIdentifier == "in.krishkalaria.bay.mobile.native.lab")
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    func entry(_ kind: String, _ n: Int) -> [String: Any] {
      ["id": "\(kind)-\(n)", "spaceId": "work", "url": "http://127.0.0.1:1/\(kind)/\(n)", "title": "Page \(n)",
       "createdAt": n, "lastVisit": n, "closedAt": n, "visits": 1]
    }
    let data: [String: Any] = [
      "version": 2, "activeSpaceId": "work", "activeTabId": "tab-1",
      "spaces": [["id": "personal", "name": "Personal"], ["id": "work", "name": "Work"]],
      "tabs": (1...tabs).map { entry("tab", $0) },
      "history": (1...rows).map { entry("history", $0) },
      "archive": (1...rows).map { entry("archive", $0) },
      "preferences": ["welcomed": true, "openSearchOnLaunch": false],
    ]
    try JSONSerialization.data(withJSONObject: data).write(to: directory.appendingPathComponent("browser.json"))
    let app = AppModel(barTitle: "", isolatedDocuments: directory.path)
    let checkDownload = Engine.checkDownload
    defer { Engine.checkDownload = checkDownload }
    let browser = BrowserModel(app: app, strings: Strings())
    XCTAssertEqual(app.tabs.count, tabs)
    XCTAssertEqual(app.activeTabId, "tab-1")
    browser.refreshMounted()
    try run(browser)
  }

  func testHistoryQueuesInLibraryOrderAndUnblocksAfterAStall() throws {
    try fixture(tabs: 100, rows: 100) { browser in
      let app = browser.app
      browser.openDrawer(.history)
      let urls = browser.libraryIds
      browser.library.selected = Set(urls.reversed()).union(["gone"])
      // A finished foreground load leaves pressure as the only reason to block admission.
      browser.failed.insert("tab-1")
      browser.pressure = .critical
      var changes = 0
      let watch = app.$revision.dropFirst().sink { _ in changes += 1 }
      defer { watch.cancel() }
      browser.openSelectedHistory()
      XCTAssertFalse(browser.drawerOpen)
      XCTAssertEqual(changes, 1)
      XCTAssertEqual(app.activeTabId, "tab-1")
      XCTAssertEqual(browser.mounted, ["tab-1"])
      XCTAssertEqual(browser.toast?.text, browser.strings.t("toast.openedTabs", ["count": "100"]))
      let opened = app.tabs.dropFirst(100)
      XCTAssertEqual(opened.map(\.url), urls)
      XCTAssertTrue(opened.allSatisfy { !$0.private && $0.spaceId == "work" && browser.reasons[$0.id] == "queued" })
      browser.pressure = .warning
      browser.refreshMounted()
      XCTAssertEqual(browser.mounted, ["tab-1"])

      // A new foreground load stalls while pressure eases. Its deadline must still release the queue.
      browser.failed.remove("tab-1")
      browser.pressure = .normal
      browser.refreshMounted()
      XCTAssertNotNil(browser.schedulerTimer)
      XCTAssertEqual(browser.mounted, ["tab-1"])
      let stalled = app.tabs.map { browser.activity($0, admitted: $0.id == "tab-1") }
      let plan = browser.scheduler.plan(tabs: stalled, pressure: .normal, memoryMb: 2048, lowPower: true,
        now: Int64(CACurrentMediaTime() * 1000) + 16_000)
      let first = try XCTUnwrap(opened.first)
      XCTAssertEqual(plan.live, ["tab-1", first.id])
      XCTAssertTrue(plan.waiting)
      XCTAssertTrue(opened.dropFirst().allSatisfy { plan.reasons[$0.id] == "queued" })
    }
  }

  func testRestorePublishesOnceAndOnlyMountsTheLastRestoredPage() throws {
    try fixture(tabs: 100, rows: 100) { browser in
      let app = browser.app
      browser.openDrawer(.archive)
      let rows = browser.archiveShown
      browser.library.selected = Set(rows.map(\.tab.id)).union(["gone"])
      browser.overlay = .tabs
      var changes = 0
      let watch = app.$revision.dropFirst().sink { _ in changes += 1 }
      defer { watch.cancel() }
      browser.restoreSelectedArchive()
      XCTAssertFalse(browser.drawerOpen)
      XCTAssertEqual(browser.overlay, .none)
      XCTAssertTrue(browser.archiveShown.isEmpty)
      XCTAssertEqual(changes, 1)
      let restored = app.tabs.dropFirst(100)
      XCTAssertEqual(restored.map(\.url), rows.map(\.tab.url))
      XCTAssertEqual(app.activeTabId, restored.last?.id)
      XCTAssertEqual(browser.mounted.first, app.activeTabId)
      XCTAssertTrue(restored.dropLast().allSatisfy { browser.reasons[$0.id] == "sleeping" })
      XCTAssertTrue(app.jumpTab(forward: false))
      XCTAssertEqual(app.activeTabId, restored.dropLast().last?.id)
    }
  }

  func testPrivateStaysVisibleForHistoryAndReturnsToTheSpaceForRestore() throws {
    try fixture(tabs: 2, rows: 3) { browser in
      browser.openTab("http://127.0.0.1:1/private", privately: true)
      let privateId = browser.app.activeTabId
      defer { browser.closePrivate([privateId]) }
      browser.openDrawer(.history)
      browser.library.selected = Set(browser.libraryIds)
      browser.openSelectedHistory()
      XCTAssertTrue(browser.inPrivate)
      XCTAssertEqual(browser.app.activeTabId, privateId)
      XCTAssertEqual(browser.app.tabs.map(\.id), [privateId])
      XCTAssertEqual(browser.app.allTabs.filter { !$0.private && $0.spaceId == "work" }.count, 5)
      browser.openDrawer(.archive)
      browser.library.selected = Set(browser.libraryIds)
      browser.restoreSelectedArchive()
      XCTAssertFalse(browser.inPrivate)
      XCTAssertEqual(browser.app.privateTabCount, 1)
      XCTAssertEqual(browser.app.activeTabId, browser.app.tabs.last?.id)
    }
  }

  func testSearchAndStaleSelectionsRespectSingleItemBehavior() throws {
    try fixture(tabs: 2, rows: 3) { browser in
      browser.openDrawer(.history)
      browser.library.selected = Set(browser.libraryIds)
      browser.library.query = "Page 2"
      let url = try XCTUnwrap(browser.libraryIds.first)
      browser.openSelectedHistory()
      XCTAssertEqual(browser.activeTab?.url, url)
      XCTAssertEqual(browser.app.tabs.count, 3)
      XCTAssertNil(browser.toast)
      browser.openDrawer(.archive)
      browser.library.selected = Set(browser.libraryIds)
      browser.library.query = "Page 3"
      let archived = try XCTUnwrap(browser.archiveShown.first)
      browser.restoreSelectedArchive()
      XCTAssertEqual(browser.activeTab?.url, archived.tab.url)
      XCTAssertEqual(browser.app.tabs.count, 4)
      browser.openDrawer(.history)
      browser.library.selected = ["gone"]
      browser.openSelectedHistory()
      XCTAssertNil(browser.toast)
      XCTAssertEqual(browser.app.tabs.count, 4)
    }
  }

  func testRowsRemovedAfterSelectionAreNotQueuedOrCounted() throws {
    try fixture(tabs: 2, rows: 3) { browser in
      browser.openDrawer(.history)
      let urls = browser.libraryIds
      browser.library.selected = Set(urls)
      // Simulate a store change between reading the search results and applying the selection.
      let watch = browser.$drawerOpen.dropFirst().sink { _ in
        _ = browser.app.store.removeListed(kind: .history, spaceId: "work", ids: Array(urls.dropFirst()))
      }
      defer { watch.cancel() }
      browser.openSelectedHistory()
      XCTAssertEqual(browser.app.tabs.count, 3)
      XCTAssertEqual(browser.app.tabs.last?.url, urls.first)
      XCTAssertEqual(browser.app.activeTabId, "tab-1")
      XCTAssertEqual(browser.toast?.text, browser.strings.t("toast.openedTab", ["count": "1"]))
    }
  }

  func testStaleArchiveSelectionCannotSwitchBackToTheOldSpace() throws {
    try fixture(tabs: 2, rows: 3) { browser in
      browser.openDrawer(.archive)
      browser.library.selected = Set(browser.libraryIds)
      let store = browser.app.store
      XCTAssertTrue(store.dispatch(action: .selectSpace(id: "personal", blankTab: BrowserModel.blankTab(spaceId: "personal"))))
      browser.restoreSelectedArchive()
      XCTAssertEqual(store.activeSpaceId(), "personal")
      XCTAssertEqual(store.archive(spaceId: "work").count, 3)
    }
  }

  /// Main-thread handler time only, including selection filtering. No page host or frame rendering.
  func testMeasureSelection() throws {
    for (tabs, count) in [(10, 2), (100, 100), (1000, 100)] {
      for part in [LibraryPart.history, .archive] {
        for _ in 0..<3 {
          try fixture(tabs: tabs, rows: 1000) { browser in
            browser.openDrawer(part)
            let picked = Array(browser.libraryIds.prefix(count))
            XCTAssertEqual(picked.count, count)
            browser.library.selected = Set(picked)
            let start = DispatchTime.now().uptimeNanoseconds
            if part == .history { browser.openSelectedHistory() } else { browser.restoreSelectedArchive() }
            let elapsed = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
            print("Library timing \(part) tabs \(tabs) selected \(count) ms \(elapsed)")
            XCTAssertEqual(browser.app.tabs.count, tabs + count)
            XCTAssertEqual(browser.app.activeTabId, part == .history ? "tab-1" : (browser.app.tabs.last?.id ?? ""))
            XCTAssertFalse(browser.drawerOpen)
          }
        }
      }
    }
  }
}
#endif
