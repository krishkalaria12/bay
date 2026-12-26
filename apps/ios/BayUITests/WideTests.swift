import Network
import XCTest

/// What an iPad has over a phone: a keyboard's keys, and Settings with its pages beside the list of them.
@MainActor
final class WideTests: XCTestCase {
  private let app = XCUIApplication()

  override func setUp() async throws {
    try XCTSkipUnless(UIDevice.current.userInterfaceIdiom == .pad, "Phones show one screen at a time")
    continueAfterFailure = false
    app.launch()
    let skip = app.buttons["welcome-skip"]
    if skip.waitForExistence(timeout: 5) { skip.tap() }
    let field = app.textFields["address-input"]
    if field.waitForExistence(timeout: 3) { escape() }
    XCTAssertTrue(app.buttons["bar-search"].waitForExistence(timeout: 5))
  }

  // The iPadOS 27 simulator maps the symbols ␛ and ⇥ to hardware keys.
  // XCTest's .escape sends an unmapped ASCII control character.
  private func escape() {
    app.typeKey("\u{241B}", modifierFlags: [])
  }

  // XCTest attaches a keyboard on the first keystroke after focus changes. Until Bay
  // registers its shortcuts, iPadOS can take ⌘F and ⌘W. Right Arrow is inert here.
  private func connectKeyboard() {
    app.typeKey(.rightArrow, modifierFlags: [])
  }

  private func shows(_ id: String, _ message: String = "", line: UInt = #line) {
    XCTAssertTrue(app.descendants(matching: .any)[id].firstMatch.waitForExistence(timeout: 5), "\(id) \(message)", line: line)
  }

  private func leaves(_ id: String, _ message: String = "", line: UInt = #line) {
    XCTAssertTrue(app.descendants(matching: .any)[id].firstMatch.waitForNonExistence(timeout: 5), "\(id) \(message)", line: line)
  }

  func testNewTabStaysPrivate() {
    app.buttons["bar-tabs"].tap()
    shows("bar-private")
    app.buttons["bar-private"].tap()
    shows("tab-switcher-private")
    app.typeKey("t", modifierFlags: .command)
    shows("private-notice")
    connectKeyboard()
    app.typeKey("w", modifierFlags: .command)
    leaves("address-input")
    shows("tab-switcher-private")
    app.buttons["private-back"].tap()
    shows("tab-view-menu")
    escape()
    leaves("tab-switcher")
  }

  func testHistoryTakesFocusFromSearch() {
    app.typeKey("l", modifierFlags: .command)
    shows("address-input")
    app.typeKey("y", modifierFlags: .command)
    shows("history-screen")
    escape()
    leaves("library")
    leaves("address-input")
    shows("bar-search")
  }

  func testKeys() throws {
    let fixture = try PreviewFixture()
    defer { fixture.listener.cancel() }
    let ready = expectation(description: "loopback fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)

    // A new search reuses an empty tab. Give the previous tab a distinct page even on a fresh install.
    func openTab(_ path: String, showing element: XCUIElement) {
      app.typeKey("t", modifierFlags: .command)
      shows("search-card", "⌘T")
      app.textFields["address-input"].typeText("http://127.0.0.1:\(port.rawValue)/\(path)\n")
      XCTAssertTrue(element.waitForExistence(timeout: 15))
    }

    let previous = app.buttons["Fill draft"].firstMatch
    let last = app.links["Preview fixture"].firstMatch
    openTab("child", showing: previous)
    openTab("parent", showing: last)
    XCTAssertTrue(previous.waitForNonExistence(timeout: 5))

    connectKeyboard()
    app.typeKey("f", modifierFlags: .command)
    shows("find-bar", "⌘F")
    escape()
    leaves("find-bar", "Esc")
    for (key, flags, id) in [
      ("j", XCUIElement.KeyModifierFlags.command, "downloads-panel"), ("o", [.command, .shift], "bookmarks-screen"), ("y", .command, "history-screen"),
    ] {
      app.typeKey(key, modifierFlags: flags)
      shows(id, key)
      escape()
      leaves("library", "Esc after \(key)")
    }
    app.typeKey("\\", modifierFlags: [.command, .shift])
    shows("tab-switcher", "⇧⌘\\")
    escape()
    leaves("tab-switcher", "Esc")
    app.typeKey("l", modifierFlags: .command)
    shows("address-input", "⌘L")
    escape()
    leaves("address-input", "Esc")
    app.typeKey("\u{21E5}", modifierFlags: [.control, .shift])
    XCTAssertTrue(previous.waitForExistence(timeout: 5), "⌃⇧Tab")
    app.typeKey("9", modifierFlags: .command)
    XCTAssertTrue(last.waitForExistence(timeout: 5), "⌘9")
    app.typeKey("w", modifierFlags: .command)
    shows("toast-action", "⌘W")
    XCTAssertTrue(previous.waitForExistence(timeout: 5), "Closing the last tab returns to its predecessor")
  }

  /// From 720 points the pages stand beside the list, and the row of the one showing is marked.
  func testSettingsBesideItsPage() {
    app.buttons["bar-more"].tap()
    shows("page-settings")
    app.buttons["page-settings"].tap()
    shows("settings-index")
    shows("settings-screen-general", "beside the index before any page is chosen")
    XCTAssertTrue(app.buttons["settings-page-general"].isSelected)
    app.buttons["settings-page-privacy"].tap()
    shows("settings-screen-privacy")
    XCTAssertTrue(app.buttons["settings-page-privacy"].isHittable, "The index stays")
    escape()
    leaves("settings-screen", "Esc")
  }
}
