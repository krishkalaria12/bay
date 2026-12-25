import BayCore
import XCTest

@testable import Bay

/// The arithmetic under the start page and the Library.
@MainActor
final class RoomsTests: XCTestCase {
  func testTheGreetingIsTheFirstThingToGo() {
    XCTAssertTrue(StartPage.greets(room: 400, greeting: 60, lists: 320))
    XCTAssertFalse(StartPage.greets(room: 400, greeting: 60, lists: 321))
  }

  func testAPushToTheRightClosesTheLibrary() {
    XCTAssertTrue(DrawerPull.closes(at: 120, velocity: 0, width: 330))
    XCTAssertFalse(DrawerPull.closes(at: 100, velocity: 0, width: 330))
    // Thrown, it needn't have come far; thrown back, it stays however far it was.
    XCTAssertTrue(DrawerPull.closes(at: 30, velocity: 1200, width: 330))
    XCTAssertFalse(DrawerPull.closes(at: 300, velocity: -400, width: 330))
  }

  func testAFolderCannotMoveIntoItself() {
    let folders = [("top", 0), ("a", 1), ("a1", 2), ("a2", 3), ("b", 1), ("b1", 2)].map { BookmarkFolderChoice(id: $0.0, title: $0.0, depth: UInt32($0.1)) }
    XCTAssertEqual(folderTargets(folders, moving: ["a"]).map(\.id), ["top", "b", "b1"])
    XCTAssertEqual(folderTargets(folders, moving: ["a2", "b"]).map(\.id), ["top", "a", "a1"])
    XCTAssertEqual(folderTargets(folders, moving: ["link"]).count, folders.count)
  }

  func testPickingARowAgainLetsItGoAndAnotherPartStartsFresh() {
    let library = LibraryState()
    library.pick("one")
    library.pick("two")
    library.pick("one")
    XCTAssertEqual(library.selected, ["two"])
    library.query = "news"
    library.part = .history
    XCTAssertNil(library.selected)
    XCTAssertEqual(library.query, "")
  }
}
