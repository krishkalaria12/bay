import BayCore
import BayDesign
import SwiftUI

/// What a keyboard's keys do in the browser. The system shows them in its list while ⌘ is held down, and in the menu bar
/// where an iPad has one. ⌘, isn't among them: iPadOS opens its own Settings app with it.
enum BrowserKey: CaseIterable {
  case address, back, forward, reload, stop, find, findNext, findPrevious, zoomIn, zoomOut, zoomReset, reader, save
  case newTab, newPrivateTab, closeTab, reopenTab, tabs, nextTab, previousTab, lastTab, nextSpace, previousSpace
  case history, bookmarks, downloads

  static let page: [BrowserKey] = [
    .address, .back, .forward, .reload, .stop, .find, .findNext, .findPrevious, .zoomIn, .zoomOut, .zoomReset, .reader, .save,
  ]
  static let tab: [BrowserKey] = [.newTab, .newPrivateTab, .closeTab, .reopenTab, .tabs, .nextTab, .previousTab]
  static let spaces: [BrowserKey] = [.nextSpace, .previousSpace]
  static let library: [BrowserKey] = [.history, .bookmarks, .downloads]

  var title: String {
    switch self {
    case .address: return "keys.address"
    case .back: return "pageMenu.back"
    case .forward: return "pageMenu.forward"
    case .reload: return "pageMenu.reload"
    case .stop: return "pageMenu.stop"
    case .find: return "find.placeholder"
    case .findNext: return "find.next"
    case .findPrevious: return "find.previous"
    case .zoomIn: return "settings.zoom.in"
    case .zoomOut: return "settings.zoom.out"
    case .zoomReset: return "settings.zoom.reset"
    case .reader: return "pageMenu.showReader"
    case .save: return "keys.save"
    case .newTab: return "bar.newTab"
    case .newPrivateTab: return "bar.newPrivateTab"
    case .closeTab: return "pin.close"
    case .reopenTab: return "bar.reopenTab"
    case .tabs: return "keys.tabs"
    case .nextTab: return "bar.nextTab"
    case .previousTab: return "bar.previousTab"
    case .lastTab: return "keys.lastTab"
    case .nextSpace: return "keys.nextSpace"
    case .previousSpace: return "keys.previousSpace"
    case .history: return "history.title"
    case .bookmarks: return "bookmarks.title"
    case .downloads: return "downloads.title"
    }
  }

  var shortcut: KeyboardShortcut {
    switch self {
    case .address: return .init("l")
    case .back: return .init("[")
    case .forward: return .init("]")
    case .reload: return .init("r")
    case .stop: return .init(".")
    case .find: return .init("f")
    case .findNext: return .init("g")
    case .findPrevious: return .init("g", modifiers: [.command, .shift])
    case .zoomIn: return .init("+")
    case .zoomOut: return .init("-")
    case .zoomReset: return .init("0")
    case .reader: return .init("r", modifiers: [.command, .shift])
    case .save: return .init("d")
    case .newTab: return .init("t")
    case .newPrivateTab: return .init("n", modifiers: [.command, .shift])
    case .closeTab: return .init("w")
    case .reopenTab: return .init("t", modifiers: [.command, .shift])
    case .tabs: return .init("\\", modifiers: [.command, .shift])
    case .nextTab: return .init(.tab, modifiers: .control)
    case .previousTab: return .init(.tab, modifiers: [.control, .shift])
    case .lastTab: return .init("9")
    case .nextSpace: return .init(.rightArrow, modifiers: [.command, .control])
    case .previousSpace: return .init(.leftArrow, modifiers: [.command, .control])
    // ⌘H is the iPad's own way to the Home Screen.
    case .history: return .init("y")
    case .bookmarks: return .init("o", modifiers: [.command, .shift])
    case .downloads: return .init("j")
    }
  }

  /// ⌘1 to ⌘8 go to a tab by its place.
  static let numbered = 1...8

  static func shortcut(tab number: Int) -> KeyboardShortcut { .init(KeyEquivalent(Character("\(number)"))) }
}

/// The browser's keys as the system lists them: the page's, the tabs' and the Library's.
struct BrowserCommands: Commands {
  let strings: Strings
  let browser: BrowserModel

  var body: some Commands {
    CommandGroup(replacing: .newItem) {}
    // Its Close would take ⌘W for the window.
    CommandGroup(replacing: .saveItem) {}
    CommandMenu(Text(verbatim: strings.t("pageMenu.title"))) {
      ForEach(BrowserKey.page, id: \.self, content: key)
    }
    CommandMenu(Text(verbatim: strings.t("bar.tabs"))) {
      ForEach(BrowserKey.tab, id: \.self, content: key)
      ForEach(BrowserKey.numbered, id: \.self) { number in
        Button(strings.t("keys.tab", ["number": "\(number)"])) { browser.press(tab: number) }
          .keyboardShortcut(BrowserKey.shortcut(tab: number))
      }
      key(.lastTab)
      ForEach(BrowserKey.spaces, id: \.self, content: key)
    }
    CommandMenu(Text(verbatim: strings.t("library.title"))) {
      ForEach(BrowserKey.library, id: \.self, content: key)
    }
  }

  private func key(_ key: BrowserKey) -> some View {
    Button(strings.t(key.title)) { browser.press(key) }.keyboardShortcut(key.shortcut)
  }
}

/// A key that belongs to what shows rather than to the system's lists.
struct PlainKey: View {
  private let key: KeyEquivalent
  private let modifiers: EventModifiers
  private let action: () -> Void

  init(_ key: KeyEquivalent, modifiers: EventModifiers = [], action: @escaping () -> Void) {
    self.key = key
    self.modifiers = modifiers
    self.action = action
  }

  var body: some View {
    Button("", action: action)
      .keyboardShortcut(key, modifiers: modifiers)
      .opacity(0)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}

extension View {
  /// Esc while a field in here has the keyboard, which keeps the key to itself. SwiftUI hears it from iOS 17.
  @ViewBuilder func onFieldEscape(_ action: @escaping () -> Void) -> some View {
    if #available(iOS 17, *) {
      onKeyPress(.escape) {
        // SwiftUI delivers this while updating the focused field. Dismiss it after the update.
        Task { @MainActor in action() }
        return .handled
      }
    } else {
      self
    }
  }
}

extension BrowserModel {
  /// Under Settings, a sheet or the Library the browser is out of reach, and a locked Private gives nothing away.
  private var takesKeys: Bool { app.preferences.welcomed && !covered && panel == nil && !drawerOpen && !tabChoicesLocked }

  func press(tab number: Int) {
    guard takesKeys, app.tabs.indices.contains(number - 1) else { return }
    goToTab(app.tabs[number - 1])
  }

  func press(_ key: BrowserKey) {
    guard takesKeys else { return }
    holdMenu.close()
    if overlay == .search, BrowserKey.library.contains(key) { dismissSearch() }
    switch key {
    case .address: if overlay != .search { searchFromBar() }
    case .newTab: searchNewTab(privately: inPrivate)
    case .newPrivateTab: searchNewTab(privately: true)
    case .closeTab:
      if overlay == .search { dismissSearch() }
      else if let tab = activeTab { tab.private ? discard(tab.id) : archive(tab.id) }
    case .reopenTab: if !inPrivate, let lastClosed { restoreArchived(lastClosed) }
    case .tabs:
      switch overlay {
      case .none: lift.open()
      case .search: dismissSearch()
      case .tabs: escape()
      }
    case .nextTab: stepTab(1)
    case .previousTab: stepTab(-1)
    case .lastTab: app.tabs.last.map(goToTab)
    case .nextSpace: stepSpace(1)
    case .previousSpace: stepSpace(-1)
    case .history: openDrawer(.history)
    case .bookmarks: openDrawer(.bookmarks)
    case .downloads: openDrawer(.downloads)
    default: if overlay == .none, hasPage { pressOnPage(key) }
    }
  }

  private func pressOnPage(_ key: BrowserKey) {
    switch key {
    case .back: goBack()
    case .forward: goForward()
    case .reload: reload()
    case .stop: stop()
    case .find: startFind()
    case .findNext: if find == nil { startFind() } else { findStep(.next) }
    case .findPrevious: if find == nil { startFind() } else { findStep(.previous) }
    case .zoomIn: setZoom(ZoomControl.next(pageZoom, up: true))
    case .zoomOut: setZoom(ZoomControl.next(pageZoom, up: false))
    case .zoomReset: setZoom(Int(app.preferences.textSize))
    case .reader: openReader()
    case .save: if isBookmarked { panel = .save } else { toggleBookmark() }
    default: break
    }
  }

  /// Whether something of Bay's is open over the page for Esc to close. A sheet and search close themselves.
  var escapes: Bool {
    !covered && panel == nil && overlay != .search && (drawerOpen || holdMenu.isOpen || find != nil || picking != nil || overlay == .tabs)
  }

  func escape() {
    if drawerOpen {
      closeDrawer()
    } else if holdMenu.isOpen {
      holdMenu.close()
    } else if overlay == .tabs {
      if tabSelection != nil { tabSelection = nil }
      else if inPrivate && activeTab == nil { leavePrivate() }
      else { lift.close() }
    } else if picking != nil {
      endPicking()
    } else {
      endFind()
    }
  }

  /// The tab `step` places on, and past the last one the first again.
  private func stepTab(_ step: Int) {
    if let tab = tabSwipe.beside(step) ?? (step > 0 ? app.tabs.first : app.tabs.last) { goToTab(tab) }
  }

  private func goToTab(_ tab: BrowserTab) {
    guard tab.id != app.activeTabId || overlay != .none else { return }
    if overlay == .none {
      if hasPage { capture(app.activeTabId) }
      if tab.snapshot != nil { tabSwipe.cover(tab) }
    }
    activate(tab.id)
  }

  private func stepSpace(_ step: Int) {
    guard !inPrivate, let here = app.spaces.firstIndex(where: { $0.id == app.activeSpaceId }), app.spaces.indices.contains(here + step) else { return }
    switchSpace(app.spaces[here + step].id)
  }
}
