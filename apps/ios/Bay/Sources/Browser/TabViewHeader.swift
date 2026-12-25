import BayCore
import BayDesign
import SwiftUI

/// The tab view's header: the space's name, which opens its editor, search among the tabs, and one menu with what else
/// the space offers. Private has its own name there, and what can be done with its tabs.
struct TabViewHeader: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  /// The space showing; nil in Private.
  let space: BrowserSpace?
  /// Shows the field for a feed's address among the live folders.
  let onFeed: () -> Void
  let onSettings: () -> Void

  static let height = BarSize.target

  var body: some View {
    let name = space.map { spaceName($0, strings) } ?? strings.t("tabs.private")
    HStack(spacing: Space.sm) {
      if let space { title(space, name) } else { privateTitle(name) }
      count
      Spacer(minLength: 0)
      Button { browser.search(inNewTab: true, privately: space == nil, draft: "@tabs ") } label: { round(.search) }
        .buttonStyle(.pressFeedback)
        .disabled(browser.tabChoicesLocked)
        .accessibilityLabel(Text(verbatim: strings.t("search.searchTabs")))
        .accessibilityIdentifier("tab-view-search")
      Menu {
        if space == nil { privateChoices } else { choices }
      } label: { round(.more) }
        .accessibilityLabel(Text(verbatim: strings.t("tabs.spaceMenu", ["space": name])))
        .accessibilityIdentifier("tab-view-menu")
    }
  }

  private func title(_ space: BrowserSpace, _ name: String) -> some View {
    Button { browser.panel = .spaceEdit } label: {
      HStack(spacing: Space.sm) {
        SpaceGlyph(space: space, name: name, size: 30)
        BayText(name, variant: .title).lineLimit(1)
          .accessibilityAddTraits(.isHeader)
          .accessibilityIdentifier("tab-switcher-space")
      }
      .frame(minHeight: Self.height)
      .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: strings.t("space.edit.title", ["name": name])))
    .accessibilityIdentifier("tab-switcher-icon")
  }

  private func privateTitle(_ name: String) -> some View {
    HStack(spacing: Space.sm) {
      BayIconView(.private, size: IconSize.control, color: PrivateColor.ink).frame(width: 30)
      BayText(name, variant: .title).lineLimit(1)
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("tab-switcher-private")
    }
    .frame(minHeight: Self.height)
  }

  @ViewBuilder private var count: some View {
    let count = browser.tabChoicesLocked ? 0 : browser.switcherTabs.count
    if count > 0 {
      BayText(
        count == 1 ? strings.t("tabs.one") : strings.t("tabs.count", ["count": "\(count)"]), variant: .footnote, weight: .medium,
        tone: .overWallpaper
      )
      .lineLimit(1)
      // The name keeps its room first when the text is large.
      .layoutPriority(-1)
      .accessibilityIdentifier("tab-switcher-count")
    }
  }

  private func round(_ icon: BayIcon) -> some View {
    BayIconView(icon, size: IconSize.row, color: BayColor.foreground)
      .frame(width: Self.height, height: Self.height)
      .background(BayColor.fill, in: Circle())
      .contentShape(Circle())
  }

  /// Divided by lines, not sections: a menu's section takes its rows' ids away.
  @ViewBuilder private var choices: some View {
    row("spaces.overview", symbol: "square.grid.2x2", id: "space-overview-open") { browser.showSpaceOverview() }
    row("tabsMenu.newSpace", symbol: BayIcon.add.symbol, id: "bar-new-space") { browser.newSpace() }
    row("tabs.editSpace", symbol: "pencil", id: "space-edit-open") { browser.panel = .spaceEdit }
    Divider()
    selectRow
    row("tabs.archiveAllTabs", symbol: BayIcon.archive.symbol, id: "tab-switcher-archive-all") { browser.archiveAll() }
      .disabled(!browser.canArchiveAll)
    row("tabs.archiveAndClosed", symbol: BayIcon.history.symbol, id: "bar-archive") { browser.openDrawer(archive: true) }
    Divider()
    Menu { reading } label: { Label(strings.t("reading.options"), systemImage: BayIcon.reader.symbol) }
      .accessibilityIdentifier("reading-options")
    row("feeds.title", symbol: "dot.radiowaves.up.forward", id: "feeds-add", action: onFeed)
    settingsRow
  }

  @ViewBuilder private var privateChoices: some View {
    selectRow
    row("private.closeAll", symbol: BayIcon.close.symbol, id: "private-close-all") {
      browser.closePrivateCards(browser.switcherTabs.map(\.id))
    }
    .disabled(browser.tabChoicesLocked || browser.switcherTabs.isEmpty)
    Divider()
    settingsRow
  }

  private var selectRow: some View {
    row("tabs.select", symbol: BayIcon.check.symbol, id: "tab-select") { browser.tabSelection = [] }
      .disabled(browser.tabChoicesLocked || browser.selectableTabs.isEmpty)
  }

  private var settingsRow: some View {
    row("bar.settings", symbol: BayIcon.settings.symbol, id: "tab-switcher-settings", action: onSettings)
  }

  private func row(_ words: String, symbol: String, id: String, action: @escaping () -> Void) -> some View {
    Button(action: action) { Label(strings.t(words), systemImage: symbol) }
      .accessibilityIdentifier(id)
  }

  /// The pages left half read, and whether Bay remembers the place.
  @ViewBuilder private var reading: some View {
    let unfinished = app.tabs.filter { browser.readingPercent($0, unfinishedOnly: true) > 0 }
    if !unfinished.isEmpty {
      Section(header: Text(verbatim: strings.t("reading.continue"))) {
        ForEach(unfinished.sorted { $0.lastVisit > $1.lastVisit }.prefix(3), id: \.id) { tab in
          Button { browser.continueReading(tab) } label: {
            Text(verbatim: tab.title.isEmpty ? displayUrl(url: tab.url) : tab.title)
            Text(verbatim: strings.t("reading.percent", ["percent": "\(browser.readingPercent(tab))"]))
          }
          .accessibilityIdentifier("reading-continue-\(tab.id)")
        }
      }
    }
    Toggle(isOn: Binding(get: { app.reading.enabled() }, set: { browser.setReadingEnabled($0) })) {
      Text(verbatim: strings.t("reading.progress"))
    }
    .accessibilityIdentifier("reading-progress")
  }
}
