import AppKit

/// OS adapters shared with the React app. Background checks only read fixture roots and never ask the Keychain or
/// send Apple events. Cookie values and card numbers stay in the native vault.
private enum ImportServices {
  static let env = ProcessInfo.processInfo.environment
  static let testing = env["BAY_BACKGROUND"] == "1"
  static var sessions: [String: ImportSession] = [:] // main thread only; workers capture an existing session
  static let work = DispatchQueue(label: "bay.gpui.import", qos: .userInitiated)

  static func session(_ args: [String: Any]) -> ImportSession? { sessions[args["job"] as? String ?? ""] }

  static var safariHome: URL? {
    if let home = env["BAY_IMPORT_SAFARI_HOME"] { return URL(fileURLWithPath: home, isDirectory: true) }
    if let root = env["BAY_IMPORT_ROOT"] {
      return URL(fileURLWithPath: root).deletingLastPathComponent().deletingLastPathComponent()
    }
    return testing ? nil : FileManager.default.homeDirectoryForCurrentUser
  }

  static func json<T: Encodable>(_ value: T) throws -> Any {
    try JSONSerialization.jsonObject(with: JSONEncoder().encode(value), options: [.fragmentsAllowed])
  }

  static func run(_ reply: @escaping MacServices.Reply, _ body: @escaping () throws -> Any?) {
    work.async {
      do { reply(try body()) }
      catch let error as ImportError { reply(["error": error.description, "code": error.code]) }
      catch { reply(["error": error.localizedDescription, "code": "unreadable"]) }
    }
  }
}

func registerImportServices() {
  MacServices.on("import.begin") { args, reply in
    guard let id = args["job"] as? String, !id.isEmpty, ImportServices.sessions[id] == nil else { return reply(false) }
    let root = ImportServices.env["BAY_IMPORT_ROOT"].map { URL(fileURLWithPath: $0, isDirectory: true) }
      ?? (ImportServices.testing ? nil : FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first)
    let importer = root.map { Importer(discovery: BrowserDiscovery(applicationSupport: $0)) }
    ImportServices.sessions[id] = ImportSession(importer: importer)
    reply(true)
  }
  MacServices.on("import.unlock") { args, reply in
    guard let session = ImportServices.session(args), let importer = session.importer else { return reply(["error": "Import ended", "code": "cancelled"]) }
    ImportServices.run(reply) {
      try session.cancellation.check()
      if ImportServices.testing, let ms = ImportServices.env["BAY_IMPORT_TEST_UNLOCK_DELAY_MS"].flatMap(Double.init) {
        Thread.sleep(forTimeInterval: min(5, max(0, ms / 1000)))
      }
      try session.cancellation.check()
      let secret: Importer.SecretProvider = { service, account in
        if let fixed = ImportServices.env["BAY_IMPORT_TEST_SECRET"] { return Data(fixed.utf8) }
        guard !ImportServices.testing else { throw ImportError.locked("No fixture keychain secret") }
        return try SafeStorageKeychain.secret(service: service, account: account)
      }
      try importer.unlock(browserId: args["browser"] as? String ?? "",
                          primaryPassword: args["password"] as? String ?? "", secret: secret)
      try session.cancellation.check()
      return ["unlocked": true]
    }
  }
  MacServices.on("import.read") { args, reply in
    guard let session = ImportServices.session(args), let importer = session.importer else { return reply(["error": "Import ended", "code": "cancelled"]) }
    ImportServices.run(reply) {
      try session.cancellation.check()
      let kinds = (args["kinds"] as? [String] ?? []).compactMap(ImportKind.init(rawValue:))
      var result = try importer.importData(browserId: args["browser"] as? String ?? "",
                                           profileId: args["profile"] as? String ?? "", kinds: kinds,
                                           options: .init(spaceIds: (args["spaces"] as? [String]).map(Set.init)),
                                           cancellation: session.cancellation)
      result.vaultToken = try session.keep(cookies: result.cookies, addresses: result.addresses, cards: result.cards)
      return try ImportServices.json(result)
    }
  }
  MacServices.on("import.write") { args, reply in
    guard let session = ImportServices.session(args), let entry = session.take(args["token"] as? String ?? "") else {
      return reply(["error": "Import ended", "code": "cancelled"])
    }
    Task { @MainActor in
      do {
        try session.cancellation.check()
        let text = await ImportWriter.write(entry, profile: args["profile"] as? String ?? "",
                                            kinds: Set(args["kinds"] as? [String] ?? []), cancellation: session.cancellation)
        var result = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
        result["token"] = try session.keep(cookies: entry.cookies, addresses: entry.addresses, cards: entry.cards)
        reply(result)
      } catch { reply(["error": "Import ended", "code": "cancelled"]) }
    }
  }
  MacServices.on("import.extension") { args, reply in
    guard let session = ImportServices.session(args), let importer = session.importer else { return reply(["error": "Import ended", "code": "cancelled"]) }
    Task { @MainActor in
      do {
        try session.cancellation.check()
        let result = try await ExtensionImportWriter.write(importer: importer,
          browserId: args["browser"] as? String ?? "", sourceProfile: args["source"] as? String ?? "",
          id: args["id"] as? String ?? "", profile: args["profile"] as? String ?? "")
        try session.cancellation.check()
        reply(try ImportServices.json(result))
      } catch let error as ImportError { reply(["error": error.description, "code": error.code]) }
      catch { reply(["error": error.localizedDescription]) }
    }
  }
  MacServices.on("import.forget") { args, reply in
    ImportServices.sessions.removeValue(forKey: args["job"] as? String ?? "")?.end()
    reply(true)
  }
  MacServices.on("import.safariAccess") { _, reply in
    reply(ImportServices.safariHome.map { SafariDirect.hasAccess(home: $0) } ?? false)
  }
  MacServices.on("import.safari") { args, reply in
    guard let session = ImportServices.session(args) else { return reply(["error": "Import ended", "code": "cancelled"]) }
    ImportServices.run(reply) {
      try session.cancellation.check()
      guard let home = ImportServices.safariHome else { throw ImportError.notFound("No Safari fixture home") }
      var result: SafariExport
      if let path = args["path"] as? String, !path.isEmpty {
        result = try SafariExport.load(URL(fileURLWithPath: path), cancellation: session.cancellation)
      } else {
        result = try SafariDirect.load(home: home, cancellation: session.cancellation)
      }
      result.vaultToken = try session.keep(cookies: result.cookies, addresses: [], cards: result.cards)
      return try ImportServices.json(result)
    }
  }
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
      guard !ImportServices.testing else { throw ImportError.notRunning("No Dia fixture") }
      return try ImportServices.json(DiaTabsImport.read(from: DiaAppleEvents()))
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
  MacServices.on("import.debug") { _, reply in
    guard ImportServices.testing else { return reply(nil) }
    reply(["jobs": ImportServices.sessions.keys.sorted()])
  }
  MacServices.on("sync.readPasswords") { args, reply in
    let profile = args["profile"] as? String ?? ""
    guard profile.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }) else { return reply(nil) }
    let root = NNCoreHost.dataDirectory
    let mock = NNCoreHost.usesMockKeychain
    guard !root.isEmpty else { return reply(nil) }
    ImportServices.run(reply) {
      do {
        let secret = mock ? Data("mock_password".utf8) : try SafeStorageKeychain.secret(service: "Bay Safe Storage", account: "Bay")
        let directory = URL(fileURLWithPath: root, isDirectory: true).appendingPathComponent(profile.isEmpty ? "Default" : "Profile \(profile)", isDirectory: true)
        let result = try ChromiumSecrets.logins(profile: directory, key: ChromiumCrypto.deriveKey(secret: secret))
        guard result.undecryptable == 0 else { return nil }
        return result.items.map { c in
          ["origin": c.realm ?? c.url, "username": c.username, "password": c.password, "created": c.created ?? 0] as [String: Any]
        }
      } catch ImportError.notFound(_) { return [] }
    }
  }
}
