import BayEngine

/// What pages have asked and wait on (dialogs, sign-ins, permissions), oldest first. Each question belongs to its tab and
/// is asked only while that tab is the one on screen.
struct PageRequestQueue {
  struct Entry: Equatable {
    let tabId: String
    let request: PageRequest
  }

  private(set) var entries: [Entry] = []

  mutating func add(_ request: PageRequest, from tabId: String) {
    entries.append(Entry(tabId: tabId, request: request))
  }

  /// The question a tab has waited on longest.
  func next(for tabId: String) -> Entry? {
    entries.first { $0.tabId == tabId }
  }

  func waits(_ tabId: String) -> Bool {
    next(for: tabId) != nil
  }

  mutating func remove(_ entry: Entry) {
    entries.removeAll { $0.request.id == entry.request.id }
  }

  /// Forgets a tab's questions, handing them back to be refused.
  mutating func drop(_ tabId: String) -> [Entry] {
    let dropped = entries.filter { $0.tabId == tabId }
    entries.removeAll { $0.tabId == tabId }
    return dropped
  }
}
