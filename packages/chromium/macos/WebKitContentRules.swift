import Foundation
import WebKit

/// WebKit uses two sets of compiled rules so ad blocking can be paused on a page
/// without losing selected security feeds. WebKitTab checks main-frame navigations
/// with the shared request filter so Bay can show a warning and offer Visit Anyway.
final class WebKitContentRules {
  static let shared = WebKitContentRules()

  private lazy var ordinary = CompiledRules(security: false) { [weak self] in self?.reapply() }
  private lazy var security = CompiledRules(security: true) { [weak self] in self?.reapply() }
  private var enabled = true
  private var paused: [String] = []
  private var started = false

  /// Start with the first WebKit tab. Navigations use the available lists
  /// while replacements compile in the background, then reapply updates live.
  func start() {
    guard !started else { return }
    started = true
    // Run as the change is posted (on the main thread), before a reload it led to asks for the page's rules.
    NotificationCenter.default.addObserver(forName: .NNCoreContentBlockerChanged, object: nil, queue: nil) { [weak self] _ in
      self?.refresh()
    }
    refresh()
  }

  func rules(forHost host: String?) -> [WKContentRuleList] {
    let host = host?.lowercased() ?? ""
    if !enabled || paused.contains(where: { host == $0 || host.hasSuffix("." + $0) }) {
      return security.lists
    }
    return security.lists + ordinary.lists
  }

  /// Puts the rules for `url`'s host on a page's content controller, before its main frame loads it.
  func apply(to controller: WKUserContentController, url: URL?) {
    controller.removeAllContentRuleLists()
    for list in rules(forHost: url?.host) { controller.add(list) }
  }

  private func refresh() {
    let state = NNCoreContentBlocker.webKitRulesState()
    enabled = state["enabled"] as? Bool ?? false
    paused = ((state["paused"] as? [String]) ?? []).map { $0.lowercased() }
    reapply()
    security.refresh()
    if enabled { ordinary.refresh() }
  }

  private func reapply() {
    for tab in WebKitHub.shared.liveTabs() {
      guard let view = tab.webView else { continue }
      apply(to: view.configuration.userContentController, url: view.url)
    }
  }
}

/// Each set has its own cache and compilation queue. A failed update leaves the
/// most recent working rules in place.
private final class CompiledRules {
  private let security: Bool
  private let updated: () -> Void
  private var identifierPrefix: String { security ? "bay-security-" : "bay-blocker-" }
  private var keyDefault: String { security ? "BayWebKitSecurityKey" : "BayWebKitRulesKey" }
  private var countDefault: String { security ? "BayWebKitSecurityCount" : "BayWebKitRulesCount" }
  private(set) var lists: [WKContentRuleList] = []
  private var key: String?
  private var wanted: String?
  private var compiling = false

  init(security: Bool, updated: @escaping () -> Void) {
    self.security = security
    self.updated = updated
  }

  func refresh() {
    NNCoreContentBlocker.webKitRulesKey(security: security) { [weak self] key in
      guard let self, key != self.wanted else { return }
      self.load(key)
    }
  }

  /// The compiled lists for `key`: from WebKit's store when they're there, else compiled now.
  private func load(_ key: String) {
    wanted = key
    // Loaded once the ones compiling now are done.
    if compiling { return }
    compiling = true
    let store = WKContentRuleListStore.default()!
    let prefix = identifierPrefix + Self.stableHash(key) + "-"
    let finish = { [weak self] (compiled: [WKContentRuleList]?) in
      guard let self else { return }
      self.compiling = false
      if let compiled {
        self.lists = compiled
        self.key = key
        self.updated()
        Self.removeStale(identifierPrefix: self.identifierPrefix, except: prefix, store: store)
      } else if self.wanted == key {
        // Asked for again at the next change.
        self.wanted = self.key
      }
      if let wanted = self.wanted, wanted != self.key { self.load(wanted) }
    }
    let defaults = UserDefaults.standard
    if defaults.string(forKey: self.keyDefault) == key, defaults.object(forKey: self.countDefault) != nil {
      return Self.lookUp(prefix: prefix, count: defaults.integer(forKey: self.countDefault), store: store) { found in
        if let found { return finish(found) }
        self.compile(prefix: prefix, key: key, store: store, finish: finish)
      }
    }
    compile(prefix: prefix, key: key, store: store, finish: finish)
  }

  private func compile(prefix: String, key: String, store: WKContentRuleListStore, finish: @escaping ([WKContentRuleList]?) -> Void) {
    NNCoreContentBlocker.webKitRules(security: security) { chunks in
      guard let chunks else {
        NSLog("[webkit] content rules couldn't be read")
        return finish(nil)
      }
      Self.compileChunks(chunks, index: 0, prefix: prefix, store: store, compiled: []) { compiled in
        if let compiled {
          UserDefaults.standard.set(key, forKey: self.keyDefault)
          UserDefaults.standard.set(compiled.count, forKey: self.countDefault)
          NSLog("[webkit] compiled %d content rule lists", compiled.count)
        }
        finish(compiled)
      }
    }
  }

  private static func compileChunks(_ chunks: [String], index: Int, prefix: String, store: WKContentRuleListStore, compiled: [WKContentRuleList],
                                    completion: @escaping ([WKContentRuleList]?) -> Void) {
    guard index < chunks.count else { return completion(compiled) }
    let encoded = chunks[index]
    store.compileContentRuleList(forIdentifier: "\(prefix)\(index)", encodedContentRuleList: encoded) { list, error in
      guard let list else {
        NSLog("[webkit] content rules didn't compile: %@", error?.localizedDescription ?? "no list")
        return completion(nil)
      }
      compileChunks(chunks, index: index + 1, prefix: prefix, store: store, compiled: compiled + [list], completion: completion)
    }
  }

  private static func lookUp(prefix: String, count: Int, store: WKContentRuleListStore, completion: @escaping ([WKContentRuleList]?) -> Void) {
    guard count > 0 else { return completion(count == 0 ? [] : nil) }
    var found: [WKContentRuleList?] = Array(repeating: nil, count: count)
    let group = DispatchGroup()
    for index in 0..<count {
      group.enter()
      store.lookUpContentRuleList(forIdentifier: "\(prefix)\(index)") { list, _ in
        DispatchQueue.main.async {
          found[index] = list
          group.leave()
        }
      }
    }
    group.notify(queue: .main) {
      let lists = found.compactMap { $0 }
      completion(lists.count == count ? lists : nil)
    }
  }

  private static func removeStale(identifierPrefix: String, except prefix: String, store: WKContentRuleListStore) {
    store.getAvailableContentRuleListIdentifiers { identifiers in
      for identifier in identifiers ?? [] where identifier.hasPrefix(identifierPrefix) && !identifier.hasPrefix(prefix) {
        store.removeContentRuleList(forIdentifier: identifier) { _ in }
      }
    }
  }

  /// FNV-1a: the same across launches, unlike Hasher.
  static func stableHash(_ text: String) -> String {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    for byte in text.utf8 { hash = (hash ^ UInt64(byte)) &* 0x100_0000_01b3 }
    return String(hash, radix: 16)
  }
}
