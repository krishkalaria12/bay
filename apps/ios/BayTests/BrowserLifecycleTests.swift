import BayCore
import XCTest

@testable import Bay
@testable import BayEngine

@MainActor
final class BrowserLifecycleTests: XCTestCase {
  private func fixture(_ body: (BrowserModel) throws -> Void) throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    let previous = Engine.checkDownload
    defer { Engine.checkDownload = previous }
    let app = AppModel(barTitle: "", isolatedDocuments: directory.path)
    try body(BrowserModel(app: app, strings: Strings()))
  }

  func testLockDismissesEveryPanelAndSearchImmediately() throws {
    try fixture { browser in
      browser.app.dispatch(.lockPrivateTabs(enabled: true))
      browser.openTab("https://example.test/", privately: true)
      let panels: [BrowserModel.Panel] = [.translation, .page, .spaceOverview, .spaceEdit, .spaceNew, .save,
        .siteSettings, .link, .pin, .request, .reader, .inspect, .import]
      for panel in panels {
        browser.locked = false
        browser.panel = panel
        browser.appLeft()
        XCTAssertTrue(browser.locked)
        XCTAssertNil(browser.panel, "\(panel)")
      }
      browser.locked = false
      browser.drawerOpen = true
      browser.startFind()
      browser.searchFromBar()
      XCTAssertNotNil(browser.searching)
      browser.appLeft()
      XCTAssertEqual(browser.overlay, .none)
      XCTAssertNil(browser.searching)
      XCTAssertFalse(browser.drawerOpen)
      XCTAssertNil(browser.find)
    }
  }

  func testStartingFindAgainCancelsPendingQuery() throws {
    try fixture { browser in
      browser.startFind()
      let pending = Task<Void, Never> {}
      browser.findTimer = pending
      browser.startFind()
      XCTAssertTrue(pending.isCancelled)
      XCTAssertEqual(browser.find, .init())
    }
  }

  func testClosingOnePrivateTabReleasesOnlyItsSiteState() throws {
    try fixture { browser in
      browser.openTab("", privately: true)
      let first = browser.app.activeTabId
      browser.openTab("", privately: true)
      let second = browser.app.activeTabId
      for id in [first, second] {
        browser.privateRules[id] = ["example.test": ["div"]]
        browser.ampLeft[id] = ["https://example.test/"]
      }
      XCTAssertEqual(browser.closePrivate([first]), 1)
      XCTAssertNil(browser.privateRules[first])
      XCTAssertNil(browser.ampLeft[first])
      XCTAssertNotNil(browser.privateRules[second])
      XCTAssertNotNil(browser.ampLeft[second])
    }
  }

  func testReaderOpensInEachTabAtTheSameAddress() throws {
    try fixture { browser in
      let url = "https://example.com/story"
      for _ in 0..<2 {
        browser.openTab(url)
        let id = browser.app.activeTabId
        browser.changeSiteSetting { $0.reader = true }
        browser.views[id] = EngineView(isPrivate: true)
        browser.openReaderBySite(id, url: url)
        XCTAssertEqual(browser.autoReaderUrl[id], url)
      }
    }
  }

  func testPromotedPreviewReportsScroll() throws {
    try fixture { browser in
      let parent = try XCTUnwrap(browser.activeTab)
      let link = LinkPress(url: "https://example.test/", title: "", x: nil, y: nil, image: false)
      let preview = LinkPreview(parent: parent, link: link)
      browser.preview = preview
      browser.panel = .link
      browser.keepPreview(background: false)
      XCTAssertTrue(browser.activeView === preview.view)
      XCTAssertNotNil(preview.view.onScroll)
    }
  }
}
