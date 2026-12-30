import AppKit

/// The app's scripting objects, exposed by the GPUI application delegate.
@objc(BayScripting)
public final class BayScripting: NSObject {
  @objc public static func handles(_ key: String) -> Bool { ShellScripting.handles(key) }
  @objc public static var windows: [NSObject] { ShellScripting.windows }
  @objc public static var profiles: [NSObject] { ShellScripting.profiles }
  @objc public static var scriptVersion: String { ShellScripting.version }
}

func registerIntegrationServices() {
  MacServices.on("integration.start") { _, reply in
    ShellScripting.send = { MacServices.emit("integration.command", $0) }
    ShellScripting.requestState = { MacServices.emit("integration.readScripts") }
    reply(["dockRepaired": !TestInstance.isOne && DockTile.update(add: false)])
  }
  MacServices.on("integration.scripts") { args, reply in
    ShellScripting.setState(args)
    if TestInstance.isOne { IntegrationStandIn.state["scripts"] = args }
    reply(true)
  }
  MacServices.on("integration.invalidateScripts") { _, reply in
    ShellScripting.invalidateState()
    if TestInstance.isOne { IntegrationStandIn.state["scripts"] = nil }
    reply(true)
  }
  MacServices.on("integration.publish") { args, reply in
    BayDockMenu.shared.update(args)
    if TestInstance.isOne {
      IntegrationStandIn.state = args
    } else {
      for activity in args["activities"] as? [[String: Any]] ?? [] {
        guard let id = activity["windowId"] as? String, let window = WindowManager.shared.windows[id] else { continue }
        WindowActivity.set(window, url: activity["url"] as? String, title: activity["title"] as? String)
      }
    }
    reply(true)
  }
  MacServices.on("integration.reply") { args, reply in
    let id = args["id"] as? String ?? ""
    ShellScripting.reply(id, result: args["result"], error: args["error"] as? String)
    if TestInstance.isOne { IntegrationStandIn.replies[id] = args }
    reply(true)
  }
  MacServices.on("integration.inspect") { _, reply in
    guard TestInstance.isOne else { return reply(nil) }
    reply([
      "state": IntegrationStandIn.state, "replies": IntegrationStandIn.replies,
      "nativeWindows": BayScripting.windows.map { $0.value(forKey: "uniqueID") as? String ?? "" },
      "nativeProfiles": BayScripting.profiles.map { $0.value(forKey: "uniqueID") as? String ?? "" },
      "version": BayScripting.scriptVersion,
    ])
  }
  MacServices.on("integration.iconChanged") { args, reply in
    guard !TestInstance.isOne, let id = args["icon"] as? String, let bundle = Bundle.main.bundleIdentifier else { return reply(false) }
    DistributedNotificationCenter.default().postNotificationName(
      .init("\(bundle).AppIconChanged"), object: nil, userInfo: ["icon": id], deliverImmediately: true)
    reply(true)
  }
}

private enum IntegrationStandIn {
  static var state: [String: Any] = [:]
  static var replies: [String: Any] = [:]
}

/// Only browser windows belong here. Little Bay keeps its own Show/Hide action.
@objc(BayDockMenu)
public final class BayDockMenu: NSObject {
  static let shared = BayDockMenu()
  private var entries: [[String: String]] = []

  func update(_ args: [String: Any]) {
    entries = args["dockWindows"] as? [[String: String]] ?? []
    guard !TestInstance.isOne else { return }
    let count = entries.count
    let label = args["dockWindowCount"] as? Bool == true && count > 0 ? String(count) : nil
    if NSApp.dockTile.badgeLabel != label { NSApp.dockTile.badgeLabel = label }
  }

  @objc public static func menu() -> NSMenu {
    let menu = NSMenu()
    for (name, command) in [("New Window", "newWindow"), ("New Incognito Window", "newIncognitoWindow")] {
      let item = menu.addItem(withTitle: name, action: #selector(create(_:)), keyEquivalent: "")
      item.target = shared
      item.representedObject = command
    }
    let windows = WindowManager.shared.windows
    let list = NSMenu()
    for entry in shared.entries {
      guard let id = entry["id"], let window = windows[id], let title = entry["title"] else { continue }
      let item = list.addItem(withTitle: title, action: #selector(selectWindow(_:)), keyEquivalent: "")
      item.target = shared
      item.representedObject = id
      if window.isMainWindow { item.state = .on }
      if window.isMiniaturized { item.image = NSImage(systemSymbolName: "minus.square", accessibilityDescription: "Minimized") }
    }
    if list.numberOfItems > 0 {
      menu.addItem(.separator())
      menu.addItem(withTitle: "Open Windows (\(list.numberOfItems))", action: nil, keyEquivalent: "").submenu = list
      menu.addItem(withTitle: "Show All Bay Windows", action: #selector(showAll), keyEquivalent: "").target = shared
    }
    return menu
  }

  @objc private func create(_ sender: NSMenuItem) {
    guard let command = sender.representedObject as? String else { return }
    guard !TestInstance.isOne else { return }
    NSApp.activate()
    MacServices.emit("integration.dock", ["command": command])
  }

  @objc private func selectWindow(_ sender: NSMenuItem) {
    guard let id = sender.representedObject as? String, let window = WindowManager.shared.windows[id] else { return }
    guard !TestInstance.isOne else { return }
    NSApp.activate()
    if window.isMiniaturized { window.deminiaturize(nil) }
    window.makeKeyAndOrderFront(nil)
    MacServices.emit("integration.dock", ["command": "selected"])
  }

  @objc private func showAll() {
    guard !TestInstance.isOne else { return }
    NSApp.activate()
    let windows = WindowManager.shared.windows
    let current = NSApp.mainWindow
    for entry in entries.reversed() {
      guard let id = entry["id"], let window = windows[id] else { continue }
      if window.isMiniaturized { window.deminiaturize(nil) }
      window.orderFront(nil)
    }
    current?.makeKeyAndOrderFront(nil)
    MacServices.emit("integration.dock", ["command": "showAll"])
  }
}
