import AppKit

/// What import still needs from macOS directly: Dia's tabs over Apple events, opening Dia, and the privacy panes. The
/// rest of import runs in process (bay-app import::native). Background checks never send Apple events.
private enum ImportServices {
  static let env = ProcessInfo.processInfo.environment
  static let testing = env["BAY_BACKGROUND"] == "1"
  static let work = DispatchQueue(label: "bay.gpui.import", qos: .userInitiated)

  static func run(_ reply: @escaping MacServices.Reply, _ body: @escaping () throws -> Any?) {
    work.async {
      do { reply(try body()) }
      catch let error as DiaError { reply(["error": error.message, "code": error.code]) }
      catch { reply(["error": error.localizedDescription, "code": "unreadable"]) }
    }
  }
}

func registerImportServices() {
  MacServices.on("import.diaStatus") { args, reply in
    if let fixture = ImportServices.env["BAY_IMPORT_DIA_TABS"] {
      return reply(FileManager.default.fileExists(atPath: fixture) ? "granted" : "notRunning")
    }
    guard !ImportServices.testing else { return reply("notInstalled") }
    ImportServices.run(reply) { DiaAutomation.status(ask: args["ask"] as? Bool ?? false).rawValue }
  }
  MacServices.on("import.diaTabs") { _, reply in
    ImportServices.run(reply) {
      if let fixture = ImportServices.env["BAY_IMPORT_DIA_TABS"] {
        return try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: fixture)))
      }
      guard !ImportServices.testing else { throw DiaError.notRunning("No Dia fixture") }
      let result = DiaTabsImport.build(try DiaAppleEvents().windows())
      return try JSONSerialization.jsonObject(with: JSONEncoder().encode(result))
    }
  }
  MacServices.on("import.openDia") { _, reply in
    guard !ImportServices.testing else { return reply(false) }
    guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: DiaAutomation.bundleIdentifier) else { return reply(false) }
    let config = NSWorkspace.OpenConfiguration()
    config.activates = false
    NSWorkspace.shared.openApplication(at: app, configuration: config) { _, error in reply(error == nil) }
  }
  MacServices.on("import.settings") { args, reply in
    guard !ImportServices.testing else { return reply(false) }
    let pane = args["pane"] as? String == "automation" ? "Privacy_Automation" : "Privacy_AllFiles"
    reply(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)").map { NSWorkspace.shared.open($0) } ?? false)
  }
}
