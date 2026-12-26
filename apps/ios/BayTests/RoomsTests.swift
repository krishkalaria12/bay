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

  func testBookmarkMovesKeepSelectionOrderAndSkipRejectedMoves() throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = BrowserStore.open(documentsDir: directory.path, newTabId: "tab", now: 0)
    let space = store.activeSpaceId()
    let tree: [String: BookmarkNode] = [
      bookmarksRoot: .folder(id: bookmarksRoot, parentId: nil, title: "", children: ["a", "b", "folder"], addedAt: 0),
      "a": .url(id: "a", parentId: bookmarksRoot, title: "A", url: "https://example.org/a", addedAt: 0),
      "b": .url(id: "b", parentId: bookmarksRoot, title: "B", url: "https://example.org/b", addedAt: 0),
      "folder": .folder(id: "folder", parentId: bookmarksRoot, title: "Folder", children: [], addedAt: 0),
    ]
    XCTAssertTrue(store.dispatch(action: .replaceBookmarks(bookmarks: tree)))
    let revision = store.revision()
    XCTAssertTrue(store.moveBookmarks(["b", "folder", "a", "missing"], to: "folder", spaceId: space))
    XCTAssertEqual(store.bookmarks(spaceId: space)["folder"],
      .folder(id: "folder", parentId: bookmarksRoot, title: "Folder", children: ["b", "a"], addedAt: 0))
    XCTAssertFalse(store.moveBookmarks(["folder", "a"], to: "folder", spaceId: space))
    XCTAssertFalse(store.moveBookmarks([], to: "folder", spaceId: space))
    XCTAssertEqual(store.revision(), revision + 2)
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
