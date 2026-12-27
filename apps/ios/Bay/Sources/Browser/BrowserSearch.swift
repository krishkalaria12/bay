import BayCore
import Foundation
import UIKit

/// One opening of search: what it is for, where it began, and what its field starts with.
struct SearchSession: Equatable, Identifiable {
  /// What search came out of, stays over, and goes back to.
  enum Origin { case page, start, tabs }

  let id = UUID()
  /// For a new tab rather than the tab showing.
  let inNewTab: Bool
  /// The glasses in the field change it.
  var privately: Bool
  let origin: Origin
  /// The address the field opens with; empty for a new search.
  var address = ""
  /// Words typed before, or the start of a narrower search ("@tabs ").
  var draft = ""
  /// It starts listening as it opens: the widget's microphone (C7).
  var listening = false
  /// Shortcuts input stays local until the person explicitly submits it.
  var fromShortcut = false
}

/// Words typed for a new search that was closed, waiting in case it opens again soon.
struct SearchDraft {
  let text: String
  let at: Date

  static let kept: TimeInterval = 60

  func text(at now: Date) -> String? {
    now.timeIntervalSince(at) < Self.kept ? text : nil
  }
}

/// Opening, closing and leaving search.
extension BrowserModel {
  /// The tab view is up, or under a search that began in it.
  var tabsUp: Bool {
    overlay == .tabs || (overlay == .search && searching?.origin == .tabs)
  }

  func search(inNewTab: Bool, privately: Bool = false, listening: Bool = false, draft: String? = nil, fromShortcut: Bool = false) {
    let origin: SearchSession.Origin = tabsUp ? .tabs : hasPage ? .page : .start
    let address = inNewTab ? "" : activeTab?.url ?? ""
    var session = SearchSession(
      inNewTab: inNewTab, privately: privately || (!inNewTab && inPrivate), origin: origin, address: address)
    session.listening = listening
    session.fromShortcut = fromShortcut
    let waiting = session.privately ? nil : searchDraft?.text(at: Date())
    if address.isEmpty { session.draft = draft ?? waiting ?? "" }
    searchEnd?.cancel()
    searching = session
    overlay = .search
  }

  /// The address in the bar: over a page it's that page's to edit, and going somewhere stays in its tab. Over the start
  /// page it searches in that tab.
  func searchFromBar() {
    if hasPage { count(.addressEdit) }
    search(inNewTab: false)
  }

  /// + searches for a new tab, which is only made on going somewhere.
  func searchNewTab(privately: Bool) {
    if !privately { count(.newTabSearch) }
    search(inNewTab: true, privately: privately)
  }

  /// Swiped past the last tab: a new tab, its search up.
  func swipedToNewTab() {
    app.dispatch(.tipSeen(id: .bar))
    let before = app.activeTabId
    let privately = inPrivate
    capture(before)
    openTab("", privately: privately)
    search(inNewTab: false, privately: privately)
    swipedFrom = (before, app.activeTabId)
  }

  /// Closes search without going anywhere, back to what it came out of. `typed` waits a minute for the next new search;
  /// nothing typed privately does.
  func dismissSearch(typed: String = "") {
    guard overlay == .search, let session = searching else { return }
    if session.address.isEmpty {
      searchDraft = typed.isEmpty || session.privately || session.fromShortcut ? nil : SearchDraft(text: typed, at: Date())
    } else if !session.privately {
      count(.addressDismissed)
    }
    overlay = session.origin == .tabs ? .tabs : .none
    guard let swipedFrom else { return }
    self.swipedFrom = nil
    guard app.activeTabId == swipedFrom.new, activeTab?.url.isEmpty == true else { return }
    activate(swipedFrom.tab)
    close(swipedFrom.new)
  }

  /// Search has been left, whichever way: its card stays until it has gone back into the bar.
  func searchLeft() {
    searchEnd?.cancel()
    searchEnd = Task { [weak self] in
      try? await Task.sleep(nanoseconds: SearchSheet.leaving)
      guard !Task.isCancelled else { return }
      self?.searching = nil
    }
  }

  func open(_ target: OpenTarget, privately: Bool) {
    // The tab showing takes the page unless the search was for a new tab, or private mode changed.
    let inNewTab = searching?.inNewTab == true
    leaveSearch()
    switch target {
    case .tab(let id): activate(id)
    case .archived(let id): restore(id)
    case .url(let url):
      let active = activeTab
      if let active, !inNewTab || !hasPage, active.private == privately {
        navigate(active.id, url)
        return
      }
      openReplacingEmpty(url, privately: privately)
    }
  }

  /// A page in a tab of its own. The empty tab it was opened from goes, on whichever side it is.
  private func openReplacingEmpty(_ url: String, privately: Bool) {
    guard !hasPage, let empty = activeTab?.id else { return openTab(url, privately: privately) }
    _ = app.openAcross(Self.blankTab(spaceId: app.activeSpaceId, url: url, privately: privately), leaving: empty)
    refreshMounted()
  }

  /// A result in a tab of its own, whatever the search was for.
  func openBeside(_ url: String, privately: Bool, spaceId: String? = nil) {
    leaveSearch()
    if !privately, let spaceId, spaceId != app.activeSpaceId { selectSpace(spaceId) }
    openReplacingEmpty(url, privately: privately)
  }

  /// A pinned tab picked in search: the tab itself, with its page as it was left.
  func openSearchPin(_ site: PinnedSite) {
    count(.searchPinOpened)
    leaveSearch()
    openPin(site)
  }

  /// Search went somewhere: nothing typed waits, and a tab swiped in for it stays.
  private func leaveSearch() {
    overlay = .none
    swipedFrom = nil
    searchDraft = nil
  }

  /// There is something to paste. Asking this doesn't read it, so iOS doesn't ask either.
  var clipboardHasText: Bool { UIPasteboard.general.hasStrings || UIPasteboard.general.hasURLs }

  /// Whether the clipboard holds a link, from the kind of thing in it: iOS asks nobody until it's read.
  static func clipboardHasLink() async -> Bool {
    if UIPasteboard.general.hasURLs { return true }
    guard UIPasteboard.general.hasStrings else { return false }
    let found = try? await UIPasteboard.general.detectedPatterns(for: [\.probableWebURL])
    return found?.contains(\.probableWebURL) == true
  }

  /// The copied address, or a search for the copied words.
  var clipboardTarget: String? {
    guard let text = UIPasteboard.general.string ?? UIPasteboard.general.url?.absoluteString else { return nil }
    return addressFor(input: text, engine: engine)
  }

  /// Goes to what was copied in this tab.
  func pasteAndGo() {
    guard let tab = activeTab, let url = clipboardTarget else { return }
    navigate(tab.id, url)
  }
}
