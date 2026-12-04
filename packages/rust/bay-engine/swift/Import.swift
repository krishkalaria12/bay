import AppKit

/// The importer's OS adapters, shared with the React app. Test copies use fixture roots and never ask the Keychain
/// or send Apple events. Cookie values and card numbers stay in ImportVault.
private enum ImportServices {
  static let env = ProcessInfo.processInfo.environment
  static let testing = env["BAY_BACKGROUND"] != nil
  private static let lock = NSLock()
  private static var importers: [String: Importer] = [:]
  private static var vaults: [String: ImportVault] = [:]

  static func importer(_ args: [String: Any]) -> Importer? {
    let id = args["job"] as? String ?? ""
    return lock.withLock {
      if let found = importers[id] { return found }
      guard let support = env["BAY_IMPORT_ROOT"].map({ URL(fileURLWithPath: $0, isDirectory: true) })
        ?? (testing ? nil : FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first)
      else { return nil }
      let result = Importer(discovery: BrowserDiscovery(applicationSupport: support))
      importers[id] = result
      return result
    }
  }

  static func vault(_ args: [String: Any]) -> ImportVault {
    let id = args["job"] as? String ?? ""
    return lock.withLock {
      if let found = vaults[id] { return found }
      let result = ImportVault()
      vaults[id] = result
      return result
    }
  }

  static func forget(_ args: [String: Any]) {
    let id = args["job"] as? String ?? ""
    lock.withLock {
      importers.removeValue(forKey: id)?.forgetKeys()
      vaults.removeValue(forKey: id)?.discardAll()
    }
  }
  static var jobs: [String: Cancellation] = [:] // main thread
  static let work = DispatchQueue(label: "bay.gpui.import", qos: .userInitiated)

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

  static func token(_ args: [String: Any]) -> Cancellation {
    let id = args["job"] as? String ?? ""
    if let job = jobs[id] { return job }
    let job = Cancellation()
    jobs[id] = job
    return job
  }
}

func registerImportServices() {
  MacServices.on("import.unlock") { args, reply in
    ImportServices.run(reply) {
      guard let importer = ImportServices.importer(args) else { throw ImportError.notFound("No import source") }
      let secret: Importer.SecretProvider = { service, account in
        if let fixed = ImportServices.env["BAY_IMPORT_TEST_SECRET"] { return Data(fixed.utf8) }
        guard !ImportServices.testing else { throw ImportError.locked("No fixture keychain secret") }
        return try SafeStorageKeychain.secret(service: service, account: account)
      }
      try importer.unlock(browserId: args["browser"] as? String ?? "",
                          primaryPassword: args["password"] as? String ?? "", secret: secret)
      return ["unlocked": true]
    }
  }
  MacServices.on("import.read") { args, reply in
    let cancel = ImportServices.token(args)
    ImportServices.run(reply) {
      guard let importer = ImportServices.importer(args) else { throw ImportError.notFound("No import source") }
      let kinds = (args["kinds"] as? [String] ?? []).compactMap(ImportKind.init(rawValue:))
      var result = try importer.importData(browserId: args["browser"] as? String ?? "",
                                           profileId: args["profile"] as? String ?? "", kinds: kinds,
                                           options: .init(spaceIds: (args["spaces"] as? [String]).map(Set.init)),
                                           cancellation: cancel)
      try cancel.check()
      result.vaultToken = ImportServices.vault(args).keep(cookies: result.cookies, addresses: result.addresses, cards: result.cards)
      return try ImportServices.json(result)
    }
  }
  MacServices.on("import.write") { args, reply in
    guard let entry = ImportServices.vault(args).take(args["token"] as? String ?? "") else {
      return reply(["error": "Nothing to write; import again"])
    }
    // One profile's data can seed several spaces. Keep the next token until the run ends or the vault expires.
    let next = ImportServices.vault(args).keep(cookies: entry.cookies, addresses: entry.addresses, cards: entry.cards)
    Task { @MainActor in
      let text = await ImportWriter.write(entry, profile: args["profile"] as? String ?? "",
                                          kinds: Set(args["kinds"] as? [String] ?? []))
      var result = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
      result["token"] = next
      reply(result)
    }
  }
  MacServices.on("import.cancel") { args, reply in
    ImportServices.jobs.removeValue(forKey: args["job"] as? String ?? "")?.cancel()
    reply(true)
  }
  MacServices.on("import.extension") { args, reply in
    guard let importer = ImportServices.importer(args) else { return reply(["error": "No import source"]) }
    Task { @MainActor in
      do {
        let result = try await ExtensionImportWriter.write(importer: importer,
          browserId: args["browser"] as? String ?? "", sourceProfile: args["source"] as? String ?? "",
          id: args["id"] as? String ?? "", profile: args["profile"] as? String ?? "")
        reply(try ImportServices.json(result))
      } catch { reply(["error": error.localizedDescription]) }
    }
  }
  MacServices.on("import.forget") { args, reply in
    ImportServices.jobs.removeValue(forKey: args["job"] as? String ?? "")?.cancel()
    ImportServices.forget(args)
    reply(true)
  }
  MacServices.on("import.safariAccess") { _, reply in
    reply(ImportServices.safariHome.map { SafariDirect.hasAccess(home: $0) } ?? false)
  }
  MacServices.on("import.safari") { args, reply in
    let cancel = ImportServices.token(args)
    ImportServices.run(reply) {
      guard let home = ImportServices.safariHome else { throw ImportError.notFound("No Safari fixture home") }
      var result: SafariExport
      if let path = args["path"] as? String, !path.isEmpty {
        result = try SafariExport.load(URL(fileURLWithPath: path), cancellation: cancel)
      } else {
        result = try SafariDirect.load(home: home, cancellation: cancel)
      }
      try cancel.check()
      result.vaultToken = ImportServices.vault(args).keep(cookies: result.cookies, addresses: [], cards: result.cards)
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
  MacServices.on("import.settings") { args, reply in
    guard !ImportServices.testing else { return reply(false) }
    let pane = args["pane"] as? String == "automation" ? "Privacy_Automation" : "Privacy_AllFiles"
    reply(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)").map { NSWorkspace.shared.open($0) } ?? false)
  }
  MacServices.on("sync.passwordSecret") { _, reply in
    ImportServices.run(reply) {
      if ImportServices.testing || ImportServices.env["BAY_DATA_DIR"] != nil { return Data("mock_password".utf8).base64EncodedString() }
      return try SafeStorageKeychain.secret(service: "Bay Safe Storage", account: "Bay").base64EncodedString()
    }
  }
}
