import AppKit

/// Chrome's revisioned strip transactions, enriched with GPUI's window ids.
func registerTabStripServices() {
  func withWindowIds(_ transaction: [String: Any]) -> [String: Any] {
    var transaction = transaction
    if let strips = transaction["strips"] as? [[String: Any]] {
      transaction["strips"] = strips.map { strip -> [String: Any] in
        var strip = strip
        if let number = strip["window"] as? Int,
           let window = NSApp.windows.first(where: { $0.windowNumber == number }),
           let id = BayShellWindowId(window) {
          strip["appWindow"] = id
        }
        return strip
      }
    }
    return transaction
  }
  NNCoreTabStrip.setHandler { MacServices.emit("engine.tabStrip", withWindowIds($0)) }
  MacServices.on("engine.tabStrips") { _, reply in reply(withWindowIds(NNCoreTabStrip.allStrips)) }
  MacServices.on("engine.tabStripCommand") { args, reply in
    guard let id = args["id"] as? Int, let command = args["command"] as? [String: Any] else { return reply(false) }
    NNCoreTabStrip.command(id, command: command)
    reply(true)
  }
}
