import BayCore
import Combine
import SwiftUI
import XCTest

@testable import Bay

/// What a store change and a scrolled frame cost the main thread, on a phone with a lot in it.
@MainActor
final class MobileRefreshTests: XCTestCase {
  private static let folders = 50
  private static let marks = 99

  /// 5 spaces, `tabs` tabs (`here` of every space's or all in the one showing), 50 pins, 50 sites with settings,
  /// 50 downloads, 5,000 bookmarks, 1,000 pages of history and 500 icons.
  private func fixture(tabs: Int = 200, here: Bool = false, run: @MainActor (AppModel) throws -> Void) throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    func space(_ n: Int) -> String { n == 0 ? "personal" : "space-\(n)" }
    func page(_ kind: String, _ n: Int) -> String { "https://\(kind)\(n % 500).example/articles/\(n)?ref=home" }
    func title(_ kind: String, _ n: Int) -> String { "\(kind) \(n): a page with an ordinary title" }
    var tree: [String: Any] = [
      "bookmarks": [
        "kind": "folder", "id": "bookmarks", "parentId": NSNull(), "title": "", "addedAt": 0,
        "children": (0..<Self.folders).map { "folder-\($0)" },
      ] as [String: Any]
    ]
    for folder in 0..<Self.folders {
      tree["folder-\(folder)"] = [
        "kind": "folder", "id": "folder-\(folder)", "parentId": "bookmarks", "title": "Folder \(folder)", "addedAt": folder,
        "children": (0..<Self.marks).map { "mark-\(folder)-\($0)" },
      ] as [String: Any]
      for n in 0..<Self.marks {
        tree["mark-\(folder)-\(n)"] = [
          "kind": "url", "id": "mark-\(folder)-\(n)", "parentId": "folder-\(folder)", "addedAt": n,
          "title": title("Bookmark", folder * Self.marks + n), "url": page("mark", folder * Self.marks + n),
        ] as [String: Any]
      }
    }
    let data: [String: Any] = [
      "version": 2, "activeSpaceId": "personal", "activeTabId": "tab-0",
      "spaces": (0..<5).map { ["id": space($0), "name": "Space \($0)", "color": "blue"] },
      "tabs": (0..<tabs).map {
        ["id": "tab-\($0)", "url": page("tab", $0), "title": title("Tab", $0), "createdAt": $0, "lastVisit": $0,
         "spaceId": here ? "personal" : space($0 % 5)] as [String: Any]
      },
      "folders": (0..<5).map { ["id": "pins-\($0)", "name": "Pins \($0)", "spaceId": "personal"] },
      "pinnedSites": (0..<50).map {
        ["id": "pin-\($0)", "url": page("pin", $0), "title": title("Pin", $0), "spaceId": "personal", "kind": "row",
         "folderId": "pins-\($0 % 5)"]
      },
      "history": (0..<1000).map {
        ["spaceId": "personal", "url": page("visit", $0), "title": title("Visit", $0), "lastVisit": $0 + 1, "visits": $0 % 9 + 1]
          as [String: Any]
      },
      "downloads": (0..<50).map {
        ["id": "file-\($0)", "url": page("file", $0), "filename": "file-\($0).zip", "state": "finished", "received": 1000,
         "total": 1000, "startedAt": $0, "path": "file:///Downloads/file-\($0).zip"] as [String: Any]
      },
      "favicons": Dictionary(uniqueKeysWithValues: (0..<500).map { ("mark\($0).example", "file:///icons/mark\($0).png") }),
      "bookmarks": ["personal": tree],
      "preferences": [
        "welcomed": true,
        "siteSettings": Dictionary(uniqueKeysWithValues: (0..<50).map {
          ("site\($0).example", ["textSize": 110, "reader": true, "desktopMode": false, "blockOff": ["ads"]] as [String: Any])
        }),
      ] as [String: Any],
    ]
    try JSONSerialization.data(withJSONObject: data).write(to: directory.appendingPathComponent("browser.json"))
    let app = AppModel(barTitle: "", isolatedDocuments: directory.path)
    XCTAssertEqual(app.allTabs.count, tabs)
    XCTAssertEqual(app.favicons.count, 500)
    try run(app)
  }

  private func progress(_ received: Int) -> Action {
    .download(
      update: DownloadEvent(
        id: "live", url: "https://files.example/live.zip", filename: "live.zip", state: received == 0 ? .started : .progress,
        received: Int64(received), total: 1_000_000, path: nil, error: nil, waiting: nil, private: false, profile: nil),
      now: 1)
  }

  /// Milliseconds of this thread's processor time, so waiting for a frame doesn't count.
  private func busy(_ work: () throws -> Void) rethrows -> Double {
    let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
    try work()
    return Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start) / 1e6
  }

  private func show<Content: View>(_ content: Content) throws -> (UIWindow, UIScrollView) {
    let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
    let window = UIWindow(windowScene: scene)
    window.rootViewController = UIHostingController(rootView: content)
    window.windowLevel = .alert
    window.isHidden = false
    settle(window, turns: 30)
    func find(_ view: UIView) -> UIScrollView? {
      if let scroll = view as? UIScrollView, scroll.contentSize.height > scroll.bounds.height * 2 { return scroll }
      return view.subviews.lazy.compactMap(find).first
    }
    return (window, try XCTUnwrap(find(window)))
  }

  private func settle(_ window: UIWindow, turns: Int) {
    for _ in 0..<turns {
      window.layoutIfNeeded()
      CATransaction.flush()
      RunLoop.main.run(until: Date().addingTimeInterval(0.002))
    }
  }

  /// The middle of `passes` passes of 60 frames, in milliseconds a frame.
  private func scrolled(_ window: UIWindow, _ scroll: UIScrollView, frames: Int = 60, passes: Int = 9) -> Double {
    let times = (0..<passes).map { _ in
      scroll.setContentOffset(CGPoint(x: 0, y: 400), animated: false)
      settle(window, turns: 20)
      return busy {
        for frame in 1...frames {
          scroll.setContentOffset(CGPoint(x: 0, y: 400 + CGFloat(frame) * 3), animated: false)
          settle(window, turns: 1)
        }
      } / Double(frames)
    }
    return times.sorted()[passes / 2]
  }

  /// Whatever changed, what the screens read is what the store holds.
  func testARefreshLeavesNothingStale() throws {
    try fixture { app in
      @MainActor func check(_ change: String) {
        let store = app.store
        let space = app.showingPrivate ? nil : app.activeSpaceId
        XCTAssertEqual(app.spaces, store.spaces(), change)
        XCTAssertEqual(app.activeSpaceId, store.activeSpaceId(), change)
        XCTAssertEqual(app.showingPrivate, store.showingPrivate(), change)
        XCTAssertEqual(app.tabs, store.sideTabs(), change)
        XCTAssertEqual(app.allTabs, store.tabs(), change)
        XCTAssertEqual(app.privateTabCount, Int(store.privateTabCount()), change)
        XCTAssertEqual(app.preferences, store.preferences(), change)
        XCTAssertEqual(app.downloads, store.downloads(), change)
        XCTAssertEqual(app.pins, space.map(store.pinnedSites) ?? [], change)
        XCTAssertEqual(app.pinTabs, space.map(store.pinTabs) ?? [:], change)
        XCTAssertEqual(app.pinBadges, space.map(store.pinBadges) ?? [:], change)
        XCTAssertEqual(app.folders, space.map(store.folders) ?? [], change)
        XCTAssertEqual(app.tabGroups, space.map(store.tabGroups) ?? [], change)
        XCTAssertEqual(app.tabPairs, space.map(store.tabPairs) ?? [], change)
        XCTAssertEqual(app.favicons, store.favicons(), change)
        XCTAssertEqual(app.revision, store.revision(), change)
      }
      check("opening")
      let changes: [(String, Action)] = [
        ("download", progress(0)),
        ("icon", .favicon(host: "fresh.example", uri: "file:///icons/fresh.png")),
        ("page", .updateTab(
          id: "tab-5",
          update: TabUpdate(url: app.pins[1].url, title: nil, favicon: nil, lastVisit: nil, snapshot: nil))),
        ("pin's page", .bindPin(id: app.pins[1].id, tabId: "tab-5")),
        ("title with a count", .updateTab(
          id: "tab-5", update: TabUpdate(url: nil, title: "(3) Inbox", favicon: nil, lastVisit: nil, snapshot: nil))),
        ("pair", .pairTabs(leftId: "tab-0", rightId: "tab-10")),
        ("other page of the pair", .activateTab(id: "tab-10", now: 9000)),
        ("other space", .selectSpace(id: "space-2", blankTab: nil)),
        ("name", .renameSpace(id: "space-2", name: "Work")),
        ("back", .selectSpace(id: "personal", blankTab: nil)),
        ("history cleared", .clearHistory(spaceId: nil)),
      ]
      for (name, action) in changes {
        XCTAssertTrue(app.dispatch(action), name)
        check(name)
      }
      XCTAssertTrue(app.showPrivate())
      check("Private")
      XCTAssertTrue(app.leavePrivate())
      check("out of Private")
    }
  }

  /// A download's progress publishes the downloads and the store's revision, and nothing else.
  func testADownloadPublishesOnlyDownloads() throws {
    try fixture { app in
      app.dispatch(progress(0))
      var (emissions, preferences) = (0, 0)
      let watches = [
        app.objectWillChange.sink { emissions += 1 }, app.$preferences.dropFirst().sink { _ in preferences += 1 },
      ]
      defer { watches.forEach { $0.cancel() } }
      app.dispatch(progress(5))
      XCTAssertEqual(emissions, 2)
      XCTAssertEqual(preferences, 0)
      XCTAssertEqual(app.downloads.first { $0.id == "live" }?.received, 5)
    }
  }

  func testKeptRowsAndReadingFollowTheirChanges() throws {
    try fixture(here: true) { app in
      let browser = BrowserModel(app: app, strings: Strings())
      XCTAssertEqual(browser.bookmarksShown.count, Self.folders)
      browser.library.folders["personal"] = ["folder-1"]
      XCTAssertEqual(browser.bookmarksShown.count, Self.folders + Self.marks)
      // Changed in the store alone, before the app has read it back.
      XCTAssertTrue(app.store.dispatch(action: .removeBookmark(spaceId: "personal", id: "mark-1-0")))
      XCTAssertEqual(browser.bookmarksShown.count, Self.folders + Self.marks - 1)

      XCTAssertTrue(browser.readingShares.percents.isEmpty)
      for n in 1...4 {
        let tab = app.tabs[n]
        XCTAssertTrue(app.reading.observe(
          space: tab.spaceId, tabId: tab.id, url: tab.url, privateTab: false,
          message: #"{"type":"reading","url":"\#(tab.url)","entry":"a","slot":0,"article":true,"fraction":0.5,"paragraph":3,"offset":0}"#))
      }
      let shares = browser.readingShares
      XCTAssertEqual(shares.percents.count, 4)
      let latest = app.tabs[1...4].sorted { $0.lastVisit > $1.lastVisit }.prefix(3)
      XCTAssertEqual(shares.unfinished.map(\.tab.id), latest.map(\.id))
      XCTAssertEqual(shares.unfinished.map(\.percent), [50, 50, 50])
      let read = latest[0]
      XCTAssertTrue(app.dispatch(.updateTab(
        id: read.id, update: TabUpdate(url: "https://elsewhere.example/", title: nil, favicon: nil, lastVisit: nil, snapshot: nil))))
      XCTAssertNil(browser.readingShares.percents[read.id])
    }
  }

  func testMeasureRefresh() throws {
    try fixture { app in
      app.dispatch(progress(0))
      var emissions = 0
      let watch = app.objectWillChange.sink { emissions += 1 }
      defer { watch.cancel() }
      @MainActor func measure(_ name: String, _ action: (Int) -> Action) {
        emissions = 0
        let ms = busy { for tick in 1...100 { XCTAssertTrue(app.dispatch(action(tick))) } }
        print("Refresh timing \(name): \(ms / 100) ms each, \(Double(emissions) / 100) emissions")
      }
      measure("download tick") { self.progress($0) }
      measure("icon arrival") { .favicon(host: "fresh\($0).example", uri: "file:///icons/fresh\($0).png") }
      measure("page visit") {
        .visit(spaceId: "personal", url: "https://new.example/\($0)", title: "New", favicon: nil, now: 5000 + Int64($0))
      }
      measure("tab title") {
        .updateTab(id: "tab-7", update: TabUpdate(url: nil, title: "Title \($0)", favicon: nil, lastVisit: nil, snapshot: nil))
      }
      var typing = 0.0
      let words = ["b", "bo", "book", "bookm", "visit 9"]
      for tick in 1...100 {
        app.dispatch(progress(1000 + tick))
        typing += busy { _ = app.store.suggestions(query: words[tick % 5], remote: [], currentUrl: nil, now: 2000, privately: false) }
      }
      print("Refresh timing keystroke during a download: \(typing / 100) ms each")
    }
  }

  func testMeasureScroll() throws {
    try fixture(here: true) { app in
      let strings = Strings()
      let browser = BrowserModel(app: app, strings: strings)
      for (n, tab) in app.tabs.enumerated() {
        let message = """
          {"type":"reading","url":"\(tab.url)","entry":"a","slot":0,"article":true,"fraction":\(Double(n % 90 + 1) / 100),"paragraph":3,"offset":0}
          """
        XCTAssertTrue(app.reading.observe(space: tab.spaceId, tabId: tab.id, url: tab.url, privateTab: false, message: message))
      }
      browser.library.folders["personal"] = Set((0..<Self.folders).map { "folder-\($0)" })
      do {
        let (window, scroll) = try show(
          LibraryBookmarks(browser: browser, library: browser.library).environmentObject(strings).environmentObject(app))
        print("Scroll timing bookmarks: \(scrolled(window, scroll)) ms a frame")
        window.isHidden = true
      }
      do {
        let (window, scroll) = try show(
          TabSwitcher(browser: browser, onSettings: {}).environmentObject(strings).environmentObject(app))
        print("Scroll timing tabs: \(scrolled(window, scroll)) ms a frame")
        window.isHidden = true
      }
    }
  }
}
