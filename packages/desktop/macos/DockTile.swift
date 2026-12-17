import AppKit

enum DockTile {
  typealias Tile = [String: Any]
  private static let domain = "com.apple.dock" as CFString
  private static let key = "persistent-apps" as CFString

  private static var tiles: [Tile]? {
    CFPreferencesCopyAppValue(key, domain) as? [Tile]
  }

  private static func matches(_ tile: Tile, app: URL, identifier: String) -> Bool {
    guard let data = tile["tile-data"] as? Tile else { return false }
    if let id = data["bundle-identifier"] as? String, !id.isEmpty { return id == identifier }
    return location(tile) == app.standardizedFileURL.path
  }

  private static func location(_ tile: Tile) -> String? {
    let data = tile["tile-data"] as? Tile
    let file = (data?["file-data"] as? Tile)?["_CFURLString"] as? String
    return file.flatMap(URL.init(string:))?.standardizedFileURL.path
  }

  static var isInDock: Bool {
    guard let id = Bundle.main.bundleIdentifier else { return false }
    return tiles?.contains { matches($0, app: Bundle.main.bundleURL, identifier: id) } == true
  }

  // Keep the installed app's tile, including the Dock's bookmark and position. An intentional
  // second installation and development builds have their own tiles. Never touch recent-apps.
  static func reconciled(_ original: [Tile], app: URL, identifier: String, add: Bool,
                         exists: (String) -> Bool = FileManager.default.fileExists(atPath:)) -> [Tile]? {
    let path = app.standardizedFileURL.path
    let matching = original.indices.filter { matches(original[$0], app: app, identifier: identifier) }
    let current = matching.filter { location(original[$0]) == path }
    let stale = matching.filter { index in
      guard let saved = location(original[index]), saved != path else { return false }
      return !exists(saved)
    }
    if !current.isEmpty {
      let remove = Set(current.dropFirst() + stale)
      guard !remove.isEmpty else { return nil }
      return original.indices.filter { !remove.contains($0) }.map { original[$0] }
    }
    guard !stale.isEmpty || (add && matching.isEmpty) else { return nil }
    let first = stale.first ?? original.count
    var result = original
    for index in stale.reversed() { result.remove(at: index) }
    result.insert([
      "tile-type": "file-tile",
      "tile-data": [
        "bundle-identifier": identifier, "file-label": app.deletingPathExtension().lastPathComponent,
        "file-type": 41,
        "file-data": ["_CFURLString": app.absoluteString, "_CFURLStringType": 15],
      ] as Tile,
    ], at: first)
    return result
  }

  @discardableResult
  static func update(add: Bool) -> Bool {
    let app = Bundle.main.bundleURL
    guard let id = Bundle.main.bundleIdentifier,
          add || (id == "in.krishkalaria.bay" && app.path == "/Applications/Bay.app"),
          let original = tiles,
          let result = reconciled(original, app: app, identifier: id, add: add),
          let latest = tiles, (latest as NSArray).isEqual(to: original) else { return false }
    CFPreferencesSetAppValue(key, result as CFArray, domain)
    guard CFPreferencesAppSynchronize(domain) else { return false }
    // Only restart Dock for an explicit Add to Dock request. Background repairs take effect on its next launch.
    if add {
      let restart = Process()
      restart.executableURL = URL(fileURLWithPath: "/usr/bin/killall")
      restart.arguments = ["Dock"]
      try? restart.run()
    }
    return true
  }
}
