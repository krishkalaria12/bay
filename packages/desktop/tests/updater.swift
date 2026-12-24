
// Only the app's isolation and URL routing bridges are stubbed. The updater and Sparkle are real.
func NNIsolatedDataDirectory() -> String? { nil }
enum OpenURLInbox {
  static func receive(_ urls: [URL]) {}
}

func expect(_ condition: @autoclosure () -> Bool, _ message: String) {
  guard condition() else { fatalError(message) }
}

_ = NSApplication.shared
let defaults = UserDefaults.standard
let originalChannel = defaults.object(forKey: "NNUpdateChannel")
defer {
  if let originalChannel {
    defaults.set(originalChannel, forKey: "NNUpdateChannel")
  } else {
    defaults.removeObject(forKey: "NNUpdateChannel")
  }
}

let updater = AppUpdater()
let controller = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: nil, userDriverDelegate: nil)
let item = SUAppcastItem(dictionary: [
  "sparkle:version": "42.2",
  "sparkle:shortVersionString": "1.5.3-nightly.2",
  "enclosure": ["url": "https://example.invalid/Bay.zip", "sparkle:version": "42.2"],
])!

updater.setChannel("nightly")
expect(updater.channel == "nightly", "An idle updater can switch channels")
updater.setChannel("invalid")
expect(updater.channel == "nightly", "Invalid channels are ignored")

var installed = false
_ = updater.updater(controller.updater, willInstallUpdateOnQuit: item, immediateInstallationBlock: { installed = true })
updater.setChannel("stable")
expect(updater.channel == "nightly", "A downloaded nightly prevents switching to Stable until installation finishes")
expect(updater.pending?["ready"] as? Bool == true, "A rejected channel change preserves the pending update")
updater.installPendingUpdate()
expect(installed, "The existing pending update can still install")

updater.updaterDidNotFindUpdate(controller.updater)
updater.setChannel("stable")
expect(updater.channel == "stable", "The channel can change after the pending update clears")
expect(updater.allowedChannels(for: controller.updater).isEmpty, "Stable excludes nightly appcast items")
updater.setChannel("nightly")
expect(updater.allowedChannels(for: controller.updater) == ["nightly"], "Nightly permits nightly appcast items")

let bay = "https://baybrowser.in/appcast.xml"
let other = "https://example.invalid/appcast.xml"
let local = "http://127.0.0.1:9462/appcast.xml"
func feed(_ environment: String? = nil, _ preference: String? = nil, isolated: Bool = false, background: Bool = false, plist: String? = bay) -> String? {
  AppUpdater.feed(environment: environment, preference: preference, isolated: isolated, background: background, plist: plist)
}
expect(feed() == bay, "A normal copy reads its own feed")
expect(feed(other, other) == bay, "A normal copy ignores both overrides")
expect(feed(local, local) == bay, "A normal copy ignores a local feed")
expect(feed(plist: "http://baybrowser.in/appcast.xml") == nil, "A normal copy needs https")
expect(feed(plist: local) == nil, "A normal copy needs https on this Mac too")
expect(feed(plist: nil) == nil && feed(plist: "") == nil, "No feed, no checks")
expect(feed(other, background: true)?.hasPrefix("https://github.com/krishkalaria12/bay/releases/latest/") == true, "A background copy reads the release's feed")
expect(feed(isolated: true) == nil, "A test copy checks nothing by default")
expect(feed(isolated: true, background: true) == nil, "Nor does one in the background")
expect(feed(other, isolated: true) == other && feed(nil, other, isolated: true) == other, "A test copy takes either override")
expect(feed(local, other, isolated: true, background: true) == local, "The environment comes first")
for address in ["http://localhost:8000/a.xml", "http://LOCALHOST/a.xml", "http://[::1]:8000/a.xml", local] {
  expect(feed(address, isolated: true) == address, "A test copy may read \(address)")
}
for address in ["http://example.invalid/a.xml", "http://localhost@example.invalid/a.xml", "http://127.0.0.1.example.invalid/a.xml", "file:///tmp/a.xml", "localhost/a.xml", ""] {
  expect(feed(address, isolated: true) == nil, "A test copy refuses \(address)")
}
print("PASS: channel selection, pending-install guard, Sparkle channel filtering, and the choice of feed")
