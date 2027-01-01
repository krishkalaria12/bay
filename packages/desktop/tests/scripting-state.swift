// swiftc packages/desktop/{macos/Scripting,tests/scripting-state}.swift crates/platform/bay-engine/swift/{Services,ServiceNames.g,Integration}.swift -o target/scripting-test && target/scripting-test
import AppKit

// Run the production service bridge without starting the app or touching the Dock.
enum TestInstance { static let isOne = true }
enum DockTile { static func update(add: Bool) -> Bool { fatalError() } }
enum WindowActivity { static func set(_ window: NSWindow, url: String?, title: String?) { fatalError() } }
struct WindowManager {
  static let shared = WindowManager()
  let windows: [String: NSWindow] = [:]
  func id(of window: NSWindow) -> String? { nil }
}
func registerMacServices() { registerIntegrationServices() }
func NNTryCatch(_ body: () -> Void) -> String? { body(); return nil }

@main
enum ScriptingTests {
  static var reads = 0
  static var generation = 0
  static func call(_ name: String, _ args: [String: Any] = [:]) {
    let json = try! JSONSerialization.data(withJSONObject: args)
    baySwiftCall(name, String(decoding: json, as: UTF8.self), { _, _ in }, nil)
  }

  static func read(_ name: String) {
    precondition(name == "integration.readScripts")
    reads += 1
    let ids = generation == 1 ? ["b", "a"] : ["a", "b"]
    let tabs = ids.map { ["id": $0, "title": "\($0)-\(generation)", "url": "https://\($0).example/"] }
    call("integration.scripts", [
      "windows": generation == 2 ? [] : [["id": "w", "incognito": true, "tabs": tabs, "activeTabId": "a"]],
      "profiles": [["id": "p", "name": "Profile \(generation)"]],
    ])
  }

  static func main() {
    baySwiftSetEventHandler { name, _ in ScriptingTests.read(String(cString: name!)) }
    call("integration.start")
    for i in 0..<10 {
      call("integration.publish", ["dockWindows": [["id": "w", "title": "\(i)"]]])
    }
    precondition(reads == 0)
    let profile = BayScripting.profiles.first as! ScriptProfile
    let window = ScriptWindow(id: "w")
    let tab = window.activeTab!
    precondition(window.incognito && window.activeProfile == nil)
    precondition(tab.title == "a-0" && tab.scriptURL == "https://a.example/")
    precondition(window.activeTabIndex == 1 && window.appleScriptTabs.map(\.uniqueID) == ["a", "b"])
    precondition(profile.name == "Profile 0" && reads == 1)
    generation = 1
    call("integration.invalidateScripts")
    call("integration.invalidateScripts")
    precondition(reads == 1)
    precondition(tab.title == "a-1" && window.activeTabIndex == 2)
    precondition(window.appleScriptTabs.map(\.uniqueID) == ["b", "a"])
    precondition(profile.name == "Profile 1" && reads == 2)
    generation = 2
    call("integration.invalidateScripts")
    precondition(profile.name == "Profile 2")
    precondition(tab.scriptURL.isEmpty && window.appleScriptTabs.isEmpty && reads == 3)
    // A command's reply can already have supplied the new state before Cocoa resolves its specifier.
    call("integration.scripts", ["windows": [["id": "w", "tabs": [["id": "new"]]]]])
    precondition(window.valueInAppleScriptTabsWithUniqueID("new") != nil && reads == 3)
    print("PASS: idle publication, lazy reads, invalidation, ordering, close and command replies")
  }
}
