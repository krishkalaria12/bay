import BayCore
import BayDesign
import SwiftUI

/// The tab view's header: the space's name, which opens its editor, search among the tabs, and one menu with what else
/// the space offers.
struct TabViewHeader: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let space: BrowserSpace
  /// Shows the field for a feed's address among the live folders.
  let onFeed: () -> Void
  let onSettings: () -> Void

  static let height = BarSize.target

  var body: some View {
    let name = spaceName(space, strings)
    HStack(spacing: Space.sm) {
      title(name)
      Button { browser.search(inNewTab: true, draft: "@tabs ") } label: { round(.search) }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("search.searchTabs")))
        .accessibilityIdentifier("tab-view-search")
      Menu { choices } label: { round(.more) }
        .accessibilityLabel(Text(verbatim: strings.t("tabs.spaceMenu", ["space": name])))
        .accessibilityIdentifier("tab-view-menu")
    }
  }

  private func title(_ name: String) -> some View {
    let count = browser.switcherTabs.count
    return HStack(spacing: Space.sm) {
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
      Spacer(minLength: 0)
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
    let privately = browser.activeTab?.private == true
    row("spaces.overview", symbol: "square.grid.2x2", id: "space-overview-open") { browser.showSpaceOverview() }
    row("tabsMenu.newSpace", symbol: BayIcon.add.symbol, id: "bar-new-space") { browser.newSpace() }
    row("tabs.editSpace", symbol: "pencil", id: "space-edit-open") { browser.panel = .spaceEdit }
    Divider()
    row("tabs.select", symbol: BayIcon.check.symbol, id: "tab-select") { browser.tabSelection = [] }
      .disabled(browser.selectableTabs.isEmpty)
    row("tabs.archiveAllTabs", symbol: BayIcon.archive.symbol, id: "tab-switcher-archive-all") { browser.archiveAll() }
      .disabled(!browser.canArchiveAll)
    row("tabs.archiveAndClosed", symbol: BayIcon.history.symbol, id: "bar-archive") { browser.openDrawer(archive: true) }
    Divider()
    if !privately {
      Menu { reading } label: { Label(strings.t("reading.options"), systemImage: BayIcon.reader.symbol) }
        .accessibilityIdentifier("reading-options")
      row("feeds.title", symbol: "dot.radiowaves.up.forward", id: "feeds-add", action: onFeed)
    }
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
