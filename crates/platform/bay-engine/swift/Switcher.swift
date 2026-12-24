import AppKit

/// ShellModule's switcher capture also covers native page views and the app's other windows.
func registerSwitcherServices() {
  var monitor: Any?
  func handle(_ event: NSEvent) -> NSEvent? {
    if event.type == .flagsChanged {
      if !event.modifierFlags.contains(.control) { MacServices.emit("switcher.input", "commit") }
      return event
    }
    guard event.type == .keyDown else {
      MacServices.emit("switcher.input", "cancel")
      return event
    }
    switch event.keyCode {
    case 53: MacServices.emit("switcher.input", "cancel")
    case 36, 76: MacServices.emit("switcher.input", "commit")
    case 124, 125: MacServices.emit("switcher.input", "next")
    case 123, 126: MacServices.emit("switcher.input", "previous")
    case 48 where event.modifierFlags.contains(.control): return event
    default: break
    }
    return nil
  }
  MacServices.on("switcher.capture") { args, reply in
    if let monitor { NSEvent.removeMonitor(monitor) }
    monitor = nil
    if args["enabled"] as? Bool == true {
      monitor = NSEvent.addLocalMonitorForEvents(
        matching: [.keyDown, .flagsChanged, .leftMouseUp, .rightMouseUp, .otherMouseUp], handler: handle
      )
    }
    reply(true)
  }
  MacServices.on("switcher.fixture") { args, reply in
    guard ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1", monitor != nil else { return reply(false) }
    let key = args["keyCode"] as? UInt16 ?? 0
    let flags: NSEvent.ModifierFlags = args["control"] as? Bool == true ? .control : []
    let event: NSEvent?
    switch args["type"] as? String {
    case "key":
      event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                              windowNumber: 0, context: nil, characters: "", charactersIgnoringModifiers: "",
                              isARepeat: false, keyCode: key)
    case "release":
      event = NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: [], timestamp: 0,
                              windowNumber: 0, context: nil, characters: "", charactersIgnoringModifiers: "",
                              isARepeat: false, keyCode: 59)
    default:
      event = NSEvent.mouseEvent(with: .leftMouseUp, location: .zero, modifierFlags: flags, timestamp: 0,
                                windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 0)
    }
    guard let event else { return reply(false) }
    reply(["propagate": handle(event) != nil])
  }
}
