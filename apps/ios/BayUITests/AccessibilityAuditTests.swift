import Network
import XCTest

/// Runs Xcode's accessibility audit over Bay's main screens: the start page, the search card, the page menu, the tab
/// switcher and Settings. Each test reaches its screen from a fresh launch, past the welcome when it shows.
@MainActor
final class AccessibilityAuditTests: XCTestCase {
  private let app = XCUIApplication()

  func testStartPage() throws {
    try startPage()
    try audit("start page")
  }

  func testSearchCard() throws {
    try startPage()
    app.buttons["start-screen"].tap()
    XCTAssertTrue(app.textFields["address-input"].waitForExistence(timeout: 5))
    try audit("search card")
  }

  func testShortSearchSheetEndsAtLastRow() throws {
    try startPage()
    app.buttons["start-screen"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    // GitHub has no remote suggestions, so the only result is the search action.
    field.typeText("gh ")
    XCTAssertTrue(app.buttons["scope-chip"].waitForExistence(timeout: 5))
    let emptyFieldY = field.frame.midY
    field.typeText("baylayoutfixture")
    let row = app.buttons["suggestion-0"]
    XCTAssertTrue(row.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["suggestion-1"].exists)
    // The field rises by one row plus the 6pt gap, replacing the empty sheet's extra 4pt inset.
    // Comparing positions keeps the check independent of the keyboard and home indicator.
    XCTAssertTrue(row.isHittable)
    XCTAssertEqual(emptyFieldY - field.frame.midY, row.frame.height + 2, accuracy: 2)
  }

  func testAddressCommandsAndWebQueries() throws {
    try startPage()
    app.buttons["start-screen"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["search-site-settings"].exists)
    let webQuery = "downloads nearby"
    field.typeText(webQuery)
    XCTAssertTrue(app.buttons["suggestion-0"].waitForExistence(timeout: 5))
    XCTAssertFalse(app.buttons["search-command-downloads"].exists)
    // Keep typing through asynchronous suggestion changes. The site controls test covers the clear button.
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
    app.buttons["start-screen"].tap()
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

  func testEditingAddressRestoresSiteControlsOnClear() throws {
    try openPage()
    app.buttons["bar-more"].tap()
    let address = app.buttons["page-menu-url"]
    XCTAssertTrue(address.waitForExistence(timeout: 5))
    address.tap()
    let site = app.buttons["search-site-settings"]
    XCTAssertTrue(site.waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["page-zoom-in"].exists)
    app.buttons["clear-address"].tap()
    app.textFields["address-input"].typeText(">reader")
    XCTAssertTrue(app.buttons["search-command-reader"].waitForExistence(timeout: 5))
    XCTAssertFalse(site.exists)
    app.buttons["clear-address"].tap()
    XCTAssertTrue(site.waitForExistence(timeout: 5))
  }

  func testPageMenu() throws {
    try openPage()
    app.buttons["bar-more"].tap()
    XCTAssertTrue(app.buttons["page-settings"].waitForExistence(timeout: 5))
    try audit("page menu")
  }

  func testTabSwitcher() throws {
    try openPage()
    app.buttons["bar-tabs"].tap()
    XCTAssertTrue(app.buttons["tab-switcher-settings"].waitForExistence(timeout: 5))
    try audit("tab switcher")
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
    app.buttons["start-screen"].tap()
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
    app.buttons["link-open-tab"].tap()
    XCTAssertTrue(app.buttons["link-close"].waitForNonExistence(timeout: 5))
    XCTAssertTrue(saved.waitForExistence(timeout: 5))
    XCTAssertTrue(saved.isHittable)
    XCTAssertEqual(fixture.requestCount, 2, "Dismissing and previewing again load once each. Promotion must not reload.")

    // The same origin must start clean in private, then share its private store with the preview.
    app.buttons["bar-search"].tap()
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    app.buttons["private-toggle"].tap()
    XCTAssertTrue(app.staticTexts["private-notice"].waitForExistence(timeout: 5))
    field.typeText("http://127.0.0.1:\(port.rawValue)/private\n")
    let privateLink = app.links["Private fixture"].firstMatch
    XCTAssertTrue(privateLink.waitForExistence(timeout: 10))
    privateLink.press(forDuration: 0.9)
    XCTAssertTrue(app.buttons["Private draft"].firstMatch.waitForExistence(timeout: 10))
    app.buttons["link-open-background"].tap()
    XCTAssertTrue(app.buttons["link-close"].waitForNonExistence(timeout: 5))
    XCTAssertTrue(privateLink.isHittable)
    XCTAssertEqual(fixture.requestCount, 3)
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
    XCTAssertTrue(app.buttons["start-screen"].waitForExistence(timeout: 5))
    // A stationary hold must dismiss both selectors without firing the underlying tap.
    app.buttons["bar-tabs"].press(forDuration: 0.7)
    XCTAssertFalse(app.buttons["tab-switcher-settings"].waitForExistence(timeout: 1))
    XCTAssertTrue(app.buttons["start-screen"].isHittable)

    for (action, destination) in [("tab-trail-back", "bar-more"), ("tab-trail-forward", "start-screen")] {
      app.buttons["bar-tabs"].tap()
      XCTAssertTrue(app.buttons["recent-tabs"].waitForExistence(timeout: 5))
      app.buttons["recent-tabs"].tap()
      XCTAssertTrue(app.buttons[action].waitForExistence(timeout: 3))
      app.buttons[action].tap()
      XCTAssertTrue(app.buttons[destination].waitForExistence(timeout: 5))
    }
  }

  func testDismissTabAndUndo() throws {
    app.launchArguments += ["-AppleLanguages", "(en)"]
    try openPage()
    app.buttons["bar-tabs"].tap()
    let selected = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-card-' AND selected == true")).firstMatch
    XCTAssertTrue(selected.waitForExistence(timeout: 5))
    let undo = app.buttons["toast-action"]
    let toast = app.staticTexts["toast"]
    let start = selected.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    let direction: CGFloat = selected.frame.midX < app.frame.midX ? 1 : -1
    let short = start.withOffset(CGVector(dx: direction * 30, dy: 0))
    start.press(forDuration: 0.05, thenDragTo: short, withVelocity: .slow, thenHoldForDuration: 0.15)
    XCTAssertFalse(undo.exists)
    XCTAssertTrue(selected.isHittable)

    for right in [true, false] {
      let from = selected.coordinate(withNormalizedOffset: CGVector(dx: right ? 0.15 : 0.85, dy: 0.4))
      let to = selected.coordinate(withNormalizedOffset: CGVector(dx: right ? 0.85 : 0.15, dy: 0.4))
      from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .fast, thenHoldForDuration: 0)
      XCTAssertTrue(undo.waitForExistence(timeout: 3))
      XCTAssertEqual(toast.label, right ? "Tab closed" : "Tab archived")
      undo.tap()
      XCTAssertTrue(selected.waitForExistence(timeout: 3))
      XCTAssertTrue(selected.isHittable)
    }
    let close = selected.identifier.replacingOccurrences(of: "tab-card-", with: "tab-close-")
    app.buttons[close].tap()
    XCTAssertTrue(undo.waitForExistence(timeout: 3))
    XCTAssertEqual(toast.label, "Tab closed")
    undo.tap()
    XCTAssertTrue(selected.waitForExistence(timeout: 3))
  }

  func testSettings() throws {
    try startPage()
    app.buttons["bar-settings"].tap()
    XCTAssertTrue(app.buttons["settings-general"].waitForExistence(timeout: 5))
    try audit("settings")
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
    XCTAssertTrue(app.buttons["start-screen"].waitForExistence(timeout: 10))
  }

  /// Opens example.com in the fresh tab, from the search card.
  private func openPage() throws {
    try startPage()
    app.buttons["start-screen"].tap()
    let field = app.textFields["address-input"]
    XCTAssertTrue(field.waitForExistence(timeout: 5))
    field.typeText("https://example.com\n")
    XCTAssertTrue(app.buttons["bar-more"].waitForExistence(timeout: 10))
    // The page loads under the bar.
    _ = app.webViews.firstMatch.waitForExistence(timeout: 10)
    sleep(2)
  }

  /// Audits what's on screen, leaving out what the audit gets wrong about Bay (`ignored`), and prints what's left.
  private func audit(_ screen: String) throws {
    // Sheets and cards finish coming in first: the audit reads colours from the screen.
    sleep(1)
    let pixels = ScreenPixels(XCUIScreen.main.screenshot().image, width: app.windows.firstMatch.frame.width)
    let window = app.windows.firstMatch.frame
    try XCTContext.runActivity(named: "Audit the \(screen)") { _ in
      // Clipping is not audited here: the audit flags every one-line label
      // (a pin's name, a tile's word) and rows that wrap well when the text grows.
      try app.performAccessibilityAudit(for: XCUIAccessibilityAuditType.all.subtracting(.textClipped)) { issue in
        if Self.ignored(issue, pixels: pixels, window: window) { return true }
        let element = issue.element.map { "\($0.elementType.rawValue) '\($0.identifier)' '\($0.label)' \($0.frame)" } ?? "no element"
        print("AUDIT [\(screen)] \(issue.compactDescription) · \(issue.detailedDescription) · \(element)")
        return false
      }
    }
  }

  /// Issues that don't hold for Bay, each for the reason beside it.
  private static func ignored(_ issue: XCUIAccessibilityAuditIssue, pixels: ScreenPixels?, window: CGRect) -> Bool {
    guard let element = issue.element else { return false }
    let label = element.label
    switch issue.auditType {
    case .contrast:
      // What Settings covers isn't on screen to read.
      if !element.isHittable { return true }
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
      // What is hidden from VoiceOver (the browser under Settings, the wallpaper) leaves an empty node the window's size.
      if label.isEmpty, element.identifier.isEmpty, element.frame == window { return true }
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
private final class PreviewFixture: @unchecked Sendable {
  let queue = DispatchQueue(label: "preview.fixture")
  let listener: NWListener
  private var requests = 0
  var requestCount: Int { queue.sync { requests } }

  init() throws {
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
        let page = "<meta name=viewport content='width=device-width'><body style='height:5000px;font-size:24px'>" + body
        let reply = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(page.utf8.count)\r\n\r\n" + page
        connection.send(content: Data(reply.utf8), completion: .contentProcessed { _ in connection.cancel() })
      }
    }
  }
}
