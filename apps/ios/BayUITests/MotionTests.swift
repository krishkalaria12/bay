#if BAY_LAB
import Network
import XCTest

@MainActor
final class MotionTests: XCTestCase {
  private let app = XCUIApplication()

  private func signal(_ action: String) {
    let name = "in.krishkalaria.bay.lab.motion." + action
    let ready = XCTDarwinNotificationExpectation(notificationName: name + ".ready")
    CFNotificationCenterPostNotification(
      CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(name as CFString), nil, nil, true)
    wait(for: [ready], timeout: 5)
  }

  private func launchFixture() throws -> PreviewFixture {
    let file = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fixture", withExtension: "html"))
    let fixture = try PreviewFixture(customPage: String(contentsOf: file, encoding: .utf8))
    let ready = expectation(description: "local fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)
    app.launchArguments = ["-bayMotion", "yes", "-bayOrigin", "http://127.0.0.1:\(port.rawValue)", "-AppleLanguages", "(en)"]
    app.launch()
    return fixture
  }

  func testLastRowMotion() throws {
    let fixture = try launchFixture()
    defer {
      app.terminate()
      fixture.listener.cancel()
    }
    let tabs = app.buttons["bar-tabs"]
    let card = app.buttons["tab-card-14"]
    let undo = app.buttons["toast-action"]
    XCTAssertTrue(tabs.waitForExistence(timeout: 12))
    tabs.tap()
    XCTAssertTrue(card.waitForExistence(timeout: 5))
    XCTAssertTrue(card.isHittable)

    signal("close")
    let from = card.coordinate(withNormalizedOffset: CGVector(dx: 0.15, dy: 0.4))
    let to = card.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.4))
    from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0)
    XCTAssertTrue(undo.waitForExistence(timeout: 5))
    XCTAssertTrue(card.waitForNonExistence(timeout: 5))
    signal("finish")

    signal("undo")
    undo.tap()
    XCTAssertTrue(card.waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["tab-close-14"].isHittable)
    signal("finish")

    // The probe leaves the grid after the first partially transparent frame.
    signal("interrupt")
    app.buttons["tab-close-14"].tap()
    XCTAssertTrue(tabs.waitForExistence(timeout: 5))
    signal("finish")
    tabs.tap()
    XCTAssertTrue(app.buttons["tab-card-13"].waitForExistence(timeout: 5))
    XCTAssertFalse(card.exists)
  }

  func testSingleSuggestion() throws {
    let fixture = try launchFixture()
    defer {
      app.terminate()
      fixture.listener.cancel()
    }
    let search = app.buttons["bar-search"]
    XCTAssertTrue(search.waitForExistence(timeout: 12))
    search.tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    // One known, local result. The real tap must select this exact tab.
    field.typeText("@tabs Entry 13")
    let row = app.buttons["suggestion-0"]
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-1"].exists)
    let keys = app.keyboards.firstMatch
    XCTAssertTrue(keys.frame.intersects(app.frame), "Enable the simulator software keyboard")
    signal("sheet")
    XCTAssertLessThan(row.frame.maxY, keys.frame.minY)
    signal("finish")
    row.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
    let tabs = app.buttons["bar-tabs"]
    XCTAssertTrue(tabs.waitForExistence(timeout: 5))
    tabs.tap()
    let selected = app.buttons["tab-card-12"]
    XCTAssertTrue(selected.waitForExistence(timeout: 5))
    XCTAssertTrue(selected.isSelected)
  }
}
#endif
