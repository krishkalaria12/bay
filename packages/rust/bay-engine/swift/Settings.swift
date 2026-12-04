import Foundation

/// Settings follows blocker changes made from any window.
func registerSettingsServices() {
  MacServices.on("settings.watch") { _, reply in
    SettingsChanges.watch()
    reply(true)
  }
}

private enum SettingsChanges {
  static var observer: NSObjectProtocol?

  static func watch() {
    guard observer == nil else { return }
    observer = NotificationCenter.default.addObserver(forName: .NNCoreContentBlockerChanged, object: nil, queue: .main) { _ in
      MacServices.emit("settings.blockerChanged")
    }
  }
}
