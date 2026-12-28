import AppKit
import CoreServices

/// Why Dia's tabs couldn't be read, with the import flow's error codes.
enum DiaError: Error {
  case notRunning(String)
  case locked(String)
  case unreadable(String)

  var code: String {
    switch self {
    case .notRunning: "notRunning"
    case .locked: "locked"
    case .unreadable: "unreadable"
    }
  }

  var message: String {
    switch self {
    case .notRunning(let s), .locked(let s), .unreadable(let s): s
    }
  }
}

/// A tab as the import flow takes it.
struct ImportedTab: Codable, Equatable, Sendable {
  var url: String
  var title: String
  var pinned: Bool
  var windowIndex: Int
  var active: Bool
}

enum DiaScript {
  struct Tab: Codable, Equatable, Sendable {
    var id: String
    var title: String
    var url: String?
    var isPinned: Bool
    var isFocused: Bool

    init(id: String, title: String, url: String?, isPinned: Bool, isFocused: Bool = false) {
      self.id = id
      self.title = title
      self.url = url
      self.isPinned = isPinned
      self.isFocused = isFocused
    }
  }

  struct Profile: Codable, Equatable, Sendable {
    var name: String
    var index: Int
    var tabs: [Tab]

    init(name: String, index: Int, tabs: [Tab]) {
      self.name = name
      self.index = index
      self.tabs = tabs
    }
  }

  struct Window: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var index: Int
    var profiles: [Profile]

    init(id: String, name: String, index: Int, profiles: [Profile]) {
      self.id = id
      self.name = name
      self.index = index
      self.profiles = profiles
    }
  }
}

protocol DiaScriptingSource {
  func windows() throws -> [DiaScript.Window]
}

struct DiaTabsProfile: Codable, Equatable, Sendable {
  var id: String
  var name: String
  var index: Int
  var pinned: [ImportedTab]
  var tabs: [ImportedTab]
}

struct DiaTabsResult: Codable, Equatable, Sendable {
  var profiles: [DiaTabsProfile]
  var windowCount: Int
  var skipped: Int
  var duplicates: Int
}

enum DiaTabsImport {
  static func read(from source: DiaScriptingSource) throws -> DiaTabsResult {
    build(try source.windows())
  }

  static func build(_ windows: [DiaScript.Window]) -> DiaTabsResult {
    struct Accumulator {
      var name: String
      var index: Int
      var pinned: [ImportedTab] = []
      var tabs: [ImportedTab] = []
      var pinnedKeys = Set<String>()
      var tabKeys = Set<String>()
    }
    var order: [String] = []
    var profiles: [String: Accumulator] = [:]
    var skipped = 0
    var duplicates = 0

    for (windowIndex, window) in windows.sorted(by: { $0.index < $1.index }).enumerated() {
      for profile in window.profiles {
        let id = "\(profile.index):\(profile.name)"
        if profiles[id] == nil {
          order.append(id)
          profiles[id] = Accumulator(name: profile.name, index: profile.index)
        }
        var acc = profiles[id]!
        for tab in profile.tabs {
          let url = tab.url?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
          guard ["http", "https"].contains(url.split(separator: ":", maxSplits: 1).first?.lowercased() ?? ""), let key = dedupeKey(url) else {
            skipped += 1
            continue
          }
          let imported = ImportedTab(url: url, title: tab.title, pinned: tab.isPinned, windowIndex: windowIndex, active: tab.isFocused)
          if tab.isPinned {
            guard acc.pinnedKeys.insert(key).inserted else {
              duplicates += 1
              continue
            }
            acc.pinned.append(imported)
            if acc.tabKeys.remove(key) != nil {
              acc.tabs.removeAll { dedupeKey($0.url) == key }
              duplicates += 1
            }
          } else {
            guard !acc.pinnedKeys.contains(key), acc.tabKeys.insert(key).inserted else {
              duplicates += 1
              continue
            }
            acc.tabs.append(imported)
          }
        }
        profiles[id] = acc
      }
    }

    let out = order.compactMap { id -> DiaTabsProfile? in
      guard let p = profiles[id], !(p.pinned.isEmpty && p.tabs.isEmpty) else { return nil }
      return DiaTabsProfile(id: id, name: p.name.isEmpty ? "Profile \(p.index)" : p.name, index: p.index,
                            pinned: p.pinned, tabs: p.tabs)
    }
    return DiaTabsResult(profiles: out.sorted { $0.index < $1.index }, windowCount: windows.count,
                         skipped: skipped, duplicates: duplicates)
  }

  static func dedupeKey(_ url: String) -> String? {
    guard var c = URLComponents(string: url), let scheme = c.scheme, let host = c.host, !host.isEmpty else { return nil }
    c.scheme = scheme.lowercased()
    c.host = host.lowercased()
    if c.path.isEmpty { c.path = "/" }
    if c.fragment?.isEmpty == true { c.fragment = nil }
    return c.string
  }
}

class DiaAppleEvents: DiaScriptingSource {
  let target: NSAppleEventDescriptor
  let timeout: TimeInterval

  init(bundleIdentifier: String = DiaAutomation.bundleIdentifier, timeout: TimeInterval = 10) {
    target = NSAppleEventDescriptor(bundleIdentifier: bundleIdentifier)
    self.timeout = timeout
  }

  init(processIdentifier: pid_t, timeout: TimeInterval = 10) {
    target = NSAppleEventDescriptor(processIdentifier: processIdentifier)
    self.timeout = timeout
  }

  func windows() throws -> [DiaScript.Window] {
    var attempt = 0
    while true {
      attempt += 1
      if let windows = try readOnce() { return windows }
      guard attempt < 3 else { throw DiaError.unreadable("Dia’s tabs kept changing while they were read. Try again.") }
    }
  }

  // MARK: Reading

  // Call off-main after UI disclosure; Automation consent blocks until the user responds.
  func readOnce() throws -> [DiaScript.Window]? {
    let windows = Spec.every(Code.window, of: .null())
    let profiles = Spec.every(Code.profile, of: windows)
    let tabs = Spec.every(Code.tab, of: profiles)
    let tabIds = try tabIds(of: tabs)

    let ids = try get(Code.id, of: windows).map(Value.string)
    let names = try get(Code.name, of: windows).map(Value.string)
    let indexes = try get(Code.index, of: windows).map(Value.int)

    let profileNames = try get(Code.name, of: profiles).map(Value.list)
    let profileIndexes = try get(Code.index, of: profiles).map(Value.list)

    let titles = try get(Code.name, of: tabs).map { Value.list($0).map(Value.list) }
    let urls = try get(Code.url, of: tabs).map { Value.list($0).map(Value.list) }
    let pinned = try get(Code.isPinned, of: tabs).map { Value.list($0).map(Value.list) }
    let focused = try get(Code.isFocused, of: tabs).map { Value.list($0).map(Value.list) }

    // Each answer lists its values by place, so they only belong together while no tab has moved.
    guard try self.tabIds(of: tabs) == tabIds else { return nil }

    let count = ids.count
    guard [names.count, indexes.count, profileNames.count, profileIndexes.count, tabIds.count, titles.count,
           urls.count, pinned.count, focused.count].allSatisfy({ $0 == count }) else { return nil }

    var out: [DiaScript.Window] = []
    for w in 0..<count {
      let profileCount = profileNames[w].count
      guard [profileIndexes[w].count, tabIds[w].count, titles[w].count, urls[w].count, pinned[w].count,
             focused[w].count].allSatisfy({ $0 == profileCount }) else { return nil }
      var windowProfiles: [DiaScript.Profile] = []
      for p in 0..<profileCount {
        let tabCount = tabIds[w][p].count
        guard [titles[w][p].count, urls[w][p].count, pinned[w][p].count, focused[w][p].count]
          .allSatisfy({ $0 == tabCount }) else { return nil }
        let windowTabs = (0..<tabCount).map { t in
          DiaScript.Tab(id: tabIds[w][p][t] ?? "", title: Value.string(titles[w][p][t]) ?? "",
                        url: Value.string(urls[w][p][t]), isPinned: Value.bool(pinned[w][p][t]),
                        isFocused: Value.bool(focused[w][p][t]))
        }
        windowProfiles.append(DiaScript.Profile(name: Value.string(profileNames[w][p]) ?? "",
                                                index: Value.int(profileIndexes[w][p]) ?? p + 1, tabs: windowTabs))
      }
      out.append(DiaScript.Window(id: ids[w] ?? "", name: names[w] ?? "", index: indexes[w] ?? w + 1, profiles: windowProfiles))
    }
    return out
  }

  private func tabIds(of tabs: NSAppleEventDescriptor) throws -> [[[String?]]] {
    try get(Code.id, of: tabs).map { Value.list($0).map { Value.list($0).map(Value.string) } }
  }

  func get(_ property: FourCharCode, of container: NSAppleEventDescriptor) throws -> [NSAppleEventDescriptor] {
    let event = NSAppleEventDescriptor.appleEvent(
      withEventClass: Code.coreSuite, eventID: Code.getData, targetDescriptor: target,
      returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
    event.setParam(Spec.property(property, of: container), forKeyword: Code.directObject)
    let reply: NSAppleEventDescriptor
    do {
      reply = try event.sendEvent(options: [.waitForReply, .neverInteract], timeout: timeout)
    } catch let error as NSError {
      throw DiaAutomation.error(OSStatus(truncatingIfNeeded: error.code), timeout: timeout)
    }
    if let code = reply.paramDescriptor(forKeyword: Code.errorNumber)?.int32Value, code != 0 {
      throw DiaAutomation.error(code, timeout: timeout)
    }
    return Value.list(reply.paramDescriptor(forKeyword: Code.directObject))
  }

  // MARK: Descriptors

  enum Code {
    static let coreSuite = fourCC("core")
    static let getData = fourCC("getd")
    static let directObject = fourCC("----")
    static let errorNumber = fourCC("errn")
    static let window = fourCC("cwin")
    static let profile = fourCC("DiaP")
    static let tab = fourCC("DiaT")
    static let id = fourCC("ID  ")
    static let name = fourCC("pnam")
    static let index = fourCC("pidx")
    static let url = fourCC("URL ")
    static let isPinned = fourCC("DiPi")
    static let isFocused = fourCC("DiFo")
  }

  enum Spec {
    static func every(_ cls: FourCharCode, of container: NSAppleEventDescriptor) -> NSAppleEventDescriptor {
      var all = fourCC("all ")
      let seld = NSAppleEventDescriptor(descriptorType: fourCC("abso"), bytes: &all, length: 4)!
      return make(want: cls, form: fourCC("indx"), seld: seld, from: container)
    }

    static func property(_ code: FourCharCode, of container: NSAppleEventDescriptor) -> NSAppleEventDescriptor {
      make(want: fourCC("prop"), form: fourCC("prop"), seld: NSAppleEventDescriptor(typeCode: code), from: container)
    }

    static func make(want: FourCharCode, form: FourCharCode, seld: NSAppleEventDescriptor,
                     from: NSAppleEventDescriptor) -> NSAppleEventDescriptor {
      let record = NSAppleEventDescriptor.record()
      record.setDescriptor(NSAppleEventDescriptor(typeCode: want), forKeyword: fourCC("want"))
      record.setDescriptor(NSAppleEventDescriptor(enumCode: form), forKeyword: fourCC("form"))
      record.setDescriptor(seld, forKeyword: fourCC("seld"))
      record.setDescriptor(from, forKeyword: fourCC("from"))
      return record.coerce(toDescriptorType: fourCC("obj ")) ?? record
    }
  }

  enum Value {
    static func list(_ d: NSAppleEventDescriptor?) -> [NSAppleEventDescriptor] {
      guard let d, d.descriptorType == fourCC("list") else { return d.map { isMissing($0) ? [] : [$0] } ?? [] }
      return d.numberOfItems == 0 ? [] : (1...d.numberOfItems).compactMap { d.atIndex($0) }
    }

    static func isMissing(_ d: NSAppleEventDescriptor) -> Bool {
      d.descriptorType == fourCC("null") || (d.descriptorType == fourCC("type") && d.typeCodeValue == fourCC("msng"))
    }

    static func string(_ d: NSAppleEventDescriptor) -> String? { isMissing(d) ? nil : d.stringValue }
    static func int(_ d: NSAppleEventDescriptor) -> Int? { isMissing(d) ? nil : Int(d.int32Value) }
    static func bool(_ d: NSAppleEventDescriptor) -> Bool { isMissing(d) ? false : d.booleanValue }
  }
}

enum DiaAutomation {
  static let bundleIdentifier = "company.thebrowser.dia"

  enum Status: String, Codable, Sendable {
    case granted, denied, notDetermined, notRunning, notInstalled
  }

  static func isInstalled(_ bundleIdentifier: String = bundleIdentifier) -> Bool {
    NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleIdentifier) != nil
  }

  static func isRunning(_ bundleIdentifier: String = bundleIdentifier) -> Bool {
    !NSRunningApplication.runningApplications(withBundleIdentifier: bundleIdentifier).isEmpty
  }

  static func status(_ bundleIdentifier: String = bundleIdentifier, ask: Bool) -> Status {
    guard isRunning(bundleIdentifier) else { return isInstalled(bundleIdentifier) ? .notRunning : .notInstalled }
    let target = NSAppleEventDescriptor(bundleIdentifier: bundleIdentifier)
    guard let desc = target.aeDesc else { return .denied }
    return status(AEDeterminePermissionToAutomateTarget(desc, DiaAppleEvents.Code.coreSuite, DiaAppleEvents.Code.getData, ask))
  }

  static func status(_ code: OSStatus) -> Status {
    switch code {
    case noErr: .granted
    case OSStatus(errAEEventWouldRequireUserConsent): .notDetermined
    case OSStatus(procNotFound): .notRunning
    default: .denied
    }
  }

  static func error(_ code: OSStatus, timeout: TimeInterval) -> DiaError {
    switch code {
    case OSStatus(procNotFound), OSStatus(connectionInvalid):
      .notRunning("Dia isn’t running")
    case OSStatus(errAEEventNotPermitted), OSStatus(errAEEventWouldRequireUserConsent):
      .locked("macOS didn’t allow Bay to read Dia’s tabs")
    case OSStatus(errAETimeout):
      .unreadable("Dia didn’t answer within \(Int(timeout)) seconds")
    default:
      .unreadable("Dia couldn’t list its tabs (error \(code))")
    }
  }
}

func fourCC(_ s: StaticString) -> FourCharCode {
  s.withUTF8Buffer { $0.reduce(0) { $0 << 8 | FourCharCode($1) } }
}
