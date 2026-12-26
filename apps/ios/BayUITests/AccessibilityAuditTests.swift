import Network
import XCTest

/// Runs Xcode's accessibility audit over Bay's main screens: the start page, the search card, the page menu, the tab
/// switcher and Settings. Each test reaches its screen from a fresh launch, past the welcome when it shows.
@MainActor
final class AccessibilityAuditTests: XCTestCase {
  private let app = XCUIApplication()

  private var startScreen: XCUIElement { app.descendants(matching: .any)["start-page"] }

  func testStartPage() throws {
    try startPage()
    try audit("start page")
  }

  /// Customize leaves the start page in sight over it, and its switches change it there.
  func testCustomizeTheStartPage() throws {
    try startPage()
    let customize = app.buttons["start-customize"]
    XCTAssertTrue(customize.waitForExistence(timeout: 5))
    customize.tap()
    let essentials = app.switches["start-show-essentials"]
    XCTAssertTrue(essentials.waitForExistence(timeout: 5))
    XCTAssertGreaterThan(essentials.frame.minY, app.frame.height * 0.5)
    try audit("customize")
    let add = app.buttons["start-add"]
    XCTAssertTrue(add.exists)
    essentials.tap()
    XCTAssertTrue(add.waitForNonExistence(timeout: 3))
    essentials.tap()
    XCTAssertTrue(add.waitForExistence(timeout: 3))
  }

  func testAddToTheStartPageAndTakeItOff() throws {
    try startPage()
    app.buttons["start-add"].tap()
    let field = app.textFields["start-add-field"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    try audit("add to the start page")
    field.tap()
    let host = "added-\(Int.random(in: 1000...9999)).example.com"
    field.typeText(host)
    XCTAssertTrue(app.buttons["start-add-address"].waitForExistence(timeout: 3))
    app.buttons["start-add-address"].tap()
    let tile = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'start-pin-' AND label CONTAINS %@", host)).firstMatch
    XCTAssertTrue(tile.waitForExistence(timeout: 5))
    app.buttons["toast-action"].tap()
    XCTAssertTrue(tile.waitForNonExistence(timeout: 5))
  }

  /// The four parts of the Library, each from its button at the foot; a row held is picked, and removing one can be undone.
  func testLibrary() throws {
    try openPage()
    app.buttons["bar-more"].tap()
    let history = app.buttons["page-history"]
    XCTAssertTrue(history.waitForExistence(timeout: 5))
    history.tap()
    let row = app.buttons["history-open-https://example.com/"].firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    try audit(dimmed: true, "library history")
    row.press(forDuration: 0.8)
    XCTAssertTrue(app.staticTexts["library-selected"].waitForExistence(timeout: 3))
    try audit(dimmed: true, "library selecting")
    app.buttons["library-select-remove"].tap()
    XCTAssertTrue(row.waitForNonExistence(timeout: 5))
    app.buttons["toast-action"].tap()
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    for (part, list) in [("downloads", "downloads-panel"), ("archive", "archive-screen"), ("bookmarks", "bookmarks-screen")] {
      app.buttons["library-\(part)"].tap()
      XCTAssertTrue(app.descendants(matching: .any)[list].waitForExistence(timeout: 5))
      XCTAssertTrue(app.buttons["library-\(part)"].isSelected)
      try audit(dimmed: true, "library \(part)")
    }
    // Dragging it right puts it away.
    let panel = app.descendants(matching: .any)["library"]
    panel.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.4))
      .press(forDuration: 0.05, thenDragTo: panel.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.42)), withVelocity: .fast, thenHoldForDuration: 0)
    XCTAssertTrue(panel.waitForNonExistence(timeout: 5))
  }

  func testSearchCard() throws {
    try startPage()
    app.buttons["bar-search"].tap()
    XCTAssertTrue(app.textFields["address-input"].waitForExistence(timeout: 5))
    try audit("search card")
  }

  func testTheFieldStaysPutWhileResultsStackOverIt() throws {
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    let resting = field.frame.midY
    // GitHub has no remote suggestions, so the only result is the search action.
    field.typeText("gh ")
    XCTAssertTrue(app.buttons["scope-chip"].waitForExistence(timeout: 5))
    XCTAssertEqual(field.frame.midY, resting, accuracy: 0.5)
    field.typeText("baylayoutfixture")
    let row = app.buttons["suggestion-0"]
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-1"].exists)
    XCTAssertTrue(row.isHittable)
    XCTAssertEqual(field.frame.midY, resting, accuracy: 0.5)
    // The best match stands right over the field: 8 pt between them, and the field's 48 pt around its words.
    XCTAssertEqual(field.frame.midY - row.frame.maxY, 24 + 8, accuracy: 2)
  }

  func testAddressCommandsAndWebQueries() throws {
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["search-site-copy"].exists)
    let webQuery = "downloads nearby"
    field.typeText(webQuery)
    XCTAssertTrue(app.buttons["suggestion-0"].waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["search-command-downloads"].exists)
    // Keep typing through asynchronous suggestion changes. The address test covers the clear button.
    field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: webQuery.count) + ">downloads")
    let download = app.buttons["search-command-downloads"]
    XCTAssertTrue(download.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-0"].exists)
    download.tap()
    XCTAssertTrue(app.descendants(matching: .any)["downloads-panel"].waitForExistence(timeout: 5))
  }

  func testOpenTabMatchSeparately() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try startPage()
    let marker = UUID().uuidString.lowercased()
    let field = app.textFields["address-input"]
    app.buttons["bar-search"].tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("https://example.com/?\(marker)\n")
    let search = app.buttons["bar-search"]
    XCTAssertTrue(search.waitForExistence(timeout: 10))
    search.tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("@tabs \(marker)")
    let first = app.buttons["suggestion-0"]
    XCTAssertTrue(first.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-1"].exists)
    first.press(forDuration: 0.7)
    let open = app.buttons["Open in new tab"]
    XCTAssertTrue(open.waitForExistence(timeout: 5))
    open.tap()
    XCTAssertTrue(search.waitForExistence(timeout: 10))
    search.tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("@tabs \(marker)")
    XCTAssertTrue(app.buttons["suggestion-1"].waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-2"].exists)
  }

  func testSiteLinkRoute() throws {
    try openPage()
    func tap(_ id: String) throws {
      let button = app.buttons[id]
      guard button.waitForExistence(timeout: 8) else { XCTFail("Missing " + id); return }
      for _ in 0..<6 where !button.isHittable { app.swipeUp() }
      button.tap()
    }
    try tap("bar-more")
    try tap("page-site-settings")
    try tap("site-routes")
    try tap("route-space-personal")
    try tap("site-routes")
    let remove = app.buttons["route-remove-example.com"]
    XCTAssertTrue(remove.waitForExistence(timeout: 5))
    remove.tap()
    XCTAssertTrue(remove.waitForNonExistence(timeout: 5))
    XCTAssertTrue(app.buttons["route-current"].exists)
  }

  func testAnUntouchedAddressOffersItsPage() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try openPage()
    let address = app.buttons["bar-search"]
    address.tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertTrue((field.value as? String)?.contains("example.com") == true, "The address opens filled in")
    let copy = app.buttons["search-site-copy"]
    XCTAssertTrue(copy.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["bar-new-tab"].isHittable, "The bar is out of reach under search")
    XCTAssertTrue(app.buttons["search-site-share"].isHittable)
    copy.tap()
    // Read the transient confirmation immediately, before XCTest's first one-second predicate poll.
    if !copy.label.contains("Copied") {
      let copied = NSPredicate(format: "label CONTAINS 'Copied'")
      wait(for: [expectation(for: copied, evaluatedWith: copy)], timeout: 2)
    }
    app.buttons["clear-address"].tap()
    XCTAssertTrue(copy.waitForNonExistence(timeout: 5))
    field.typeText(">reader")
    XCTAssertTrue(app.buttons["search-command-reader"].waitForExistence(timeout: 5))
    // Words typed over an address don't wait: it opens with the page's own again.
    app.buttons["search-dismiss"].tap()
    XCTAssertTrue(address.waitForExistence(timeout: 5))
    address.tap()
    XCTAssertTrue(copy.waitForExistence(timeout: 5))
    XCTAssertTrue((field.value as? String)?.contains("example.com") == true)
  }

  func testWordsForANewTabWaitForTheNextSearch() throws {
    try openPage()
    let (add, field) = (app.buttons["bar-new-tab"], app.textFields["address-input"])
    add.tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("evening ferry")
    app.buttons["search-dismiss"].tap()
    XCTAssertTrue(add.waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["bar-more"].isHittable, "The page is still there, with no empty tab")
    add.tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertEqual(field.value as? String, "evening ferry")
    app.buttons["clear-address"].tap()
    app.buttons["search-dismiss"].tap()
  }

  /// The whole menu is in sight at once, on the bar's own row: the address doesn't move, and × is where ••• was.
  func testPageMenu() throws {
    try openPage()
    let pill = app.buttons["bar-search"].frame
    let more = app.buttons["bar-more"].frame
    app.buttons["bar-more"].tap()
    let address = app.buttons["page-menu-url"]
    XCTAssertTrue(address.waitForExistence(timeout: 5))
    sleep(1)
    XCTAssertEqual(address.frame.minX, pill.minX, accuracy: 1)
    XCTAssertEqual(address.frame.midY, pill.midY, accuracy: 1)
    let close = app.buttons["page-menu-close"]
    XCTAssertEqual(close.frame.midX, more.midX, accuracy: 1)
    for id in ["page-bookmarks", "page-history", "page-downloads", "page-settings", "page-reader", "page-translate", "page-zoom-in", "page-site-settings",
               "page-more-tools", "page-share", "page-bookmark", "page-find", "page-desktop", "page-reload"] {
      XCTAssertTrue(app.buttons[id].isHittable, "\(id) needs scrolling")
    }
    try audit("page menu")
    for (step, page) in [("page-more-tools", "page-more"), ("page-reader-choices", "reader-choices"), ("page-translate-choices", "translate-choices")] {
      app.buttons[step].tap()
      let back = app.buttons["\(page)-back"]
      XCTAssertTrue(back.waitForExistence(timeout: 5))
      try audit(page)
      back.tap()
      XCTAssertTrue(back.waitForNonExistence(timeout: 5))
    }
    close.tap()
    XCTAssertTrue(address.waitForNonExistence(timeout: 5))
    XCTAssertTrue(app.buttons["bar-more"].isHittable)
  }

  /// Site settings slides in inside the menu, and says first whether the connection is safe.
  func testSiteSettings() throws {
    let fixture = try PreviewFixture()
    defer { fixture.listener.cancel() }
    let ready = expectation(description: "loopback fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:\(port.rawValue)/parent\n")
    XCTAssertTrue(app.links["Preview fixture"].firstMatch.waitForExistence(timeout: 15))
    app.buttons["bar-more"].tap()
    XCTAssertTrue(app.buttons["page-site-settings"].waitForExistence(timeout: 5))
    app.buttons["page-site-settings"].tap()
    let connection = app.descendants(matching: .any)["site-connection"].firstMatch
    XCTAssertTrue(connection.waitForExistence(timeout: 5))
    XCTAssertEqual(connection.label, "Not secure")
    XCTAssertTrue(connection.isHittable)
    try audit("site settings")
    for (row, page) in [("site-font", "site-settings"), ("site-repair", "site-repair-sheet"), ("site-repair-clear", "site-clear")] {
      let button = app.buttons[row]
      for _ in 0..<8 where !button.isHittable { app.swipeUp() }
      button.tap()
      // The page behind the row is as far in as the row's own, so what tells them apart is what's on it.
      let inside = app.buttons[row == "site-font" ? "site-font-same" : row == "site-repair" ? "site-repair-reload" : "site-repair-cancel"]
      XCTAssertTrue(inside.waitForExistence(timeout: 5), row)
      try audit(row)
      app.buttons["\(page)-back"].tap()
      XCTAssertTrue(inside.waitForNonExistence(timeout: 5))
    }
    app.buttons["site-settings-back"].tap()
    XCTAssertTrue(app.buttons["page-menu-close"].waitForExistence(timeout: 5))
  }

  /// A page that can't be reached says so in one sentence, with Try again in the lower third.
  func testPageError() throws {
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:1/\n")
    let retry = app.buttons["page-error-retry"]
    XCTAssertTrue(retry.waitForExistence(timeout: 20))
    XCTAssertFalse(app.staticTexts["page-error-message"].label.isEmpty)
    XCTAssertGreaterThan(retry.frame.minY, app.frame.height * 0.55)
    XCTAssertTrue(retry.isHittable)
    try audit("page error")
    // Trying again opens the same address, which fails the same way, and not the start page.
    retry.tap()
    sleep(2)
    XCTAssertTrue(retry.waitForExistence(timeout: 20))
    XCTAssertFalse(startScreen.exists)
  }

  /// Holding a card offers what's done with a tab, Close nearest the thumb and its sleep last.
  func testHeldTab() throws {
    try openPage()
    app.buttons["bar-tabs"].tap()
    let card = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-card-' AND selected == true")).firstMatch
    XCTAssertTrue(card.waitForExistence(timeout: 5))
    card.press(forDuration: 0.8)
    let close = app.buttons["pin-menu-close-tab"]
    XCTAssertTrue(close.waitForExistence(timeout: 5))
    XCTAssertGreaterThan(close.frame.minY, app.buttons["tab-sheet-pin"].frame.minY)
    XCTAssertGreaterThan(app.buttons["tab-life"].frame.minY, close.frame.minY)
    try audit("held tab")
    for (row, page) in [("tab-sheet-pin", "tab-pin"), ("tab-sheet-group", "tab-group"), ("tab-sheet-more", "tab-more"), ("tab-life", "tab-life-page")] {
      app.buttons[row].tap()
      let back = app.buttons["\(page)-back"]
      XCTAssertTrue(back.waitForExistence(timeout: 5), row)
      try audit(page)
      back.tap()
      XCTAssertTrue(back.waitForNonExistence(timeout: 5))
    }
    close.tap()
    XCTAssertTrue(close.waitForNonExistence(timeout: 5))
    XCTAssertTrue(app.buttons["toast-action"].waitForExistence(timeout: 5))
    app.buttons["toast-action"].tap()
    XCTAssertTrue(card.waitForExistence(timeout: 5))
  }

  func testTabSwitcher() throws {
    // Audit the cards and their spoken titles without OCR picking up unrelated text inside a web page snapshot.
    let fixture = try PreviewFixture(customPage: "<title>Test gallery</title><body style='background:linear-gradient(skyblue,indigo)'>")
    defer { fixture.listener.cancel() }
    let ready = expectation(description: "loopback fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)
    try openGrid(2, page: "http://127.0.0.1:\(port.rawValue)/")
    XCTAssertTrue(app.buttons["tab-view-menu"].waitForExistence(timeout: 5))
    for index in 0..<2 {
      XCTAssertTrue(app.buttons["tab-card-\(index)"].label.contains("Test gallery"))
      XCTAssertTrue(app.buttons["tab-close-\(index)"].label.contains("Test gallery"))
    }
    let cards = (0..<2).map { app.buttons["tab-card-\($0)"].frame }
    try audit(cards: cards, "tab switcher")
  }

  func testLiveLinkPreview() throws {
    let fixture = try PreviewFixture()
    defer { fixture.listener.cancel() }
    let ready = expectation(description: "loopback fixture")
    fixture.listener.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
    fixture.listener.start(queue: fixture.queue)
    wait(for: [ready], timeout: 5)
    let port = try XCTUnwrap(fixture.listener.port)
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:\(port.rawValue)/parent\n")
    let link = app.links["Preview fixture"].firstMatch
    XCTAssertTrue(link.waitForExistence(timeout: 15))
    let parentY = link.frame.midY
    link.press(forDuration: 0.9)
    let fill = app.buttons["Fill draft"].firstMatch
    XCTAssertTrue(fill.waitForExistence(timeout: 10))
    app.buttons["link-close"].tap()
    XCTAssertTrue(link.waitForExistence(timeout: 5))
    XCTAssertEqual(link.frame.midY, parentY, accuracy: 3)
    link.press(forDuration: 0.9)
    XCTAssertTrue(fill.waitForExistence(timeout: 10))
    fill.tap()
    let viewport = app.otherElements["link-preview"].firstMatch
    XCTAssertTrue(viewport.waitForExistence(timeout: 5))
    // Exercise the page's own scroll view, independently from the sheet header and its actions.
    let start = viewport.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.82))
    let end = viewport.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.18))
    start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.2)
    let saved = app.staticTexts["Draft kept"].firstMatch
    XCTAssertTrue(saved.waitForExistence(timeout: 5))
    // Keep two children in the same Space. The second preview has an empty form.
    app.buttons["link-show-tabs"].tap()
    XCTAssertTrue(app.buttons["tab-view-menu"].waitForExistence(timeout: 5))
    app.buttons["bar-new-tab"].tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:\(port.rawValue)/second\n")
    XCTAssertTrue(link.waitForExistence(timeout: 15))
    link.press(forDuration: 0.9)
    XCTAssertTrue(fill.waitForExistence(timeout: 10))
    app.buttons["link-show-tabs"].tap()
    let current = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-card-' AND selected == true")).firstMatch
    XCTAssertTrue(current.waitForExistence(timeout: 5))
    let second = current.identifier
    let first = "tab-card-\(try XCTUnwrap(Int(second.dropFirst("tab-card-".count))) - 1)"
    for (step, card) in [first, second, first].enumerated() {
      if step > 0 { app.buttons["link-show-tabs"].tap() }
      XCTAssertTrue(app.buttons[card].waitForExistence(timeout: 5))
      app.buttons[card].tap()
      let expected = card == second ? fill : saved
      XCTAssertTrue(expected.waitForExistence(timeout: 10))
      XCTAssertTrue(expected.isHittable)
      XCTAssertEqual(fixture.requestCount, 3)
    }
    app.buttons["link-open-tab"].tap()
    XCTAssertTrue(app.buttons["link-close"].waitForNonExistence(timeout: 5))
    XCTAssertTrue(saved.waitForExistence(timeout: 5))
    XCTAssertTrue(saved.isHittable)
    XCTAssertEqual(fixture.requestCount, 3, "Returning to a preview and promoting it must not reload.")

    // The same origin must start clean in private, then share its private store with the preview.
    app.buttons["bar-new-tab"].tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    app.buttons["private-toggle"].tap()
    XCTAssertTrue(app.staticTexts["private-notice"].waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:\(port.rawValue)/private\n")
    let privateLink = app.links["Private fixture"].firstMatch
    XCTAssertTrue(privateLink.waitForExistence(timeout: 20))
    privateLink.press(forDuration: 0.9)
    XCTAssertTrue(app.buttons["Private draft"].firstMatch.waitForExistence(timeout: 10))
    app.buttons["link-open-background"].tap()
    XCTAssertTrue(app.buttons["link-close"].waitForNonExistence(timeout: 5))
    XCTAssertTrue(privateLink.isHittable)
    XCTAssertEqual(fixture.requestCount, 4)
  }

  func testFindWholeWords() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try openPage()
    app.buttons["bar-more"].tap()
    let find = app.buttons["page-find"]
    XCTAssertTrue(find.waitForExistence(timeout: 5))
    find.tap()
    let field = app.textFields["find-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("xam")
    let count = app.staticTexts["find-count"]
    let found = expectation(for: NSPredicate(format: "label CONTAINS ' of '"), evaluatedWith: count)
    wait(for: [found], timeout: 5)
    app.buttons["find-options"].tap()
    let words = app.buttons["Whole words"]
    XCTAssertTrue(words.waitForExistence(timeout: 3))
    words.tap()
    let none = expectation(for: NSPredicate(format: "label == 'No matches'"), evaluatedWith: count)
    wait(for: [none], timeout: 5)
    app.buttons["find-done"].tap()
    XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 3))
  }

  func testRecentTabsHoldCancelsAndTrailRevisitsTheStartPage() throws {
    try openPage()
    app.open(URL(string: "bay://new-tab")!)
    XCTAssertTrue(startScreen.waitForExistence(timeout: 5))
    // A stationary hold leaves the menu up without firing the underlying tap.
    let tabs = app.buttons["bar-tabs"]
    tabs.press(forDuration: 0.8)
    XCTAssertTrue(app.buttons["hold-private"].waitForExistence(timeout: 3))
    XCTAssertTrue(app.buttons["hold-new-space"].exists)
    XCTAssertFalse(app.buttons["tab-view-menu"].exists)
    let recent = app.buttons["hold-recent-0"].frame
    app.buttons["hold-menu-close"].coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.1)).tap()
    XCTAssertTrue(app.buttons["hold-private"].waitForNonExistence(timeout: 3))
    XCTAssertTrue(app.buttons["start-add"].isHittable)

    // Slid to and let go in one movement.
    let start = tabs.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    let over = start.withOffset(CGVector(dx: recent.midX - tabs.frame.midX, dy: recent.midY - tabs.frame.midY))
    start.press(forDuration: 0.8, thenDragTo: over, withVelocity: .slow, thenHoldForDuration: 0.2)
    XCTAssertTrue(app.buttons["bar-new-tab"].waitForExistence(timeout: 5))
    // The menu's rows take a tap too: forward through the tabs, to the start page.
    for (step, destination) in [("hold-trail-back", "start-add"), ("hold-trail-forward", "bar-new-tab")] {
      tabs.press(forDuration: 0.8)
      XCTAssertTrue(app.buttons[step].waitForExistence(timeout: 3))
      app.buttons[step].tap()
      XCTAssertTrue(app.buttons[destination].waitForExistence(timeout: 5))
    }
  }

  func testDismissTabAndUndo() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try openGrid(1)
    let selected = app.buttons["tab-card-0"]
    XCTAssertTrue(selected.waitForExistence(timeout: 5))
    XCTAssertTrue(selected.isSelected)
    // The card moves under the finger. Anchor both ends to the window once the lift has landed.
    let window = app.windows.firstMatch
    let bounds = window.frame
    let visible = NSPredicate { element, _ in
      guard let card = element as? XCUIElement else { return false }
      return !card.frame.isEmpty && bounds.contains(card.frame)
    }
    wait(for: [expectation(for: visible, evaluatedWith: selected)], timeout: 5)
    let frame = selected.frame
    guard !frame.isEmpty, bounds.contains(frame) else { return XCTFail("The card has no on-screen frame") }
    let origin = window.coordinate(withNormalizedOffset: .zero)
    func point(_ x: CGFloat) -> XCUICoordinate {
      origin.withOffset(CGVector(dx: frame.minX + frame.width * x - bounds.minX, dy: frame.midY - bounds.minY))
    }
    func waitForReturn() {
      let settled = NSPredicate { element, _ in
        guard let card = element as? XCUIElement, card.exists, card.isSelected else { return false }
        return abs(card.frame.midX - frame.midX) <= 1
      }
      wait(for: [expectation(for: settled, evaluatedWith: selected)], timeout: 3)
    }
    let undo = app.buttons["toast-action"]
    let toast = app.staticTexts["toast"]
    let start = point(0.5)
    let direction: CGFloat = frame.midX < bounds.midX ? 1 : -1
    let short = start.withOffset(CGVector(dx: direction * 30, dy: 0))
    start.press(forDuration: 0.05, thenDragTo: short, withVelocity: .slow, thenHoldForDuration: 0.15)
    XCTAssertFalse(undo.exists)
    waitForReturn()

    for right in [true, false] {
      let from = point(right ? 0.15 : 0.85)
      let to = point(right ? 0.85 : 0.15)
      from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .fast, thenHoldForDuration: 0)
      XCTAssertTrue(undo.waitForExistence(timeout: 3))
      XCTAssertEqual(toast.label, right ? "Tab closed" : "Tab archived")
      undo.tap()
      waitForReturn()
    }
    let close = selected.identifier.replacingOccurrences(of: "tab-card-", with: "tab-close-")
    app.buttons[close].tap()
    XCTAssertTrue(undo.waitForExistence(timeout: 3))
    XCTAssertEqual(toast.label, "Tab closed")
    undo.tap()
    XCTAssertTrue(selected.waitForExistence(timeout: 3))
  }

  /// Settings from the start page: a row of its menu.
  private func openSettings() throws {
    app.buttons["bar-more"].tap()
    let settings = app.buttons["page-settings"]
    XCTAssertTrue(settings.waitForExistence(timeout: 5))
    settings.tap()
    // The menu goes down as Settings comes up: until both are at rest a tap lands on neither.
    XCTAssertTrue(app.buttons["settings-screen-close"].waitForExistence(timeout: 5))
    XCTAssertTrue(settings.waitForNonExistence(timeout: 5))
    sleep(1)
  }

  /// The index, each of its pages, and the swipe from the edge that comes back from one.
  func testSettings() throws {
    try startPage()
    try openSettings()
    XCTAssertTrue(app.buttons["settings-page-general"].waitForExistence(timeout: 5))
    try audit("settings")
    for page in ["general", "appearance", "tabs", "search", "websites", "privacy", "passwords", "about"] {
      let row = app.buttons["settings-page-\(page)"]
      XCTAssertTrue(row.waitForExistence(timeout: 5))
      for _ in 0..<6 where !row.isHittable { app.swipeUp() }
      row.tap()
      let screen = app.descendants(matching: .any)["settings-screen-\(page)"]
      XCTAssertTrue(screen.waitForExistence(timeout: 5))
      try audit(pictures: page == "appearance" ? Self.themes : [], "settings \(page)")
      swipeBack()
      // On a busy machine the first touch can arrive too far in to count as the edge.
      if !screen.waitForNonExistence(timeout: 5) { swipeBack() }
      XCTAssertTrue(screen.waitForNonExistence(timeout: 5), page)
    }
    app.buttons["settings-screen-close"].tap()
    XCTAssertTrue(startScreen.waitForExistence(timeout: 5))
  }

  private func swipeBack() {
    app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5))
      .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)), withVelocity: .fast, thenHoldForDuration: 0)
  }

  /// The search finds the pages' own rows, looks inside their choices, and a row found works where it is.
  func testSearchSettings() throws {
    try startPage()
    try openSettings()
    let field = app.textFields["settings-search-field"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertGreaterThan(field.frame.minY, app.frame.height * 0.7)
    field.tap()
    field.typeText("DuckDuckGo")
    let engine = app.buttons["settings-engine"]
    XCTAssertTrue(engine.waitForExistence(timeout: 5))
    try audit("settings search")
    engine.tap()
    let duck = app.buttons["settings-engine-duckduckgo"]
    XCTAssertTrue(duck.waitForExistence(timeout: 5))
    try audit("search engines")
    let google = app.buttons["settings-engine-google"]
    let was = duck.isSelected ? duck : google
    duck.tap()
    XCTAssertTrue(duck.waitForNonExistence(timeout: 5))
    XCTAssertEqual(app.staticTexts["settings-engine-value"].label, "DuckDuckGo")
    engine.tap()
    XCTAssertTrue(was.waitForExistence(timeout: 5))
    was.tap()
    XCTAssertTrue(was.waitForNonExistence(timeout: 5))
    // Its path opens the page it's on.
    app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'settings-path-'")).firstMatch.tap()
    XCTAssertTrue(app.descendants(matching: .any)["settings-screen-search"].waitForExistence(timeout: 5))
    app.buttons["settings-screen-back"].tap()
    app.buttons["settings-search-clear"].tap()
    XCTAssertTrue(app.buttons["settings-page-general"].waitForExistence(timeout: 5))
  }

  private static let themes = ["system", "light", "dark"].map { "settings-theme-\($0)" }

  func testThemeDrawings() throws {
    try startPage()
    try openSettings()
    app.buttons["settings-page-appearance"].tap()
    let dark = app.buttons["settings-theme-dark"]
    XCTAssertTrue(dark.waitForExistence(timeout: 5))
    dark.tap()
    XCTAssertTrue(dark.isSelected)
    try audit(pictures: Self.themes, "dark appearance")
    app.buttons["settings-theme-system"].tap()
    XCTAssertTrue(app.buttons["settings-theme-system"].isSelected)
  }

  /// Clearing asks first once it takes what would be missed, and a second tap landing on the question answers nothing.
  func testClearDataAsksFirst() throws {
    try startPage()
    try openSettings()
    let privacy = app.buttons["settings-page-privacy"]
    XCTAssertTrue(privacy.waitForExistence(timeout: 5))
    for _ in 0..<6 where !privacy.isHittable { app.swipeUp() }
    privacy.tap()
    let open = app.buttons["settings-clear-data"]
    XCTAssertTrue(open.waitForExistence(timeout: 5))
    for _ in 0..<6 where !open.isHittable { app.swipeUp() }
    open.tap()
    let cookies = app.switches["settings-clear-cookies"]
    XCTAssertTrue(cookies.waitForExistence(timeout: 5))
    try audit("clear data")
    XCTAssertEqual((cookies.value as? String)?.hasPrefix("Off"), true)
    for _ in 0..<6 where !cookies.isHittable { app.swipeUp() }
    cookies.tap()
    let clear = app.buttons["settings-clear-now"]
    for _ in 0..<6 where !clear.isHittable { app.swipeUp() }
    clear.doubleTap()
    let cancel = app.buttons["clear-data-cancel"]
    XCTAssertTrue(cancel.waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["clear-data-confirm"].exists)
    try audit("clear data question")
    cancel.tap()
    XCTAssertTrue(cancel.waitForNonExistence(timeout: 5))
    XCTAssertTrue(clear.exists, "Settings stays open")
  }

  /// The last hour's history goes at once, and the row says so.
  func testClearTheLastHour() throws {
    try openPage()
    app.buttons["bar-more"].tap()
    let history = app.buttons["page-history"]
    XCTAssertTrue(history.waitForExistence(timeout: 5))
    history.tap()
    let row = app.buttons["history-open-https://example.com/"].firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    app.buttons["history-clear"].tap()
    let clear = app.buttons["settings-clear-now"]
    XCTAssertTrue(clear.waitForExistence(timeout: 5))
    for _ in 0..<6 where !clear.isHittable { app.swipeUp() }
    clear.tap()
    sleep(1)
    app.buttons["settings-screen-back"].tap()
    XCTAssertTrue(app.buttons["settings-clear-data"].waitForExistence(timeout: 5))
    app.buttons["settings-screen-back"].tap()
    app.buttons["settings-screen-close"].tap()
    app.buttons["bar-more"].tap()
    XCTAssertTrue(history.waitForExistence(timeout: 5))
    history.tap()
    XCTAssertTrue(app.descendants(matching: .any)["library"].waitForExistence(timeout: 5))
    XCTAssertFalse(row.exists)
  }

  func testWallpaperColorAndGrain() throws {
    try startPage()
    try openSettings()
    for row in ["settings-page-appearance", "settings-wallpaper"] {
      XCTAssertTrue(app.buttons[row].waitForExistence(timeout: 5))
      app.buttons[row].tap()
    }
    let bay = app.buttons["settings-wallpaper-bay"]
    XCTAssertTrue(bay.waitForExistence(timeout: 5))
    bay.tap()
    XCTAssertTrue(bay.isSelected)
    let wheel = app.descendants(matching: .any)["settings-wallpaper-wheel"]
    let top = wheel.frame.minY
    wheel.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
      .press(forDuration: 0.1, thenDragTo: wheel.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.8)))
    XCTAssertFalse(bay.isSelected)
    // The drag is the wheel's, not the page's to scroll by.
    XCTAssertEqual(wheel.frame.minY, top, accuracy: 1)
    let grain = app.sliders["settings-wallpaper-grain"]
    grain.adjust(toNormalizedSliderPosition: 1)
    XCTAssertEqual(grain.value as? String, "100%")
    try audit("wallpaper")
    app.buttons["settings-wallpaper-plain"].tap()
    XCTAssertFalse(grain.isEnabled)
  }

  /// Launches Bay and opens a fresh tab's start page, as `bay://new-tab` does, past the welcome and the search card
  /// that come up on launch.
  private func startPage() throws {
    app.launch()
    let skip = app.buttons["welcome-skip"]
    if skip.waitForExistence(timeout: 3) { skip.tap() }
    let dismiss = app.buttons["search-dismiss"]
    if dismiss.waitForExistence(timeout: 3) { dismiss.tap() }
    app.open(URL(string: "bay://new-tab")!)
    XCTAssertTrue(startScreen.waitForExistence(timeout: 10))
  }

  /// Opens example.com in the fresh tab, from the search card.
  private func openPage() throws {
    try startPage()
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("https://example.com\n")
    XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 10))
    // The page loads under the bar.
    _ = app.webViews.firstMatch.waitForExistence(timeout: 10)
    sleep(2)
  }

  /// Audits what's on screen, leaving out what the audit gets wrong about Bay (`ignored`), and prints what's left.
  /// `dimmed`: the page still shows, dimmed, around a held button's menu or beside the library, and is kept from
  /// VoiceOver there.
  /// `pictures`: buttons that are drawings with a name under them, whose drawn lines the audit takes for words. Their
  /// names are measured from the screen instead.
  private func audit(dimmed: Bool = false, pictures: [String] = [], cards: [CGRect] = [], _ screen: String) throws {
    // Sheets and cards finish coming in first: the audit reads colours from the screen.
    sleep(1)
    let pixels = ScreenPixels(XCUIScreen.main.screenshot().image, width: app.windows.firstMatch.frame.width)
    let window = app.windows.firstMatch.frame
    let library = app.descendants(matching: .any)["library"]
    let covering = dimmed && library.exists ? library.frame.minX : 0
    try XCTContext.runActivity(named: "Audit the \(screen)") { _ in
      // Clipping is not audited here: the audit flags every one-line label
      // (a pin's name, a tile's word) and rows that wrap well when the text grows.
      try app.performAccessibilityAudit(for: XCUIAccessibilityAuditType.all.subtracting(.textClipped)) { issue in
        // SwiftUI gives each caption the whole button's frame. Measure both lines below the thumbnail instead.
        if issue.auditType == .contrast, !cards.isEmpty, let frame = issue.element?.frame, cards.contains(frame) {
          return true
        }
        if self.ignored(issue, pixels: pixels, window: window) { return true }
        if !pictures.isEmpty, issue.auditType == .contrast, issue.element == nil { return true }
        if dimmed, issue.element.map({ $0.frame.midX < covering }) ?? (issue.auditType == .elementDetection) { return true }
        let element = issue.element.map { "\($0.elementType.rawValue) '\($0.identifier)' '\($0.label)' \($0.frame)" } ?? "no element"
        print("AUDIT [\(screen)] \(issue.compactDescription) · \(issue.detailedDescription) · \(element)")
        return false
      }
    }
    // With two equal titles each caption has two 16-point lines, beside the site icon.
    for card in cards {
      for line in 1...2 {
        let text = CGRect(x: card.minX + 24, y: card.maxY - CGFloat(line * 16), width: card.width - 24, height: 16)
        XCTAssertGreaterThanOrEqual(pixels?.contrast(in: text) ?? 0, 4.5, "Tab caption line \(3 - line)")
      }
    }
    for id in pictures {
      let frame = app.buttons[id].frame
      let name = CGRect(x: frame.minX, y: frame.maxY - 20, width: frame.width, height: 20)
      XCTAssertGreaterThanOrEqual(pixels?.contrast(in: name) ?? 0, 4.5, "\(id) on the \(screen)")
    }
  }

  /// Issues that don't hold for Bay, each for the reason beside it.
  private func ignored(_ issue: XCUIAccessibilityAuditIssue, pixels: ScreenPixels?, window: CGRect) -> Bool {
    guard let element = issue.element else { return false }
    let label = element.label
    switch issue.auditType {
    case .contrast:
      // What Settings covers isn't on screen to read.
      if !element.isHittable { return true }
      // A space's emoji is a picture somebody chose, in its own colours; the space's name stands beside it or is spoken.
      if !label.isEmpty, label.unicodeScalars.allSatisfy({ $0.properties.isEmoji && !$0.isASCII || $0 == "\u{FE0F}" || $0 == "\u{200D}" }) { return true }
      // The letter on a little card in the tabs button is a picture of the tab, which the button speaks for.
      if element.identifier == "tab-count", element.frame.minX < app.buttons["bar-tabs"].frame.midX { return true }
      // A row that can't be used now is dimmed on purpose, as every phone control is.
      if !element.isEnabled { return true }
      // The audit misreads text on Liquid Glass (sheets, cards, the bar), so the text is measured from the screen.
      guard let measured = pixels?.contrast(in: element.frame) else { return false }
      return measured >= 4.5
    case .dynamicType:
      // BayText follows the phone's text size up to each step's cap (TextVariant.maxScale), so labels in fixed shapes
      // don't spill out; the audit calls that partial support.
      if issue.compactDescription.localizedCaseInsensitiveContains("partially") { return true }
      // A site's monogram or a space's emoji, drawn to its tile's size, which VoiceOver skips.
      return label.count <= 2
    case .textClipped:
      // A one-line field scrolls its text; a monogram fits its tile.
      return element.elementType == .textField || label.count <= 2
    case .hitRegion:
      // Only what can be tapped needs a finger's room; the audit also measures lines of text.
      return element.elementType != .button
    case .sufficientElementDescription:
      // What is hidden from VoiceOver (the browser under Settings, the wallpaper, the strip under the clock) leaves an
      // empty node of its size.
      if label.isEmpty, element.identifier.isEmpty, element.frame.minY == 0, element.frame.width == window.width { return true }
      // A page's address, shown as written, is what it should read.
      return !label.contains(" ") && label.contains(".")
    default:
      return false
    }
  }
}

/// The screen's pixels, to measure text's contrast as it is drawn.
private struct ScreenPixels {
  private let bytes: [UInt8]
  private let width: Int
  private let height: Int
  private let scale: CGFloat

  init?(_ image: UIImage, width points: CGFloat) {
    guard let cgImage = image.cgImage, points > 0 else { return nil }
    let width = cgImage.width
    let height = cgImage.height
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
      guard
        let context = CGContext(
          data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
          space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
      else { return false }
      context.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
      return true
    }
    guard drawn else { return nil }
    bytes = pixels
    self.width = width
    self.height = height
    scale = CGFloat(width) / points
  }

  /// WCAG's contrast between the text in `frame` and what is behind it: the background is the area's median
  /// luminance, the text the extreme farthest from it (past the outermost 0.2%, for specks).
  func contrast(in frame: CGRect) -> Double? {
    let rows = max(0, Int(frame.minY * scale))..<min(height, Int(frame.maxY * scale))
    let columns = max(0, Int(frame.minX * scale))..<min(width, Int(frame.maxX * scale))
    var luminances: [Double] = []
    for y in rows {
      for x in columns {
        let i = (y * width + x) * 4
        luminances.append(0.2126 * Self.linear(bytes[i]) + 0.7152 * Self.linear(bytes[i + 1]) + 0.0722 * Self.linear(bytes[i + 2]))
      }
    }
    guard !luminances.isEmpty else { return nil }
    luminances.sort()
    let count = luminances.count
    let background = luminances[count / 2]
    let dark = luminances[count / 500]
    let light = luminances[count - 1 - count / 500]
    let text = abs(dark - background) > abs(light - background) ? dark : light
    return (max(text, background) + 0.05) / (min(text, background) + 0.05)
  }

  private static func linear(_ channel: UInt8) -> Double {
    let value = Double(channel) / 255
    return value <= 0.03928 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
  }
}

/// Serves only the two local test pages. Count document requests separately from favicon fetches.
final class PreviewFixture: @unchecked Sendable {
  let queue = DispatchQueue(label: "preview.fixture")
  let listener: NWListener
  private var requests = 0
  var requestCount: Int { queue.sync { requests } }

  init(customPage: String? = nil) throws {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
    listener = try NWListener(using: parameters)
    listener.newConnectionHandler = { [weak self] connection in
      guard let self else { return }
      connection.start(queue: self.queue)
      connection.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
        let request = String(decoding: data ?? Data(), as: UTF8.self)
        let child = request.hasPrefix("GET /child ")
        if child { self.requests += 1 }
        let body = child ? """
          <button style="height:48px" onclick="document.getElementById('draft').value='kept';report()">Fill draft</button>
          <input id="draft"><span id="result" style="position:fixed;top:100px;left:20px"></span>
          <script>
            if (localStorage.previewStore === 'private') document.querySelector('button').textContent = 'Private draft';
            else localStorage.previewStore = 'regular';
            function report() {
              const filled = document.getElementById('draft').value === 'kept';
              document.getElementById('result').textContent = scrollY > 80 && filled ? 'Draft kept' : 'Draft missing';
            }
            addEventListener('scroll', report);
            addEventListener('resize', report);
          </script>
          """ : request.hasPrefix("GET /private ") ? """
          <a style="display:block;margin-top:180px" href="/child">Wrong store</a>
          <script>
            if (!localStorage.previewStore) {
              localStorage.previewStore = 'private';
              document.querySelector('a').textContent = 'Private fixture';
            }
          </script>
          """ : """
          <a style="display:block;margin-top:510px" href="/child">Preview fixture</a>
          <script>addEventListener('load',()=>scrollTo(0,320))</script>
          """
        let page = customPage ?? "<meta name=viewport content='width=device-width'><body style='height:5000px;font-size:24px'>" + body
        let reply = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(page.utf8.count)\r\n\r\n" + page
        connection.send(content: Data(reply.utf8), completion: .contentProcessed { _ in connection.cancel() })
      }
    }
  }
}

extension AccessibilityAuditTests {
  private func chooseFromTabViewMenu(_ row: String) {
    let menu = app.buttons["tab-view-menu"]
    XCTAssertTrue(menu.waitForExistence(timeout: 5))
    menu.tap()
    XCTAssertTrue(app.buttons[row].waitForExistence(timeout: 5))
    app.buttons[row].tap()
  }

  /// A fresh Space gives stable grid positions even with existing tabs, pins or groups in Personal.
  private func openGrid(_ count: Int, page: String = "https://example.com/") throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try startPage()
    app.buttons["bar-tabs"].tap()
    chooseFromTabViewMenu("bar-new-space")
    let create = app.buttons["space-new-create"]
    XCTAssertTrue(create.waitForExistence(timeout: 5))
    create.tap()
    // A new space opens on its start page.
    XCTAssertTrue(startScreen.waitForExistence(timeout: 5))
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(app.staticTexts["tabs-empty"].waitForExistence(timeout: 5))
    let field = app.textFields["address-input"]
    for index in 0..<count {
      app.buttons["bar-new-tab"].tap()
      XCTAssertTrue(field.waitForExistence(timeout: 5))
      field.typeText("\(page)?grid-\(index)\n")
      XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 10))
      app.buttons["bar-tabs"].tap()
      XCTAssertTrue(app.buttons["tab-card-\(index)"].waitForExistence(timeout: 8))
    }
  }

  func testTabSelectionGroupAndUndo() throws {
    try openGrid(3)
    let first = app.buttons["tab-card-0"]
    let third = app.buttons["tab-card-2"]
    chooseFromTabViewMenu("tab-select")
    first.tap()
    app.buttons["tab-select-cancel"].tap()
    XCTAssertTrue(third.isSelected)
    chooseFromTabViewMenu("tab-select")
    third.tap()
    first.tap()
    XCTAssertTrue(first.isSelected && third.isSelected)
    XCTAssertFalse(app.buttons["tab-card-1"].isSelected)
    app.buttons["tab-select-actions"].tap()
    let create = app.buttons["tab-selection-group"]
    XCTAssertTrue(create.waitForExistence(timeout: 5))
    create.tap()
    let name = app.textFields["tab-group-name"]
    XCTAssertTrue(name.waitForExistence(timeout: 5))
    name.tap()
    name.typeText("Reading")
    app.buttons["tab-group-color-violet"].tap()
    app.buttons["tab-group-save"].tap()
    let stack = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-group-menu-'")).firstMatch
    XCTAssertTrue(stack.waitForExistence(timeout: 5))
    XCTAssertTrue(stack.label.contains("Reading"))
    let id = stack.identifier
    stack.tap()
    app.buttons["tab-selection-archive"].tap()
    XCTAssertTrue(stack.waitForNonExistence(timeout: 4))
    let undo = app.buttons["toast-action"]
    XCTAssertTrue(undo.waitForExistence(timeout: 4))
    undo.tap()
    XCTAssertTrue(app.buttons[id].waitForExistence(timeout: 4))
    let toggle = app.buttons[id.replacingOccurrences(of: "tab-group-menu-", with: "tab-group-")]
    toggle.tap()
    XCTAssertTrue(third.waitForExistence(timeout: 4))
    XCTAssertTrue(first.exists)
  }

  func testTabBatchMoveAndUndo() throws {
    try openGrid(3)
    let heading = app.buttons["tab-switcher-icon"]
    let source = heading.label
    let third = app.buttons["tab-card-2"]
    chooseFromTabViewMenu("tab-select")
    third.tap()
    app.buttons["tab-card-0"].tap()
    app.buttons["tab-select-actions"].tap()
    app.buttons["tab-selection-move"].tap()
    // UIKit exposes only the visible part of a long submenu, by spoken label.
    let target = app.buttons.matching(NSPredicate(format: "label == 'Personal' OR label BEGINSWITH 'Space '")).firstMatch
    XCTAssertTrue(target.waitForExistence(timeout: 5))
    let destination = target.label
    target.tap()
    let warning = app.alerts.firstMatch
    XCTAssertTrue(warning.waitForExistence(timeout: 5))
    XCTAssertTrue(warning.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", destination)).firstMatch.exists)
    // UIKit mirrors the action on a nested button inside the alert.
    warning.buttons["tab-move-confirm"].firstMatch.tap()
    let undo = app.buttons["toast-action"]
    XCTAssertTrue(undo.waitForExistence(timeout: 5))
    XCTAssertTrue(heading.label.contains(destination))
    undo.tap()
    let back = NSPredicate(format: "label == %@", source)
    wait(for: [expectation(for: back, evaluatedWith: heading)], timeout: 5)
    XCTAssertTrue(third.waitForExistence(timeout: 5))
    XCTAssertTrue(third.isSelected)
    XCTAssertFalse(app.buttons["tab-card-0"].isSelected)
    XCTAssertFalse(app.buttons["tab-card-1"].isSelected)
    XCTAssertFalse(app.buttons["tab-card-3"].exists)
  }

  func testTabDropToPinsAndUndo() throws {
    try openGrid(2)
    let card = app.buttons["tab-card-1"]
    let heading = app.staticTexts["tab-switcher-count"]
    let start = card.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    let target = heading.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    start.press(forDuration: 0.7, thenDragTo: target, withVelocity: .slow, thenHoldForDuration: 0.2)
    let pin = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-pinned-' AND identifier != 'tab-pinned-new-folder'")).firstMatch
    XCTAssertTrue(pin.waitForExistence(timeout: 5))
    XCTAssertFalse(card.exists)
    app.buttons["toast-action"].tap()
    XCTAssertTrue(card.waitForExistence(timeout: 5))
    XCTAssertFalse(pin.exists)
  }
}

extension AccessibilityAuditTests {
  func testPinResumesDeepPageUntilHomeConfirmed() throws {
    try openGrid(1)
    chooseFromTabViewMenu("tab-select")
    app.buttons["tab-card-0"].tap()
    app.buttons["tab-select-actions"].tap()
    app.buttons["tab-selection-pin"].tap()
    app.buttons["Pin at end"].tap()
    let pin = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-pinned-' AND identifier != 'tab-pinned-new-folder'")).firstMatch
    XCTAssertTrue(pin.waitForExistence(timeout: 5))
    pin.tap()
    let more = app.buttons["bar-more"]
    XCTAssertTrue(more.waitForExistence(timeout: 5))
    app.buttons["bar-search"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    app.buttons["clear-address"].tap()
    field.typeText("https://example.org/deep\n")
    let search = app.buttons["bar-search"]
    let deep = NSPredicate(format: "label CONTAINS 'example.org'")
    wait(for: [expectation(for: deep, evaluatedWith: search)], timeout: 12)
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(pin.waitForExistence(timeout: 5))
    pin.tap()
    wait(for: [expectation(for: deep, evaluatedWith: search)], timeout: 5)
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(pin.waitForExistence(timeout: 5))
    pin.press(forDuration: 0.7)
    app.buttons["Return to saved address"].firstMatch.tap()
    let confirm = app.alerts.buttons["pin-home-confirm"].firstMatch
    XCTAssertTrue(confirm.waitForExistence(timeout: 5))
    confirm.tap()
    let home = NSPredicate(format: "label CONTAINS 'example.com'")
    wait(for: [expectation(for: home, evaluatedWith: search)], timeout: 12)

    // Search for a new tab has the pin too, a tap from its own tab.
    app.buttons["bar-new-tab"].tap()
    let tile = app.buttons["search-pin-0"]
    XCTAssertTrue(tile.waitForExistence(timeout: 5))
    tile.tap()
    XCTAssertTrue(tile.waitForNonExistence(timeout: 5))
    wait(for: [expectation(for: home, evaluatedWith: search)], timeout: 5)
  }
}

extension AccessibilityAuditTests {
  func testSpaceOverviewCancelsMoveAndOpensOriginalTab() throws {
    try openGrid(1)
    chooseFromTabViewMenu("space-overview-open")
    // Its pages wait folded under each space; the one showing has the tick.
    let showing = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'overview-space-' AND selected == true")).firstMatch
    XCTAssertTrue(showing.waitForExistence(timeout: 8))
    app.buttons[showing.identifier.replacingOccurrences(of: "overview-space-", with: "overview-open-")].tap()
    let move = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'overview-move-'")).firstMatch
    XCTAssertTrue(move.waitForExistence(timeout: 8))
    let id = move.identifier.replacingOccurrences(of: "overview-move-", with: "overview-tab-")
    move.tap()
    let destination = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'overview-target-'")).firstMatch
    XCTAssertTrue(destination.waitForExistence(timeout: 5))
    destination.tap()
    let cancel = app.buttons["overview-cancel"]
    XCTAssertTrue(cancel.waitForExistence(timeout: 5))
    cancel.tap()
    app.buttons["space-overview-back"].tap()
    XCTAssertTrue(app.buttons[id].waitForExistence(timeout: 5))
    app.buttons[id].tap()
    XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 5))
  }
}

extension AccessibilityAuditTests {
  func testPrivateHasItsOwnPlace() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try openPage()
    app.buttons["bar-tabs"].tap()
    let glasses = app.buttons["bar-private"]
    XCTAssertTrue(glasses.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["tab-private-0"].exists)
    glasses.tap()
    XCTAssertTrue(app.staticTexts["tab-switcher-private"].waitForExistence(timeout: 5))
    XCTAssertTrue(app.otherElements["private-empty"].exists)
    XCTAssertFalse(app.buttons["tab-card-0"].exists)
    try audit("empty private")

    // + searches privately here, and the page opens in Private.
    app.buttons["bar-new-tab"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertTrue(app.staticTexts["private-notice"].waitForExistence(timeout: 5))
    field.typeText("https://example.com\n")
    XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 10))
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(app.buttons["tab-private-0"].waitForExistence(timeout: 5))
    XCTAssertEqual(glasses.label, "Private tabs, 1 open")
    try audit("private tabs")

    // Back in the space none of it shows.
    app.buttons["private-back"].tap()
    XCTAssertTrue(app.buttons["tab-card-0"].waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["tab-private-0"].exists)

    // Closing the last one leaves Private, with nothing to undo.
    glasses.tap()
    chooseFromTabViewMenu("private-close-all")
    XCTAssertTrue(app.buttons["tab-card-0"].waitForExistence(timeout: 5))
    XCTAssertEqual(app.staticTexts["toast"].label, "1 tab closed")
    XCTAssertFalse(app.buttons["toast-action"].exists)
    XCTAssertEqual(glasses.label, "Private tabs")
  }

  func testHeldBarButtonsOpenTheirMenus() throws {
    try openPage()
    app.buttons["bar-search"].press(forDuration: 0.8)
    for id in ["hold-share", "hold-reload", "hold-copy"] {
      XCTAssertTrue(app.buttons[id].waitForExistence(timeout: 3), "Missing \(id)")
    }
    try audit(dimmed: true, "address menu")
    app.buttons["hold-menu-close"].tap()
    XCTAssertTrue(app.buttons["hold-copy"].waitForNonExistence(timeout: 3))
    // Slide to a line and let go there, in one movement: a line is just above the button.
    let add = app.buttons["bar-new-tab"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    add.press(forDuration: 0.8, thenDragTo: add.withOffset(CGVector(dx: -30, dy: -64)), withVelocity: .slow, thenHoldForDuration: 0.1)
    XCTAssertTrue(app.textFields["address-input"].waitForExistence(timeout: 5))
  }

  func testSwipingTheBarGoesBetweenTabs() throws {
    try openGrid(2)
    app.buttons["tab-card-1"].tap()
    let address = app.buttons["bar-search"]
    XCTAssertTrue(address.waitForExistence(timeout: 5))
    let tabs = app.buttons["bar-tabs"].label
    let right = address.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.5))
    let left = address.coordinate(withNormalizedOffset: CGVector(dx: 0.05, dy: 0.5))
    // Past the last tab: a new one, gone again when its search is closed without going anywhere.
    right.press(forDuration: 0.05, thenDragTo: left, withVelocity: .fast, thenHoldForDuration: 0)
    XCTAssertTrue(app.textFields["address-input"].waitForExistence(timeout: 5))
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap()
    XCTAssertTrue(address.waitForExistence(timeout: 5))
    XCTAssertTrue(address.label.contains("example.com"))
    XCTAssertEqual(app.buttons["bar-tabs"].label, tabs)
    // Back to the tab before.
    left.press(forDuration: 0.05, thenDragTo: right, withVelocity: .fast, thenHoldForDuration: 0)
    sleep(1)
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(app.buttons["tab-card-0"].waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["tab-card-0"].isSelected)
  }

  func testStartPageMenu() throws {
    try startPage()
    XCTAssertFalse(app.buttons["bar-new-tab"].exists, "The start page is the new tab")
    app.buttons["bar-more"].tap()
    XCTAssertTrue(app.buttons["page-settings"].waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["page-new-private"].isHittable)
    XCTAssertFalse(app.buttons["page-more-tools"].exists, "There is no page to do more with")
    try audit("start page menu")
    app.buttons["page-menu-close"].tap()
    XCTAssertTrue(app.buttons["page-settings"].waitForNonExistence(timeout: 5))
  }
}
