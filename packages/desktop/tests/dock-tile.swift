// swiftc packages/desktop/{macos/DockTile,tests/dock-tile}.swift -o /tmp/bay-dock-test && /tmp/bay-dock-test
import Foundation

@main
enum DockTileTests {
  static func main() {
    let app = URL(fileURLWithPath: "/Applications/Bay.app", isDirectory: true)
    let id = "in.krishkalaria.bay"
    func tile(_ path: String, _ bundle: String) -> DockTile.Tile {
      ["tile-data": ["bundle-identifier": bundle, "file-data": ["_CFURLString": path]] as DockTile.Tile]
    }
    let installed = tile(app.absoluteString, id)
    let old = tile("file:///Volumes/Bay/Bay.app", id)
    let dev = tile("file:///tmp/Bay%20GPUI.app", id + ".gpui")
    let other = tile("file:///Applications/Other.app", "other")
    func plan(_ tiles: [DockTile.Tile], add: Bool = false) -> [DockTile.Tile]? {
      DockTile.reconciled(tiles, app: app, identifier: id, add: add, exists: { $0 == app.path })
    }
    precondition(plan([dev, other]) == nil)
    precondition(plan([installed, dev], add: true) == nil)
    precondition(plan([other], add: true)?.count == 2)
    let cleaned = plan([old, other, installed, dev, installed])!
    precondition((cleaned as NSArray).isEqual(to: [other, installed, dev]))
    let repaired = plan([other, old, dev])!
    precondition(plan(repaired) == nil && repaired.count == 3)
    precondition((repaired[0] as NSDictionary).isEqual(to: other))
    precondition((repaired[2] as NSDictionary).isEqual(to: dev))
    precondition(DockTile.reconciled([installed, old], app: app, identifier: id, add: false, exists: { _ in true }) == nil)
  }
}
