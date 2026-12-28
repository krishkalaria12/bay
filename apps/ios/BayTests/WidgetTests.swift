import BayCore
import XCTest

@testable import Bay

@MainActor
final class WidgetTests: XCTestCase {
  func testEveryWidgetLanguageHasAllLabels() throws {
    let bundle = Bundle(for: WidgetTests.self)
    let keys = ["Device and Space", "Synced tabs", "Continue reading from another device.", "Search",
      "Search or enter address", "Voice", "Private", "Search Bay", "Search, speak or go private in Bay."]
    for language in ["en", "de", "es", "fr", "hi", "ja", "pt-BR"] {
      let url = try XCTUnwrap(bundle.resourceURL?.appendingPathComponent("\(language).lproj/Localizable.strings"))
      let labels = try XCTUnwrap(try PropertyListSerialization.propertyList(from: Data(contentsOf: url), format: nil) as? [String: String])
      for key in keys {
        XCTAssertFalse(labels[key, default: ""].isEmpty, "\(language): \(key)")
      }
    }
  }

  func testWidgetEntitlementMatchesOnlyItsOwnBuild() {
    let ids = ["", ".native", ".native.lab"].map { "in.krishkalaria.bay.mobile" + $0 }
    var groups = Set<String>()
    for id in ids {
      let expected = "group.\(id).widgets"
      XCTAssertEqual(TabSnapshot.groupIdentifier(for: id), expected)
      XCTAssertEqual(TabSnapshot.groupIdentifier(for: id + ".widgets"), expected)
      groups.insert(expected)
    }
    XCTAssertEqual(groups.count, ids.count)
  }

  func testConfiguredSourceDoesNotFollowAnotherDevice() throws {
    let row = TabSnapshot.Row(id: "opaque", title: "Chapter", detail: "62%")
    let group = TabSnapshot.Group(id: "pinned", label: "Desk", seen: Date(), rows: [row])
    let snapshot = TabSnapshot(groups: [group], off: "off", empty: "empty", unavailable: "unavailable")
    let data = try JSONEncoder().encode(snapshot)
    XCTAssertEqual(try JSONDecoder().decode(TabSnapshot.self, from: data), snapshot)
    XCTAssertNil(snapshot.group("removed"))
    XCTAssertEqual(snapshot.group("pinned"), group)
    XCTAssertEqual(snapshot.group(nil), group)
    XCTAssertNil(TabSnapshot(groups: nil, off: "off", empty: "empty", unavailable: "unavailable").group("pinned"))
  }

  func testTimelineCarriesOnlyThePinnedGroupAndHasSeparateFallbackActions() {
    let row = TabSnapshot.Row(id: "page", title: "Chapter", detail: "62%")
    let pinned = TabSnapshot.Group(id: "pinned", label: "Home", seen: Date(), rows: [row])
    let other = TabSnapshot.Group(id: "other", label: "Work", seen: Date(), rows: [])
    let snapshot = TabSnapshot(groups: [other, pinned], off: "off", empty: "empty", unavailable: "unavailable")
    XCTAssertEqual(snapshot.display("pinned"), .tabs(pinned))
    XCTAssertEqual(snapshot.display("other"), .action(title: "empty", path: "refresh"))
    XCTAssertEqual(snapshot.display("removed"), .action(title: "unavailable", path: "devices"))
    let signedOut = TabSnapshot(groups: nil, off: "off", empty: "empty", unavailable: "unavailable")
    XCTAssertEqual(signedOut.display("pinned"), .action(title: "off", path: "enable"))
  }

  func testLookupWaitsForLaunchAndWelcomeAndIsConsumedOnlyOnce() {
    let inbox = LookupInbox()
    var received: [String] = []
    let phrase = String(repeating: "日 ", count: 4_096)
    inbox.arrive(phrase)
    XCTAssertTrue(inbox.waiting)
    inbox.receiver = { received.append($0) }
    XCTAssertFalse(inbox.waiting)
    inbox.receiver = nil
    inbox.receiver = { received.append($0) }
    XCTAssertEqual(received, [phrase])
    inbox.arrive(nil)
    XCTAssertEqual(received, [phrase, ""])
  }

  func testLookupNeverReplacesPrivateInputOrNavigates() {
    let url = "https://example.test/?a=b"
    XCTAssertEqual(LookupDelivery.decide(url, privateShowing: true, protectedData: false), .preservePrivate)
    XCTAssertEqual(LookupDelivery.decide(url, privateShowing: true, protectedData: true), .preservePrivate)
    XCTAssertEqual(LookupDelivery.decide(url, privateShowing: false, protectedData: false), .blocked)
    XCTAssertEqual(LookupDelivery.decide(url, privateShowing: false, protectedData: true), .draft(url))
    XCTAssertEqual(LookupDelivery.decide(" \n ", privateShowing: false, protectedData: true), .draft(""))
    let session = SearchSession(inNewTab: true, privately: false, origin: .start, draft: url, fromShortcut: true)
    XCTAssertEqual(SearchWords(session).text, url)
    XCTAssertTrue(SearchWords(session).suppressed)
  }

  private func transfer(_ state: DownloadState, privately: Bool = false) -> DownloadItem {
    DownloadItem(
      id: "1", url: "https://example.test/", filename: "secret", state: state, received: 128, total: 0,
      path: nil, error: nil, waiting: nil, startedAt: 10, profile: nil, private: privately)
  }

  func testSmallAndPrivateDownloadsNeverStartAnActivityAndUpdatesArePaced() {
    XCTAssertFalse(DownloadPace.eligible(transfer(.finished), now: 11))
    XCTAssertFalse(DownloadPace.eligible(transfer(.downloading), now: 100))
    XCTAssertTrue(DownloadPace.eligible(transfer(.downloading), now: 4_000))
    XCTAssertFalse(DownloadPace.eligible(transfer(.downloading, privately: true), now: 40_000))
    var large = transfer(.downloading)
    large.total = 10_000_000
    XCTAssertTrue(DownloadPace.eligible(large, now: 10))
    large.private = true
    XCTAssertFalse(DownloadPace.eligible(large, now: 10))
    XCTAssertFalse(DownloadPace.due(last: 1_000, now: 5_999))
    XCTAssertTrue(DownloadPace.due(last: 1_000, now: 6_000))
    XCTAssertEqual(DownloadPace.start(active: true, authorized: false), .unavailable)
    XCTAssertEqual(DownloadPace.start(active: false, authorized: true), .wait)
    XCTAssertEqual(DownloadPace.start(active: true, authorized: true), .request)
  }

  func testUnknownTotalAndTerminalStatesAfterRelaunch() throws {
    guard #available(iOS 16.2, *) else { throw XCTSkip("ActivityKit") }
    let state = DownloadAttributes.ContentState(phase: .active, received: 128, total: 0)
    XCTAssertNil(state.fraction)
    XCTAssertFalse(state.bytes.isEmpty)
    XCTAssertEqual(DownloadAttributes.ContentState(phase: .active, received: 128, total: 256).fraction, 0.5)
    XCTAssertEqual(DownloadPace.terminal(nil).phase, .interrupted)
    XCTAssertEqual(DownloadPace.terminal(transfer(.failed)).phase, .interrupted)
    XCTAssertEqual(DownloadPace.terminal(transfer(.cancelled)).phase, .interrupted)
    let completed = DownloadPace.terminal(transfer(.finished))
    XCTAssertEqual(completed.phase, .completed)
    let payload = String(decoding: try JSONEncoder().encode(completed), as: UTF8.self)
    XCTAssertFalse(payload.contains("secret"))
    XCTAssertFalse(payload.contains("example.test"))
  }
}
