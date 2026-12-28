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
    try readsAgainAfterATabMoved()
    print("Dia tabs: \(result.profiles.count) profiles, \(result.skipped) skipped, \(result.duplicates) duplicates")
  }

  static func readsAgainAfterATabMoved() throws {
    let dia = MovingDia()
    let tabs = try dia.windows()[0].profiles[0].tabs
    precondition(tabs.map(\.title) == ["B", "A"] && tabs.map(\.url) == ["https://b.example/", "https://a.example/"],
                 "a title stays with its own address")
  }
}

/// One window of two tabs, which trade places once their titles have been read.
final class MovingDia: DiaAppleEvents {
  private var order = ["A", "B"]
  private var moved = false

  override func get(_ property: FourCharCode, of container: NSAppleEventDescriptor) throws -> [NSAppleEventDescriptor] {
    let isTabs = container.forKeyword(fourCC("want"))?.typeCodeValue == Code.tab
    let isProfiles = container.forKeyword(fourCC("want"))?.typeCodeValue == Code.profile
    func value(_ name: String) -> NSAppleEventDescriptor {
      switch property {
      case Code.index: NSAppleEventDescriptor(int32: 1)
      case Code.isPinned, Code.isFocused: NSAppleEventDescriptor(boolean: false)
      case Code.url: NSAppleEventDescriptor(string: "https://\(name.lowercased()).example/")
      default: NSAppleEventDescriptor(string: name)
      }
    }
    func list(_ items: [NSAppleEventDescriptor]) -> NSAppleEventDescriptor {
      let list = NSAppleEventDescriptor.list()
      for item in items { list.insert(item, at: 0) }
      return list
    }
    guard isTabs else { return isProfiles ? [list([value("Work")])] : [value("Window")] }
    let answer = [list([list(order.map(value))])]
    if property == Code.name, !moved {
      moved = true
      order.reverse()
    }
    return answer
  }
}
