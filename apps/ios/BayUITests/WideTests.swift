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
    if field.waitForExistence(timeout: 3) { app.typeKey(.escape, modifierFlags: []) }
    XCTAssertTrue(app.buttons["bar-search"].waitForExistence(timeout: 5))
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
    app.typeKey("w", modifierFlags: .command)
    leaves("address-input")
    shows("tab-switcher-private")
    app.buttons["private-back"].tap()
    shows("tab-view-menu")
    app.typeKey(.escape, modifierFlags: [])
    leaves("tab-switcher")
  }

  func testHistoryTakesFocusFromSearch() {
    app.typeKey("l", modifierFlags: .command)
    shows("address-input")
    app.typeKey("y", modifierFlags: .command)
    shows("history-screen")
    app.typeKey(.escape, modifierFlags: [])
    leaves("library")
    leaves("address-input")
    shows("bar-search")
  }

  func testKeys() {
    app.typeKey("t", modifierFlags: .command)
    shows("search-card", "⌘T")
    app.typeText("https://example.com\n")
    // Loaded: a page arriving closes Find.
    XCTAssertTrue(app.links["Learn more"].waitForExistence(timeout: 20))
    sleep(4)
    app.typeKey("f", modifierFlags: .command)
    shows("find-bar", "⌘F")
    app.typeKey(.escape, modifierFlags: [])
    leaves("find-bar", "Esc")
    for (key, flags, id) in [
      ("j", XCUIElement.KeyModifierFlags.command, "downloads-panel"), ("o", [.command, .shift], "bookmarks-screen"), ("y", .command, "history-screen"),
    ] {
      app.typeKey(key, modifierFlags: flags)
      shows(id, key)
      app.typeKey(.escape, modifierFlags: [])
      leaves("library", "Esc after \(key)")
    }
    app.typeKey("\\", modifierFlags: [.command, .shift])
    shows("tab-switcher", "⇧⌘\\")
    app.typeKey(.escape, modifierFlags: [])
    leaves("tab-switcher", "Esc")
    app.typeKey("l", modifierFlags: .command)
    shows("address-input", "⌘L")
    app.typeKey(.escape, modifierFlags: [])
    leaves("address-input", "Esc")
    // One tab on, one back, and to the first by its place.
    let address = app.buttons["bar-search"]
    XCTAssertTrue(address.label.contains("example.com"))
    app.typeKey(.tab, modifierFlags: [.control, .shift])
    wait(for: [expectation(for: NSPredicate(format: "NOT label CONTAINS 'example.com'"), evaluatedWith: address)], timeout: 5)
    app.typeKey("9", modifierFlags: .command)
    wait(for: [expectation(for: NSPredicate(format: "label CONTAINS 'example.com'"), evaluatedWith: address)], timeout: 5)
    app.typeKey("w", modifierFlags: .command)
    shows("toast-action", "⌘W")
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
    app.typeKey(.escape, modifierFlags: [])
    leaves("settings-screen", "Esc")
  }
}
