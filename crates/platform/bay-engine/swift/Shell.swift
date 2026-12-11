import AppKit

/// What the files shared with the React Native app ask of its shell (packages/desktop/macos ShellModule.swift and
/// Windows.swift), answered from the GPUI app's own.
enum ShellModule {
  static func documentURL(_ name: String) throws -> URL {
    let dir: URL
    if let custom = ProcessInfo.processInfo.environment["BAY_DATA_DIR"] {
      dir = URL(fileURLWithPath: custom, isDirectory: true)
    } else {
      let base = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
      dir = base.appendingPathComponent(Bundle.main.bundleIdentifier ?? "Bay", isDirectory: true)
    }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir.appendingPathComponent((name as NSString).lastPathComponent)
  }
}

/// The browser windows by the store's ids (shell.mm makes them).
final class WindowManager {
  static let shared = WindowManager()

  var windows: [String: NSWindow] {
    var all: [String: NSWindow] = [:]
    for window in NSApp.windows { if let id = id(of: window) { all[id] = window } }
    return all
  }

  func id(of window: NSWindow?) -> String? { window.flatMap { BayShellWindowId($0) } }

  /// The view GPUI draws in, over Chrome's (NNChromeWindowHost embedRootView).
  func root(of window: NSWindow) -> NSView? { BayShellWindowRoot(window) }
}

/// A test instance (BAY_BACKGROUND=1) touches nothing outside its own windows: no file opened in another app, no
/// system panel, no drag, no notification. What it would have done goes to the log.
enum TestInstance {
  static let isOne = ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1"

  static func log(_ what: String) { NSLog("[Bay] test instance: would %@", what) }
}
