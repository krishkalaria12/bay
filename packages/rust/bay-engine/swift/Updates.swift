import AppKit

/// The same Sparkle updater as the React Native host; background fixtures never reach it.
func registerUpdaterServices() {
  MacServices.on("updater.state") { _, reply in reply(UpdaterServices.state) }
  MacServices.on("updater.start") { _, reply in
    if !TestInstance.isOne { UpdaterServices.start() }
    reply(UpdaterServices.state)
  }
  MacServices.on("updater.action") { args, reply in
    if TestInstance.isOne {
      UpdaterFixture.act(args)
    } else {
      let updater = AppUpdater.shared
      switch args["action"] as? String {
      case "check": updater.checkForUpdates(nil)
      case "installPending": updater.installPendingUpdate()
      case "automaticChecks": updater.setAutomaticChecks(args["on"] as? Bool ?? false)
      case "automaticDownloads": updater.setAutomaticDownloads(args["on"] as? Bool ?? false)
      case "channel": updater.setChannel(args["channel"] as? String ?? "")
      default: break
      }
    }
    reply(UpdaterServices.state)
  }
  MacServices.on("updater.lastCheck") { args, reply in
    guard let timestamp = args["date"] as? Double, timestamp.isFinite else { return reply(nil) }
    let date = Date(timeIntervalSince1970: timestamp / 1000)
    let formatter = DateFormatter()
    formatter.dateStyle = .medium
    formatter.timeStyle = .none
    let day = formatter.string(from: date)
    formatter.dateStyle = .none
    formatter.timeStyle = .short
    reply("Last checked \(day), \(formatter.string(from: date)).")
  }
  MacServices.on("updater.fixture") { args, reply in
    guard TestInstance.isOne, let state = args["state"] as? [String: Any] else { return reply(nil) }
    UpdaterFixture.state = UpdaterFixture.base.merging(state) { _, new in new }
    UpdaterFixture.actions = []
    MacServices.emit("updater.changed", UpdaterFixture.state)
    reply(UpdaterFixture.state)
  }
  MacServices.on("updater.actions") { _, reply in reply(TestInstance.isOne ? UpdaterFixture.actions : nil) }
}

private enum UpdaterServices {
  static var observers: [NSObjectProtocol] = []
  static var started = false
  static var state: [String: Any] { TestInstance.isOne ? UpdaterFixture.state : AppUpdater.shared.state }

  static func start() {
    guard !started else { return }
    started = true
    let updater = AppUpdater.shared
    updater.onPendingChange = { _ in MacServices.emit("updater.changed", state) }
    updater.observeState { MacServices.emit("updater.changed", state) }
    OpenURLInbox.deliver = { batch in MacServices.emit("updater.openUrls", ["urls": batch.urls]) }
    updater.start()
    observers.append(NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
      MacServices.emit("updater.changed", state)
    })
  }
}

private enum UpdaterFixture {
  static var base: [String: Any] { [
    "available": true, "configured": false, "automaticChecks": false, "automaticDownloads": false,
    "canCheck": false, "sessionInProgress": false, "channel": "stable",
    "version": Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0",
  ] }
  static var state = base
  static var actions: [[String: Any]] = []

  static func act(_ args: [String: Any]) {
    actions.append(args)
    switch args["action"] as? String {
    case "automaticChecks": state["automaticChecks"] = args["on"] as? Bool ?? false
    case "automaticDownloads": state["automaticDownloads"] = args["on"] as? Bool ?? false
    case "channel":
      let busy = state["sessionInProgress"] as? Bool == true || (state["pending"] as? [String: Any])?["ready"] as? Bool == true
      if !busy, let channel = args["channel"] as? String, ["stable", "nightly"].contains(channel) {
        state["channel"] = channel
        state["pending"] = nil
      }
    default: break
    }
    MacServices.emit("updater.changed", state)
  }
}
