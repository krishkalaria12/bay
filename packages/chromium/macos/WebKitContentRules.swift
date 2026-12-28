import Foundation
import WebKit

/// Ad blocking on WebKit pages (Settings › Privacy's lists, the same ones Chromium pages use): bay-lists turns the
/// chosen lists into WebKit content rules (bay_lists_webkit_rule_chunks, crates/core/bay-lists), and this compiles them into
/// WKContentRuleLists, a chunk per list under WebKit's limit, kept in WebKit's own store by the lists' key. A launch
/// with the same lists only looks them up. Network rules and element hiding (css-display-none) convert; scriptlets
/// don't, so a few ads on a few sites get through. A site the blocker is paused on, or a blocker turned off, gets no
/// rules: they're set per page as its main frame navigates.
final class WebKitContentRules {
  static let shared = WebKitContentRules()

  private static let identifierPrefix = "bay-blocker-"
  private static let keyDefault = "BayWebKitRulesKey"
  private static let countDefault = "BayWebKitRulesCount"

  private var lists: [WKContentRuleList] = []
  private var enabled = true
  private var paused: [String] = []
  private var key: String?
  /// The newest lists asked for: `key`, or what replaces it once compiled.
  private var wanted: String?
  private var compiling = false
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

  /// The rules for a page on `host`: none where the blocker is off or paused on the site.
  func rules(forHost host: String?) -> [WKContentRuleList] {
    guard enabled, let host = host?.lowercased(), !host.isEmpty else { return enabled ? lists : [] }
    return paused.contains { host == $0 || host.hasSuffix("." + $0) } ? [] : lists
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
    guard enabled else { return }
    NNCoreContentBlocker.webKitRulesKey { [weak self] key in
      guard let self, self.enabled, key != self.wanted else { return }
      self.load(key)
    }
  }

  private func reapply() {
    for tab in WebKitHub.shared.liveTabs() {
      guard let view = tab.webView else { continue }
      apply(to: view.configuration.userContentController, url: view.url)
    }
  }

  /// The compiled lists for `key`: from WebKit's store when they're there, else compiled now.
  private func load(_ key: String) {
    wanted = key
    // Loaded once the ones compiling now are done.
    if compiling { return }
    compiling = true
    let store = WKContentRuleListStore.default()!
    let prefix = Self.identifierPrefix + Self.stableHash(key) + "-"
    let finish = { [weak self] (compiled: [WKContentRuleList]?) in
      guard let self else { return }
      self.compiling = false
      if let compiled {
        self.lists = compiled
        self.key = key
        self.reapply()
        Self.removeStale(except: prefix, store: store)
      } else if self.wanted == key {
        // Asked for again at the next change.
        self.wanted = self.key
      }
      if let wanted = self.wanted, wanted != self.key { self.load(wanted) }
    }
    let defaults = UserDefaults.standard
    if defaults.string(forKey: Self.keyDefault) == key, defaults.object(forKey: Self.countDefault) != nil {
      return Self.lookUp(prefix: prefix, count: defaults.integer(forKey: Self.countDefault), store: store) { found in
        if let found { return finish(found) }
        self.compile(prefix: prefix, key: key, store: store, finish: finish)
      }
    }
    compile(prefix: prefix, key: key, store: store, finish: finish)
  }

  private func compile(prefix: String, key: String, store: WKContentRuleListStore, finish: @escaping ([WKContentRuleList]?) -> Void) {
    NNCoreContentBlocker.webKitRules { chunks in
      guard let chunks else {
        NSLog("[webkit] content rules couldn't be read")
        return finish(nil)
      }
      Self.compileChunks(chunks, index: 0, prefix: prefix, store: store, compiled: []) { compiled in
        if let compiled {
          UserDefaults.standard.set(key, forKey: Self.keyDefault)
          UserDefaults.standard.set(compiled.count, forKey: Self.countDefault)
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

  private static func removeStale(except prefix: String, store: WKContentRuleListStore) {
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
