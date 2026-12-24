import AppKit

/// Reads display accessibility preferences without changing the system setting.
func registerAccessibilityServices() {
  MacServices.on("accessibility.start") { _, reply in
    AccessibilityPreferences.watch()
    reply(AccessibilityPreferences.read())
  }
}

private enum AccessibilityPreferences {
  static var observer: NSObjectProtocol?

  static func read() -> [String: Bool] {
    let workspace = NSWorkspace.shared
    return ["reduceMotion": workspace.accessibilityDisplayShouldReduceMotion,
            "increaseContrast": workspace.accessibilityDisplayShouldIncreaseContrast,
            "reduceTransparency": workspace.accessibilityDisplayShouldReduceTransparency]
  }

  static func watch() {
    guard observer == nil else { return }
    observer = NSWorkspace.shared.notificationCenter.addObserver(
      forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
    ) { _ in MacServices.emit("accessibility.changed", read()) }
  }
}
