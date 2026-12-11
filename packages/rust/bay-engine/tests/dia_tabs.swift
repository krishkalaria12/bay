import Foundation

// Compiled with swift/Dia.swift: Dia's windows, as its Apple events give them, read into the import's tabs.
@main
struct DiaTabsTests {
  static func main() throws {
    let fixture = URL(fileURLWithPath: CommandLine.arguments[1])
    let windows = try JSONDecoder().decode([DiaScript.Window].self, from: Data(contentsOf: fixture))
    let result = DiaTabsImport.build(windows)
    precondition(result.windowCount == windows.count)
    precondition(result.profiles.map(\.index) == result.profiles.map(\.index).sorted(), "profiles keep Dia's order")
    for profile in result.profiles {
      let urls = (profile.pinned + profile.tabs).map(\.url)
      precondition(urls.allSatisfy { $0.hasPrefix("http") }, "only web pages import")
      let keys = urls.compactMap(DiaTabsImport.dedupeKey)
      precondition(Set(keys).count == keys.count, "a page imports once per profile")
      precondition(profile.pinned.allSatisfy(\.pinned) && !profile.tabs.contains(where: \.pinned))
    }
    precondition(result.skipped > 0 && result.duplicates > 0)
    let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(result)) as? [String: Any]
    let tab = ((encoded?["profiles"] as? [[String: Any]])?.first?["pinned"] as? [[String: Any]])?.first
    precondition(Set(tab?.keys.map { $0 } ?? []) == ["url", "title", "pinned", "windowIndex", "active"])
    print("Dia tabs: \(result.profiles.count) profiles, \(result.skipped) skipped, \(result.duplicates) duplicates")
  }
}
