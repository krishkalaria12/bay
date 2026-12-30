import Foundation

// Compiled with macos/WebKitContentRules.swift: which lists' rules WebKit pages end up with. What that file asks of
// WebKit, the blocker and the tabs is stood in for here, with compiles that finish when the test says.
final class WKContentRuleList {
  let rules: String
  init(_ rules: String) { self.rules = rules }
}

final class WKContentRuleListStore {
  private static let shared = WKContentRuleListStore()
  static func `default`() -> WKContentRuleListStore! { shared }
  static var waiting: [(WKContentRuleList?) -> Void] = []

  func compileContentRuleList(forIdentifier: String, encodedContentRuleList rules: String,
                              completionHandler: @escaping (WKContentRuleList?, Error?) -> Void) {
    Self.waiting.append { completionHandler($0, nil) }
    precondition(Self.waiting.count == 1, "one compile at a time")
  }
  func lookUpContentRuleList(forIdentifier: String, completionHandler: @escaping (WKContentRuleList?, Error?) -> Void) {
    completionHandler(nil, nil)
  }
  func getAvailableContentRuleListIdentifiers(_ completionHandler: @escaping ([String]?) -> Void) { completionHandler([]) }
  func removeContentRuleList(forIdentifier: String, completionHandler: @escaping (Error?) -> Void) {}
}

final class WKUserContentController {
  func add(_ list: WKContentRuleList) {}
  func removeAllContentRuleLists() {}
}

final class UserDefaults {
  static let standard = UserDefaults()
  func string(forKey: String) -> String? { nil }
  func object(forKey: String) -> Any? { nil }
  func integer(forKey: String) -> Int { 0 }
  func set(_ value: Any?, forKey: String) {}
}

final class WebKitHub {
  struct View {
    struct Configuration { let userContentController = WKUserContentController() }
    let configuration = Configuration()
    let url: URL? = nil
  }
  struct Tab { let webView: View? = nil }
  static let shared = WebKitHub()
  func liveTabs() -> [Tab] { [] }
}

extension Notification.Name {
  static let NNCoreContentBlockerChanged = Notification.Name("changed")
}

enum NNCoreContentBlocker {
  static var selected = "A"
  static var enabled = true
  static var securityList: String?
  static func webKitRulesState() -> [String: Any] { ["enabled": enabled, "paused": ["example.test"]] }
  static func webKitRulesKey(security: Bool, completion: @escaping (String) -> Void) {
    completion(security ? securityList ?? "" : selected)
  }
  static func webKitRules(security: Bool, completion: @escaping ([String]?) -> Void) {
    completion(security ? [securityList].compactMap { $0 } : [selected])
  }
}

@main
struct WebKitContentRulesTests {
  static let rules = WebKitContentRules()

  static func select(_ lists: String) {
    NNCoreContentBlocker.selected = lists
    NotificationCenter.default.post(name: .NNCoreContentBlockerChanged, object: nil)
  }

  static func compiled(_ rules: String?) {
    WKContentRuleListStore.waiting.removeFirst()(rules.map(WKContentRuleList.init))
  }

  static func expect(_ expected: String, _ message: String) {
    precondition(WKContentRuleListStore.waiting.isEmpty, message)
    precondition(rules.rules(forHost: nil).map(\.rules) == [expected], message)
  }

  static func main() {
    rules.start()
    compiled("A")
    expect("A", "the first lists are used")

    select("B")
    select("A")
    compiled("B")
    compiled("A")
    expect("A", "lists chosen again while others compiled win")

    select("B")
    select("C")
    compiled(nil)
    compiled("C")
    expect("C", "newer lists load after a compile that failed")

    select("D")
    compiled(nil)
    expect("C", "a compile that fails keeps the rules there are")
    select("D")
    compiled("D")
    expect("D", "and is tried again at the next change")
    NNCoreContentBlocker.enabled = false
    NNCoreContentBlocker.securityList = "security"
    select("D")
    compiled("security")
    expect("security", "security lists work with ad blocking disabled")
    NNCoreContentBlocker.enabled = true
    select("D")
    precondition(rules.rules(forHost: "child.example.test").map(\.rules) == ["security"])
    precondition(rules.rules(forHost: "other.test").map(\.rules) == ["security", "D"])
    NNCoreContentBlocker.securityList = nil
    select("D")
    expect("D", "explicitly deselecting security removes the rules")
    print("WebKit content rules: the newest lists win and ordinary pauses preserve security")
  }
}
