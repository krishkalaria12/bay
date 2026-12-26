#if BAY_LAB
import Network
import XCTest

/// The lab app has its own sandbox. Fixture requests and deliberate renderer
/// failures stay out of the regular Debug and Release products.
@MainActor
final class TabLifecycleTests: XCTestCase {
  private let app = XCUIApplication()

  private func launch(_ body: String, arguments: [String] = []) throws -> PreviewFixture {
    let fixture = try PreviewFixture(customPage: """
      <meta name="viewport" content="width=device-width"><body style="font-size:24px">
      <h1>Local fixture</h1>\(body)
      """)
    let ready = expectation(description: "loopback fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)
    app.launchArguments = [
      "-AppleLanguages", "(en)", "-bayMotion", "yes", "-bayOrigin", "http://127.0.0.1:\(port.rawValue)",
    ] + arguments
    app.launch()
    return fixture
  }

  private func button(_ id: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
    let item = app.buttons[id]
    XCTAssertTrue(item.waitForExistence(timeout: 10), "Missing \(id)", file: file, line: line)
    return item
  }

  func testOutlineNavigatesRepeatedNestedHeadings() throws {
    let fixture = try launch("""
      <h2>Topic</h2><p style="height:160vh">Before</p>
      <h3>Topic</h3><button>Reached nested topic</button><p style="height:120vh">After</p>
      """)
    defer { fixture.listener.cancel() }
    let target = app.buttons["Reached nested topic"]
    XCTAssertTrue(target.waitForExistence(timeout: 12))
    XCTAssertFalse(target.isHittable)
    button("bar-more").tap()
    button("page-more-tools").tap()
    button("page-outline").tap()
    let nested = button("outline-2")
    XCTAssertEqual(nested.label, "Topic (2)")
    nested.tap()
    let reached = expectation(for: NSPredicate(format: "hittable == true"), evaluatedWith: target)
    wait(for: [reached], timeout: 8)
  }

  func testTabletPairDragFocusAndUndo() throws {
    let fixture = try launch("""
      <button onclick="this.textContent = 'Edited ' + location.pathname">Edit</button>
      <script>document.querySelector('button').textContent += ' ' + location.pathname</script>
      """)
    defer { fixture.listener.cancel() }
    try XCTSkipUnless(app.frame.width >= 640 && app.frame.height >= 600, "Requires an expanded iPad window")
    button("bar-tabs").tap()
    let card = button("tab-card-13")
    let start = card.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    let edge = app.coordinate(withNormalizedOffset: CGVector(dx: 0.025, dy: 0.5))
    start.press(forDuration: 0.7, thenDragTo: edge, withVelocity: .slow, thenHoldForDuration: 0.2)
    let right = button("tab-pair-focus-bay-15")
    XCTAssertTrue(right.isSelected)
    let handle = app.descendants(matching: .any)["tab-pair-resize"]
    XCTAssertTrue(handle.waitForExistence(timeout: 5))
    let before = handle.frame.midX
    let grip = handle.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    grip.press(forDuration: 0.2, thenDragTo: grip.withOffset(CGVector(dx: -48, dy: 0)))
    XCTAssertLessThan(handle.frame.midX, before)
    button("Edit /14").tap()
    XCTAssertTrue(button("tab-pair-focus-bay-14").isSelected)
    button("Edit /15").tap()
    XCTAssertTrue(right.isSelected)
    button("tab-pair-close-bay-15").tap()
    XCTAssertTrue(right.waitForNonExistence(timeout: 4))
    XCTAssertTrue(button("Edited /14").exists)
    button("toast-action").tap()
    XCTAssertTrue(right.waitForExistence(timeout: 5))
    XCTAssertTrue(right.isSelected)
    XCTAssertLessThan(handle.frame.midX, before)
    XCTAssertTrue(button("Edited /14").exists)
  }

  func testSerializedPressureCaptures() throws {
    for mode in ["burst", "serial"] {
      let fixture = try launch("<p>Snapshot fixture</p>", arguments: ["-bayMode", "minimal", "-bayCapture", mode])
      defer { fixture.listener.cancel() }
      let result = app.staticTexts["lab-result"]
      guard result.waitForExistence(timeout: 45) else { return XCTFail("Timed out waiting for \(mode)") }
      print("Bay capture \(mode) \(result.label)")
      XCTAssertTrue(result.label.hasPrefix("ok "), result.label)
      app.terminate()
    }
  }

  func testWakeProtectAndSleep() throws {
    let fixture = try launch("<p>Ready</p>")
    defer { fixture.listener.cancel() }
    button("bar-tabs").tap()
    button("tab-card-13").press(forDuration: 0.8)
    let more = button("tab-sheet-more")
    more.tap()
    button("tab-life-wake").tap()
    more.tap()
    XCTAssertTrue(button("tab-life-sleep").isEnabled)
    button("tab-life-keep").tap()
    XCTAssertEqual(app.staticTexts["tab-life-status"].label, "Kept awake")
    more.tap()
    XCTAssertTrue(button("tab-life-keep").exists)
    XCTAssertFalse(app.buttons["tab-life-sleep"].exists)
    button("tab-life-keep").tap()
    more.tap()
    button("tab-life-sleep").tap()
    more.tap()
    XCTAssertTrue(button("tab-life-wake").isEnabled)
  }

  func testDraftSurvivesCriticalPressure() throws {
    let fixture = try launch("""
      <button onclick="const f = document.querySelector('input'); f.value = 'draft'; f.dispatchEvent(new Event('input', { bubbles: true })); this.textContent='Edited'">Edit</button>
      <input>
      """, arguments: ["-bayCriticalPressure", "yes"])
    defer { fixture.listener.cancel() }
    button("Edit").tap()
    XCTAssertTrue(button("Edited").exists)
    button("bar-tabs").tap()
    button("tab-card-13").tap()
    XCTAssertTrue(button("Edit").exists)
    button("bar-tabs").tap()
    button("tab-card-14").press(forDuration: 0.8)
    XCTAssertTrue(app.staticTexts["tab-life-status"].waitForExistence(timeout: 5))
    XCTAssertEqual(app.staticTexts["tab-life-status"].label, "Unsaved changes")
    button("tab-sheet-more").tap()
    XCTAssertTrue(button("tab-life-keep").exists)
    XCTAssertFalse(app.buttons["tab-life-sleep"].exists)
  }

  func testFormLossRequiresExplicitReload() throws {
    let fixture = try launch("""
      <form action="/submitted" method="post"><button>Save entry</button></form>
      """, arguments: ["-bayRendererLosses", "1", "-bayLossAfterSubmit", "yes"])
    defer { fixture.listener.cancel() }
    button("Save entry").tap()
    // One loss on a safe page would recover silently. POST must stop first.
    XCTAssertTrue(button("renderer-reload").exists)
  }

  func testRendererStopsAndAllowsExplicitReload() throws {
    let fixture = try launch("<p>Ready</p>", arguments: ["-bayRendererLosses", "3"])
    defer { fixture.listener.cancel() }
    let reload = button("renderer-reload")
    reload.tap()
    XCTAssertTrue(reload.waitForNonExistence(timeout: 5))
    XCTAssertTrue(app.staticTexts["Local fixture"].waitForExistence(timeout: 10))
  }
}
#endif
