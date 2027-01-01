import Foundation
import WebKit
import XCTest

@testable import BayEngine

final class TabStateTests: XCTestCase {
  func testRapidSwitchesWriteOneSnapshotPerTabAndFlush() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: root) }
    let queue = DispatchQueue(label: "test.tab-states")
    let writes = expectation(description: "one file lookup per saved tab")
    writes.expectedFulfillmentCount = 5
    writes.assertForOverFulfill = true
    let store = BayEngineTabStates(queue: queue) {
      XCTAssertFalse(Thread.isMainThread)
      writes.fulfill()
      return root
    }

    queue.suspend()
    for i in 0..<20 { store.save(Data(repeating: UInt8(i), count: 1_048_576), key: "tab\(i % 5)", profile: "work") }
    queue.resume()
    store.flush()
    wait(for: [writes], timeout: 1)
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path).count, 5)

    let reader = BayEngineTabStates { root }
    let loaded = expectation(description: "latest snapshot for each tab")
    loaded.expectedFulfillmentCount = 5
    for i in 0..<5 {
      reader.load(key: "tab\(i)", profile: "work") { state in
        XCTAssertTrue(Thread.isMainThread)
        XCTAssertEqual(state as? Data, Data(repeating: UInt8(15 + i), count: 1_048_576))
        loaded.fulfill()
      }
    }
    wait(for: [loaded], timeout: 5)
  }

  func testReadsDiscardAndProfileChangesFenceSaves() {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: root) }
    let queue = DispatchQueue(label: "test.tab-states")
    let store = BayEngineTabStates(queue: queue) { root }
    let loaded = expectation(description: "reads observe their position in the queue")
    loaded.expectedFulfillmentCount = 4
    func check(_ profile: String, _ expected: String?) {
      store.load(key: "tab", profile: profile) { state in
        XCTAssertEqual(state as? String, expected)
        loaded.fulfill()
      }
    }
    queue.suspend()
    store.save("first", key: "tab", profile: "work")
    check("work", "first")
    store.save("second", key: "tab", profile: "work")
    store.discard(key: "tab")
    check("work", nil)
    store.save("third", key: "tab", profile: "work")
    check("home", nil)
    store.save("moved", key: "tab", profile: "home")
    check("home", "moved")
    queue.resume()
    wait(for: [loaded], timeout: 5)
  }

  @MainActor func testPruneKeepsRecentWritesAndClearDrainsPendingSaves() async throws {
    let manager = FileManager.default
    let root = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? manager.removeItem(at: root) }
    let store = BayEngineTabStates { root }
    let old = root.appendingPathComponent("old.state")
    store.save("old", key: "old", profile: "work")
    store.flush()
    try manager.setAttributes([.modificationDate: Date(timeIntervalSinceNow: -60)], ofItemAtPath: old.path)
    store.save("fresh", key: "fresh", profile: "home")
    store.prune(keeping: [])
    store.flush()
    XCTAssertEqual(try manager.contentsOfDirectory(atPath: root.path), ["fresh.state"])
    store.save("pending", key: "pending", profile: "home")
    try await store.clear()
    store.flush()
    XCTAssertFalse(manager.fileExists(atPath: root.path))
  }

  @MainActor func testWebKitStateRestoresUnlessSuperseded() async throws {
    let source = WKWebView()
    let page = LoadedPage()
    source.navigationDelegate = page
    source.loadHTMLString("<title>Saved</title>", baseURL: URL(string: "https://example.test/saved"))
    await fulfillment(of: [page.loaded], timeout: 10)
    withExtendedLifetime(page) {}
    let key = UUID().uuidString
    let store = BayEngineTabStates.shared
    defer { store.discard(key: key) }
    store.save(try XCTUnwrap(source.interactionState), key: key, profile: "personal")
    let waking = EngineView()
    waking.stateKey = key
    waking.loadInitial("https://example.test/fallback")
    let moved = EngineView()
    moved.stateKey = key
    moved.profile = "another-space"
    let stopped = EngineView()
    stopped.stateKey = key
    stopped.stop()
    let privateView = EngineView(isPrivate: true)
    privateView.stateKey = key
    privateView.saveState()
    let navigated = EngineView()
    navigated.stateKey = key
    try navigated.load("https://example.test/new")
    let read = expectation(description: "all earlier restores delivered")
    store.load(key: key, profile: "personal") { _ in read.fulfill() }
    await fulfillment(of: [read], timeout: 5)
    XCTAssertTrue(waking.restoredState)
    XCTAssertFalse(waking.startedLoading)
    XCTAssertFalse(moved.restoredState)
    XCTAssertFalse(stopped.restoredState)
    XCTAssertFalse(privateView.restoredState)
    XCTAssertFalse(navigated.restoredState)
  }
}

@MainActor
private final class LoadedPage: NSObject, WKNavigationDelegate {
  let loaded = XCTestExpectation(description: "loaded local document")
  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    loaded.fulfill()
  }
}
