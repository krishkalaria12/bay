import Foundation

/// No browsing addresses, session ids or credentials cross the extension boundary.
struct TabSnapshot: Codable, Equatable {
  struct Row: Codable, Equatable, Identifiable {
    let id: String
    let title: String
    let detail: String
  }

  struct Group: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let seen: Date
    let rows: [Row]
  }

  static let kind = "BaySyncedTabs"
  let groups: [Group]?
  let off: String
  let empty: String
  let unavailable: String

  static func groupIdentifier(for bundleID: String) -> String {
    var id = bundleID
    if id.hasSuffix(".widgets") { id.removeLast(".widgets".count) }
    return "group.\(id).widgets"
  }

  static var file: URL? {
    guard let id = Bundle.main.bundleIdentifier else { return nil }
    return FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: groupIdentifier(for: id))?
      .appendingPathComponent("tabs.json")
  }

  static func read() -> Self? {
    guard let file, let data = try? Data(contentsOf: file) else { return nil }
    return try? JSONDecoder().decode(Self.self, from: data)
  }

  /// Never silently reassign a widget whose chosen device or Space disappeared.
  func group(_ selected: String?) -> Group? {
    guard let selected else { return groups?.first }
    return groups?.first { $0.id == selected }
  }

  /// WidgetKit can keep timeline entries after the extension exits. Include only what this
  /// particular widget renders, never other devices' titles or another Space's rows.
  enum Display: Equatable {
    case tabs(Group)
    case action(title: String, path: String)
  }

  func display(_ selected: String?) -> Display {
    guard groups != nil else { return .action(title: off, path: "enable") }
    guard let group = group(selected) else { return .action(title: unavailable, path: "devices") }
    guard !group.rows.isEmpty else { return .action(title: empty, path: "refresh") }
    return .tabs(group)
  }
}
