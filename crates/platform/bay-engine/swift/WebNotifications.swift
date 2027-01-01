import AppKit

/// The app's notifications through macOS (NotificationHub, packages/desktop/macos/Notifications.swift): posting, taking
/// down, the permission, and what the user did with one ("notifications.response"). A test instance has a stand-in that
/// writes down what it would do instead of posting or asking.
func registerNotificationServices() {
  MacServices.on(.notificationsStart) { _, reply in
    if TestInstance.isOne { return reply(true) }
    let hub = NotificationHub.shared
    hub.install()
    hub.onResponse = { id, action, info in
      var response = info
      response["id"] = id
      response["action"] = action
      MacServices.emit(.notificationsResponse, response)
    }
    hub.flushPending()
    reply(true)
  }
  MacServices.on(.notificationsPermission) { _, reply in
    if TestInstance.isOne { return reply(NotificationStandIn.permission) }
    NotificationHub.shared.permission { reply($0) }
  }
  MacServices.on(.notificationsRequest) { _, reply in
    if TestInstance.isOne {
      NotificationStandIn.note("ask macOS for permission to notify")
      return reply(NotificationStandIn.permission == "granted")
    }
    NotificationHub.shared.requestPermission { reply($0) }
  }
  MacServices.on(.notificationsPost) { args, reply in
    if TestInstance.isOne {
      NotificationStandIn.note("post \(args["id"] as? String ?? "") \"\(args["title"] as? String ?? "")\"", args)
      return reply(args["id"])
    }
    NotificationHub.shared.post(args) { reply($0) }
  }
  MacServices.on(.notificationsRemove) { args, reply in
    let ids = args["ids"] as? [String] ?? []
    if TestInstance.isOne {
      NotificationStandIn.note("remove \(ids.joined(separator: ", "))")
      return reply(nil)
    }
    NotificationHub.shared.remove(ids)
    reply(nil)
  }
  MacServices.on(.notificationsOpenSettings) { _, reply in
    let address = "x-apple.systempreferences:com.apple.preference.notifications?id=\(Bundle.main.bundleIdentifier ?? "")"
    if TestInstance.isOne {
      NotificationStandIn.note("open \(address)")
      return reply(false)
    }
    reply(URL(string: address).map { NSWorkspace.shared.open($0) } ?? false)
  }
  // What the stand-in did, for the harness.
  MacServices.on(.notificationsStandIn) { _, reply in reply(NotificationStandIn.log) }
}

/// A test instance's notifications: written down, never posted. BAY_DEV_NOTIFICATION_PERMISSION sets the permission
/// it reports ("granted" when unset).
enum NotificationStandIn {
  static let permission = ProcessInfo.processInfo.environment["BAY_DEV_NOTIFICATION_PERMISSION"] ?? "granted"
  static var log: [[String: Any]] = []

  static func note(_ what: String, _ options: [String: Any] = [:]) {
    TestInstance.log(what)
    log.append(["what": what, "options": options])
  }
}
