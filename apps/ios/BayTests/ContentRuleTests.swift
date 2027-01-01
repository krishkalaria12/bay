import Foundation
import WebKit
import XCTest

@testable import BayEngine

final class ContentRuleTests: XCTestCase {
  private func split(_ json: String, limit: Int = 50_000) -> ContentRuleChunks? {
    Data(json.utf8).withUnsafeBytes { ContentRuleChunks($0, limit: limit) }
  }

  func testChunksPreserveNestedObjectsAndEscapes() throws {
    let first = #"{"a":[{"v":"a\"},{\"b"},[1,2]],"path":"c:\\","tag":"雨🌧️"}"#
    let second = #"{"filter":"[},]{1,2}","nested":{"k":"\u00e9"}}"#
    let rules = try XCTUnwrap(split(" \n[ \(first), \(second) ,\t\(first) ]\r", limit: 2))
    XCTAssertEqual(rules.count, 3)
    XCTAssertEqual(rules.lists, ["[\(first), \(second)]", "[\(first)]"])
    for list in rules.lists { XCTAssertNoThrow(try JSONSerialization.jsonObject(with: Data(list.utf8))) }
  }

  func testLargeListsSplitAtFiftyThousandRules() throws {
    let rule = #"{"action":{"type":"block"},"trigger":{"url-filter":"ads"}}"#
    let full = Array(repeating: rule, count: 50_000).joined(separator: ",")
    let exact = try XCTUnwrap(split("[\(full)]"))
    XCTAssertEqual(exact.lists, ["[\(full)]"])
    let more = try XCTUnwrap(split("[\(full),\(full),\(rule)]"))
    XCTAssertEqual(more.count, 100_001)
    XCTAssertEqual(more.lists, ["[\(full)]", "[\(full)]", "[\(rule)]"])
  }

  func testEmptyAndIncompleteLists() {
    XCTAssertEqual(split(" [ ] ")?.lists, [])
    for invalid in ["", "{}", "[", "[{}", "[{},]", "[{}{}]", "[{},,{}]", "[{}]x", #"[{"x":"}]"#] {
      XCTAssertNil(split(invalid), invalid)
    }
    XCTAssertNil(split("[{}]", limit: 0))
  }

  @MainActor func testWebKitAcceptsSeparateLists() async throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let store = try XCTUnwrap(WKContentRuleListStore(url: root))
    let first = #"{"trigger":{"url-filter":"ads","resource-type":["image","script"]},"action":{"type":"block"}}"#
    let second = #"{"trigger":{"url-filter":".*"},"action":{"type":"css-display-none","selector":".ads,.banner"}}"#
    let rules = try XCTUnwrap(split("[\(first),\(second)]", limit: 1))
    XCTAssertEqual(rules.lists.count, 2)
    for (index, chunk) in rules.lists.enumerated() {
      let compiled = try await store.compileContentRuleList(forIdentifier: "list-\(index)", encodedContentRuleList: chunk)
      XCTAssertEqual(compiled?.identifier, "list-\(index)")
    }
  }

  func testChangesToGroupsAndScriptletsAreIndependent() {
    var applied = AppliedPageContent()
    XCTAssertTrue(applied.updateRules(["ads-0", "cookies-0"]))
    XCTAssertTrue(applied.updateScriptlets(nil))
    for _ in 0..<100 {
      XCTAssertFalse(applied.updateRules(["ads-0", "cookies-0"]))
      XCTAssertFalse(applied.updateScriptlets(nil))
    }
    XCTAssertTrue(applied.updateRules(["cookies-0"]))
    XCTAssertTrue(applied.updateScriptlets("log('é')"))
    XCTAssertFalse(applied.updateScriptlets("log('é')"))
    XCTAssertTrue(applied.updateScriptlets("log('e\u{301}')"))
    XCTAssertTrue(applied.updateRules([]))
    XCTAssertTrue(applied.updateScriptlets(nil))
    XCTAssertFalse(applied.updateRules([]))
  }

  @MainActor func testReplacementControllerReceivesStaticScriptsAgain() throws {
    let view = EngineView()
    let url = try XCTUnwrap(URL(string: "https://example.test"))
    view.applyScriptlets(for: url)
    let original = view.webView.configuration.userContentController
    let count = original.userScripts.count
    XCTAssertGreaterThan(count, 0)
    original.addUserScript(WKUserScript(source: "void 0", injectionTime: .atDocumentEnd, forMainFrameOnly: true))
    view.applyScriptlets(for: url)
    XCTAssertEqual(original.userScripts.count, count + 1)
    view.replaceWebView()
    view.applyScriptlets(for: url)
    XCTAssertEqual(view.webView.configuration.userContentController.userScripts.count, count)
  }
}
