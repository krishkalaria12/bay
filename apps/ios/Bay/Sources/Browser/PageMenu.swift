import BayCore
import BayDesign
import SwiftUI

/// The menu itself: what it holds is the core's choice, how each entry looks and what it does is here.
struct PageMenu: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let menu: PageMenuLayout
  let open: (MenuStep) -> Void
  let act: MenuAct
  let onSettings: () -> Void
  let onChecks: (() -> Void)?

  var body: some View {
    let title = strings.t("bar.menu")
    PanelSheet(
      title: title, testID: "page-menu", words: strings.sheetWords(title), onClose: { browser.panel = nil },
      foot: AnyView(MenuFoot(browser: browser, entries: menu.foot, act: act))
    ) {
      VStack(spacing: Space.md) {
        MenuTiles(browser: browser, entries: menu.places, act: act, onSettings: onSettings, onChecks: onChecks)
        if !menu.rows.isEmpty { MenuRows(browser: browser, entries: menu.rows, open: open, act: act) }
        if !menu.actions.isEmpty { MenuTiles(browser: browser, entries: menu.actions, act: act, onSettings: onSettings, onChecks: onChecks) }
      }
    }
  }
}

/// The page tools nobody reaches for often, and putting the tab away.
struct MorePage: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let entries: [PageMenuEntry]
  let open: (MenuStep) -> Void
  let act: MenuAct
  let back: () -> Void

  var body: some View {
    let title = strings.t("bar.more")
    PanelSheet(title: title, testID: "page-more", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: back) {
      MenuRows(browser: browser, entries: entries, open: open, act: act)
    }
  }
}

/// Four tiles side by side, or two and two once their names need the width.
private struct MenuTiles: View {
  @EnvironmentObject private var strings: Strings
  @Environment(\.dynamicTypeSize) private var sizeCategory
  @ObservedObject var browser: BrowserModel
  let entries: [PageMenuEntry]
  let act: MenuAct
  let onSettings: () -> Void
  let onChecks: (() -> Void)?
  /// A hold on Settings opened the check screens, so letting go doesn't open Settings too.
  @State private var checking = false

  var body: some View {
    let across = sizeCategory >= .xxxLarge ? 2 : 4
    VStack(spacing: Space.sm) {
      ForEach(Array(stride(from: 0, to: entries.count, by: across)), id: \.self) { start in
        HStack(alignment: .top, spacing: Space.sm) {
          ForEach(entries[start..<min(start + across, entries.count)], id: \.id) { tile($0) }
        }
      }
    }
  }

  @ViewBuilder private func tile(_ entry: PageMenuEntry) -> some View {
    switch entry.item {
    // The library is a drawer of its own, and closes the menu as it opens.
    case .bookmarks: MenuTile(id: entry.id, icon: .bookmark, label: strings.t("pageMenu.bookmarks")) { browser.openDrawer() }
    case .history: MenuTile(id: entry.id, icon: .history, label: strings.t("pageMenu.history")) { browser.openDrawer(.history) }
    case .downloads: MenuTile(id: entry.id, icon: .download, label: strings.t("pageMenu.downloads")) { browser.openDrawer(.downloads) }
    case .settings:
      MenuTile(id: entry.id, icon: .settings, label: strings.t("pageMenu.settings")) { if !checking { onSettings() } }
        #if DEBUG
          .simultaneousGesture(
            LongPressGesture(minimumDuration: 0.8).onEnded { _ in
              guard let onChecks else { return }
              checking = true
              onChecks()
            })
        #endif
    case .share: MenuTile(id: entry.id, icon: .share, label: strings.t("pageMenu.share"), action: act(browser.share))
    case .save:
      let saved = browser.isBookmarked
      MenuTile(
        id: entry.id, icon: saved ? .bookmarked : .bookmark, label: strings.t("pageMenu.save"), accessibilityLabel: strings.t("pageMenu.bookmark"),
        active: saved
      ) { browser.panel = .save }
    case .find: MenuTile(id: entry.id, icon: .find, label: strings.t("pageMenu.find"), action: act(browser.startFind))
    case .desktopSite:
      let desktop = browser.siteSetting.desktopMode
      MenuTile(
        id: entry.id, icon: .desktop, label: strings.t("pageMenu.desktop"), accessibilityLabel: strings.t("site.desktop"), active: desktop,
        action: act { browser.setDesktop(!desktop) })
    default: EmptyView()
    }
  }
}

/// Rows of the menu, or of More, on one card.
private struct MenuRows: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let entries: [PageMenuEntry]
  let open: (MenuStep) -> Void
  let act: MenuAct

  var body: some View {
    RowGroup {
      ForEach(entries, id: \.id) { entry in
        if entry.id != entries.first?.id { RowDivider() }
        row(entry)
      }
    }
  }

  @ViewBuilder private func row(_ entry: PageMenuEntry) -> some View {
    let id = entry.id
    switch entry.item {
    case .newPrivateTab:
      ActionRow(strings.t("bar.newPrivateTab"), testID: id, icon: .private, action: act { browser.search(inNewTab: true, privately: true) })
    case .reader:
      let reading = browser.readerTab == app.activeTabId
      ChoicesRow(
        label: strings.t(reading ? "pageMenu.readerSettings" : "pageMenu.reader"), testID: id, icon: .reader, enabled: entry.enabled,
        onChoices: { open(.reader) }, action: browser.openReader)
    case .translate:
      let status = browser.translations[app.activeTabId]?.status
      let translated = status == .running
      let label = translated ? "translation.original" : (status == .download ? "translation.setup" : "pageMenu.translate")
      ChoicesRow(
        label: strings.t(label), testID: id, icon: .translate, enabled: entry.enabled,
        onChoices: { open(.translate) }, action: act { browser.translate() })
      let tab = app.activeTabId
      let url = browser.activeUrl
      let rule = app.store.translationPlan(tabId: tab, url: url, source: "", installedTarget: nil)
      if let page = browser.translations[tab] { TranslationMenuRows(browser: browser, page: page) }
      if translated || rule.excluded || rule.detect {
        RowDivider()
        ActionRow(strings.t("translation.never"), testID: "translation-never", toggle: rule.excluded) {
          guard app.activeTabId == tab, browser.activeUrl == url,
                app.store.setTranslationExcluded(tabId: tab, url: url, excluded: !rule.excluded) else { return }
          browser.stopTranslation(tab)
          if rule.excluded { browser.considerTranslation(tab, url: url) }
          browser.objectWillChange.send()
        }
      }
    case .zoom: ZoomRow(zoom: browser.pageZoom, onZoom: browser.setZoom)
    case .siteSettings:
      ActionRow(strings.t("pageMenu.siteSettings"), testID: id, icon: .tune, value: browser.blockedHere, chevron: true) { open(.site) }
    case .more: ActionRow(strings.t("bar.more"), testID: id, icon: .more, chevron: true) { open(.more) }
    case .outline: ActionRow(strings.t("pageMenu.outline"), testID: id, icon: .file, chevron: true) { open(.outline) }
    case .compareSources: ActionRow(strings.t("compare.title"), testID: id, icon: .globe, chevron: true) { open(.compare) }
    case .pinToStart:
      let pinned = browser.isPinned
      ActionRow(strings.t(pinned ? "pageMenu.unpin" : "pageMenu.pinToStart"), testID: id, icon: pinned ? .unpin : .pin, action: act(browser.togglePin))
    case .hideElements:
      ActionRow(
        strings.t("pageMenu.hideElements"), testID: id, icon: .hide, detail: strings.t("pageMenu.hideElements.detail"),
        action: act { browser.startPicking(.hide) })
    case .showHidden:
      let hidden = browser.activeHidden.count
      ActionRow(
        hidden == 1 ? strings.t("pageMenu.hiddenOne") : strings.t("pageMenu.hiddenMany", ["count": "\(hidden)"]), testID: id, icon: .visibility,
        action: act(browser.showHidden))
    case .copyMarkdown:
      ActionRow(
        strings.t("pageMenu.markdown"), testID: id, icon: .markdown, detail: strings.t("pageMenu.markdown.detail"), action: act(browser.copyMarkdown))
    case .archiveTab:
      ActionRow(strings.t("pageMenu.archiveTab"), testID: id, icon: .archive, action: act { browser.archive(app.activeTabId) })
    case .closeTab:
      ActionRow(strings.t("pageMenu.closeTab"), testID: id, icon: .close, action: act { browser.discard(app.activeTabId) })
    case .inspect:
      ActionRow(
        strings.t("pageMenu.inspect"), testID: id, icon: .inspect, detail: strings.t("pageMenu.inspect.detail"),
        action: act { browser.startPicking(.inspect) })
    default: EmptyView()
    }
  }
}

extension BrowserModel {
  /// What blocking did on this page, the thing its site's settings are most often opened to see; nil when nothing.
  var blockedHere: String? {
    let count = blocked[app.activeTabId] ?? 0
    guard blocking == .on, count > 0 else { return nil }
    return count == 1 ? strings.t("pageMenu.blockedOne") : strings.t("pageMenu.blockedCount", ["count": "\(count)"])
  }
}

/// A rounded square with an icon over its label, four to a row.
struct MenuTile: View {
  let id: String
  let icon: BayIcon
  let label: String
  var accessibilityLabel: String?
  var active = false
  let action: () -> Void

  private static let height: CGFloat = 76

  var body: some View {
    Button(action: action) {
      VStack(spacing: Space.xs) {
        BayIconView(icon, size: IconSize.control, color: active ? BayColor.accent : BayColor.foreground)
        // A quarter of the screen is narrow for some languages, whose longest names shrink a little before they'd be cut.
        BayText(label, variant: .caption, weight: .medium, tone: active ? .accent : .default)
          .lineLimit(2).minimumScaleFactor(0.8).multilineTextAlignment(.center)
      }
      .padding(Space.xs)
      .frame(maxWidth: .infinity, minHeight: Self.height)
      .background(active ? BayColor.accent.opacity(0.15) : BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: accessibilityLabel ?? label))
    .accessibilityAddTraits(active ? .isSelected : [])
    .accessibilityIdentifier(id)
  }
}

/// A row that does its main thing when tapped, with its other choices a step in behind the two arrows at its end.
private struct ChoicesRow: View {
  @EnvironmentObject private var strings: Strings
  let label: String
  let testID: String
  let icon: BayIcon
  let enabled: Bool
  let onChoices: () -> Void
  let action: () -> Void

  var body: some View {
    HStack(spacing: 0) {
      ActionRow(label, testID: testID, icon: icon, action: action)
      Button(action: onChoices) {
        BayIconView(.unfold, size: IconSize.small, color: BayColor.muted)
          .frame(width: 52)
          .frame(minHeight: Row.height)
          .contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: "\(label), \(strings.t("bar.more"))"))
      .accessibilityIdentifier("\(testID)-choices")
    }
    .disabled(!enabled)
    .opacity(enabled ? 1 : 0.4)
  }
}

/// Page zoom, a tenth at a time, kept for this site.
struct ZoomRow: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let zoom: Int
  var ids = (smaller: "page-zoom-out", value: "page-zoom-value", larger: "page-zoom-in")
  let onZoom: (Int) -> Void

  var body: some View {
    let usual = Int(app.preferences.textSize)
    ControlRow(strings.t("site.zoom"), icon: .textSize) {
      ZoomControl(percent: zoom, usual: usual, text: strings.percent(zoom), words: strings.zoomWords(usual: usual), ids: ids, change: onZoom)
    }
  }
}
