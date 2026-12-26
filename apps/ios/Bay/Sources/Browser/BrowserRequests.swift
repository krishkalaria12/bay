import BayCore
import BayEngine
import Foundation

/// What pages ask: prompts, sign-ins and permissions, one at a time and only over their own page.
extension BrowserModel {
  /// Something over the page may have gone: a held preview or a waiting question can come up. A question waits out the
  /// last sheet's leaving, which a new one would otherwise be lost in.
  func screenCleared() {
    resumePreview()
    guard !pageRequests.entries.isEmpty else { return }
    requestTimer?.cancel()
    requestTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 500_000_000)
      if !Task.isCancelled { self?.showRequest() }
    }
  }

  /// Asks the next question of the tab on screen, once nothing is over its page.
  func showRequest() {
    guard shownRequest == nil, panel == nil, overlay == .none, !covered, !drawerOpen, !tabChoicesLocked,
          let next = nextRequest() else { return }
    shownRequest = next
    panel = .request
  }

  /// The tab on screen's oldest question, past the sign-ins a saved login answers.
  func nextRequest() -> PageRequestQueue.Entry? {
    while let entry = pageRequests.next(for: app.activeTabId) {
      guard entry.request.kind == .auth, signInSilently(entry.tabId, entry.request) else { return entry }
      pageRequests.remove(entry)
    }
    return nil
  }

  /// Another tab came up under the prompts sheet: its question waits for its own tab again.
  func leaveRequest() {
    guard let shown = shownRequest, shown.tabId != app.activeTabId else { return }
    shownRequest = nil
    if panel == .request { panel = nil }
  }

  /// Refuses everything a tab has asked: it is closing, or going somewhere else.
  func dropRequests(_ tabId: String) {
    let dropped = pageRequests.drop(tabId)
    if shownRequest?.tabId == tabId {
      shownRequest = nil
      if panel == .request { panel = nil }
    }
    for entry in dropped { refuse(entry.request, in: tabId) }
  }

  func refuse(_ request: PageRequest, in tabId: String) {
    views[tabId]?.answerPageRequest(id: request.id, accepted: false, value: nil, username: nil, password: nil)
  }

  /// Answers the page question on show, then shows the tab's next one waiting, if any. `save` files the sign-in typed
  /// into the server's HTTP sign-in, never from a private tab.
  func answerPageRequest(accepted: Bool, value: String? = nil, username: String? = nil, password: String? = nil, save: Bool = false) {
    guard let current = shownRequest else { return }
    pageRequests.remove(current)
    shownRequest = nil
    views[current.tabId]?.answerPageRequest(id: current.request.id, accepted: accepted, value: value, username: username, password: password)
    if save, accepted, current.request.kind == .auth, let username, let password, !isPrivate(current.tabId) {
      _ = app.logins.save(url: current.request.url, username: username, password: password, now: AppModel.now())
    }
    guard panel == .request else { return }
    shownRequest = nextRequest()
    if shownRequest == nil { panel = nil }
  }

  /// Answers a sign-in with the login saved for its site; false when there's none, it just failed, or the tab is private
  /// (its sign-ins stay in the private session).
  func signInSilently(_ tabId: String, _ request: PageRequest) -> Bool {
    let key = "\(tabId) \(loginOrigin(request.url))"
    if signedInSilently.remove(key) != nil { return false }
    guard !isPrivate(tabId), let login = app.logins.find(url: request.url), let view = views[tabId] else { return false }
    signedInSilently.insert(key)
    view.answerPageRequest(id: request.id, accepted: true, value: nil, username: login.username, password: login.password)
    return true
  }

  func loginOrigin(_ url: String) -> String {
    originOf(value: url) ?? url
  }
}
