import BayCore
import XCTest

@testable import Bay

final class PinnedRowsTests: XCTestCase {
  private func pin(_ id: String, in folder: String? = nil) -> PinnedSite {
    PinnedSite(
      id: id, url: "https://example.org/", title: id, favicon: nil, spaceId: "s", kind: .row,
      folderId: folder)
  }

  func testNoFoldersShowsOnlyLoosePins() {
    let pins = PinnedRows([pin("a"), pin("b", in: "missing"), pin("c")], folders: [])
    XCTAssertEqual(pins.loose.map(\.id), ["a", "c"])
    XCTAssertTrue(pins.folders.isEmpty)
  }

  func testSmallAndLargeFolderListsKeepPinOrderEmptyFoldersAndMoveIndices() {
    let rows = [
      pin("a", in: "z"), pin("b"), pin("c", in: "a"), pin("d", in: "missing"),
      pin("e", in: "z"), pin("f"), pin("g", in: "a"),
    ]
    for count in [3, 250] {
      let ids = ["a", "empty", "z"] + (3..<count).map { "folder-\($0)" }
      let folders = ids.map { BrowserFolder(id: $0, spaceId: "s", name: $0) }
      let pins = PinnedRows(rows, folders: folders)
      XCTAssertEqual(pins.loose.map(\.id), ["b", "f"])
      XCTAssertEqual(pins.folders.map(\.folder), folders)
      XCTAssertEqual(pins.folders.map(\.index), Array(folders.indices))
      XCTAssertEqual(
        pins.folders.prefix(3).map { $0.rows.map(\.id) }, [["c", "g"], [], ["a", "e"]])
      XCTAssertTrue(pins.folders.dropFirst(3).allSatisfy { $0.rows.isEmpty })
    }
  }
}
