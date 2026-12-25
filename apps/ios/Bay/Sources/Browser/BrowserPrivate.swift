import BayCore
import SwiftUI
import UIKit

/// Private: a place of its own beside the spaces, not one of them.
extension BrowserModel {
  /// Private is on screen in place of a space: one of its tabs, or its tab view.
  var inPrivate: Bool { app.showingPrivate }

  /// How many private tabs are open; none are told of while they're locked.
  var privateCount: Int { locked ? 0 : app.privateTabCount }

  /// The glasses: into Private from a space, and back out. A locked one asks to be unlocked at once.
  func togglePrivate() {
    if inPrivate { return leavePrivate() }
    enterPrivate()
    if tabChoicesLocked { unlock() }
  }

  /// From the tab view to Private's; from a page to the private tab last shown, or to the tab view when there is none.
  func enterPrivate() {
    guard !inPrivate else { return }
    if hasPage, overlay == .none { capture(app.activeTabId) }
    leaveCurrentTab()
    guard app.showPrivate() else { return }
    if activeTab == nil { overlay = .tabs }
    refreshMounted()
  }

  /// Back to the space underneath, in the tab view if that is up. The private tabs stay open.
  func leavePrivate() {
    leaveCurrentTab()
    guard app.leavePrivate() else { return }
    refreshMounted()
    coverPage()
  }

  /// Closes private tabs, and answers how many. They are simply gone, so there is nothing to undo; with the last of them
  /// Private closes too, onto the space underneath.
  @discardableResult
  func closePrivate(_ ids: [String]) -> Int {
    let count = app.closePrivateTabs(ids)
    for id in ids { visited[id] = nil }
    refreshMounted()
    if !inPrivate { coverPage() }
    return count
  }

  /// Several private cards closed at once, or all of them. The message says how many, as nothing can bring them back.
  func closePrivateCards(_ ids: [String]) {
    tabSelection = nil
    let count = closePrivate(ids)
    guard count > 0 else { return }
    showToast(count == 1 ? strings.t("tabs.oneClosed") : strings.t("tabs.closed", ["count": "\(count)"]))
  }

  /// Another side's tab came on screen. One that wasn't kept loaded shows its picture until its page has drawn, rather
  /// than white.
  func coverPage() {
    if overlay == .none, let tab = activeTab, !tab.url.isEmpty { tabSwipe.cover(tab) }
  }

  /// A private page's own look. Its window is dark for Private's sake, so the page is told the theme the others have.
  var privatePageStyle: UIUserInterfaceStyle {
    let chosen = app.preferences.theme.interfaceStyle
    guard chosen == .unspecified else { return chosen }
    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    return scene?.traitCollection.userInterfaceStyle ?? .unspecified
  }
}
