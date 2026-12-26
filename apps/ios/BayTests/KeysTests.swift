import SwiftUI
import XCTest

@testable import Bay

/// The browser's keys: each on a chord of its own, named, and out of the way of what text fields use.
@MainActor
final class KeysTests: XCTestCase {
  private var shortcuts: [KeyboardShortcut] {
    BrowserKey.allCases.map(\.shortcut) + BrowserKey.numbered.map(BrowserKey.shortcut(tab:))
  }

  func testNoTwoKeysShareAChord() {
    XCTAssertEqual(Set(shortcuts).count, shortcuts.count)
  }

  func testTypingIsLeftAlone() {
    for shortcut in shortcuts {
      XCTAssertFalse(shortcut.modifiers.isDisjoint(with: [.command, .control]))
      XCTAssertFalse(shortcut.modifiers == .command && "acvxzbiu".contains(shortcut.key.character))
    }
  }

  func testEveryKeyIsListedOnceAndNamed() {
    let listed = BrowserKey.page + BrowserKey.tab + [.lastTab] + BrowserKey.spaces + BrowserKey.library
    XCTAssertEqual(Set(listed), Set(BrowserKey.allCases))
    XCTAssertEqual(listed.count, BrowserKey.allCases.count)
    let strings = Strings()
    for key in listed { XCTAssertNotEqual(strings.t(key.title), key.title) }
  }
}
