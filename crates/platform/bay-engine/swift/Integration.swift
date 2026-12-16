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
    reply(["dockRepaired": !TestInstance.isOne && DockTile.update(add: false)])
  }
  MacServices.on("integration.publish") { args, reply in
    let scripts = args["scripts"] as? [String: Any] ?? [:]
    ShellScripting.setState(scripts)
    IntegrationStandIn.state = args
    if !TestInstance.isOne {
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
