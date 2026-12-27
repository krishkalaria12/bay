import BayCore
import BayDesign
import SwiftUI

/// A step in from the page menu, or for `site` what its sheet opened on.
enum MenuStep: Hashable { case more, outline, compare, reader, translate, site, font, routes, repair, clear }

/// The page menu, which grows up out of the bar and keeps the bar's row as its foot: Bay's own places on top, then this
/// page's reading and its site, then what's done to a page most, nearest the thumb. More, Site settings and every list
/// of choices are a step in, on the same sheet. Site settings opened from the search is the same sheet starting there.
struct MenuSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  /// The stand-in check screens behind a hold on Settings, in debug builds.
  let onChecks: (() -> Void)?
  @State private var steps: [MenuStep]
  @State private var outline: BrowserModel.Outline?
  /// What clearing the site would remove, read before it's asked about.
  @State private var removal: BrowserModel.SiteRemoval?
  private let first: MenuStep?

  /// `first` is where the sheet opens, the menu itself without one.
  init(browser: BrowserModel, first: MenuStep? = nil, onSettings: @escaping () -> Void, onChecks: (() -> Void)? = nil) {
    self.browser = browser
    self.first = first
    self.onSettings = onSettings
    self.onChecks = onChecks
    _steps = State(initialValue: first.map { [$0] } ?? [])
  }

  var body: some View {
    let step = shown
    SheetLevels(step, depth: step == nil ? 0 : steps.count) { page(step) }
      .loadOutline(browser, into: $outline)
      // What was about to be cleared, or where links would open, belonged to the page that was there.
      .onChange(of: browser.activeUrl) { _ in leave([.clear, .routes, .compare]) }
      .onChange(of: app.activeTabId) { _ in steps = first.map { [$0] } ?? [] }
  }

  /// The step whose page can be drawn: one whose subject has gone gives way to the page it was opened from.
  private var shown: MenuStep? {
    switch steps.last {
    case .outline where outline == nil: return .more
    case .clear where removal == nil, .routes where routeDomain == nil: return .site
    case let step: return step
    }
  }

  private var routeDomain: String? {
    browser.activeTab?.private == false ? linkDomain(url: browser.activeUrl) : nil
  }

  @ViewBuilder private func page(_ step: MenuStep?) -> some View {
    switch step {
    case nil:
      PageMenu(browser: browser, menu: menu, open: open, act: act, onSettings: act(onSettings), onChecks: onChecks.map { act($0) })
    case .more: MorePage(browser: browser, entries: menu.more, open: open, act: act, back: back)
    case .outline:
      if let outline { OutlinePage(browser: browser, outline: outline, back: back) }
    case .compare: ComparisonSheet(browser: browser, back: back)
    case .reader: ReaderChoices(browser: browser, act: act, back: back)
    case .translate: TranslateChoices(browser: browser, act: act, back: back)
    case .site:
      SiteSettingsPage(
        browser: browser, open: open, act: act, onSettings: act(onSettings), onClear: askToClear, back: canGoBack ? { back() } : nil)
    case .font: SiteFontChoices(browser: browser, back: back)
    case .routes:
      if let domain = routeDomain { SpaceRoutes(domain: domain, back: back, close: close) }
    case .repair: SiteRepairs(browser: browser, back: back)
    case .clear:
      if let removal { SiteClearing(removal: removal, close: close, back: back) }
    }
  }

  /// What the core puts in the menu for the page showing.
  private var menu: PageMenuLayout {
    let navigation = browser.activeNavigation
    let web = isWebUrl(value: browser.activeUrl)
    return pageMenu(
      context: PageMenuContext(
        page: browser.hasPage, privately: browser.activeTab?.private == true, canGoBack: navigation.canGoBack || browser.canReturnToFolder,
        canGoForward: navigation.canGoForward, loading: navigation.isLoading, reader: web, translate: web, outline: outline != nil,
        hidden: !browser.activeHidden.isEmpty))
  }

  private var canGoBack: Bool { steps.count > (first == nil ? 0 : 1) }

  private func open(_ step: MenuStep) { steps.append(step) }

  private func back() {
    if canGoBack { steps.removeLast() }
  }

  private func leave(_ gone: Set<MenuStep>) {
    removal = nil
    if let last = steps.last, gone.contains(last) { back() }
  }

  private func close() { browser.panel = nil }

  /// Closes the sheet, then does what was picked.
  private func act(_ action: @escaping () -> Void) -> () -> Void {
    {
      close()
      action()
    }
  }

  private func askToClear() {
    browser.prepareSiteRemoval { found in
      guard shown == .site else { return }
      removal = found
      open(.clear)
    }
  }
}

/// Closes the menu's sheet around what was picked.
typealias MenuAct = (@escaping () -> Void) -> () -> Void

/// The page's headings.
private struct OutlinePage: View {
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  let outline: BrowserModel.Outline
  let back: () -> Void

  var body: some View {
    let title = strings.t("pageMenu.outline")
    PanelSheet(title: title, testID: "outline-sheet", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: back) {
      RowGroup {
        ForEach(outline.rows.indices, id: \.self) { index in
          let heading = outline.rows[index]
          ActionRow(heading.label, testID: "outline-\(index)", inset: Space.lg + CGFloat(min(5, max(0, heading.depth))) * Space.md) {
            browser.jumpToHeading(outline, index: index)
          }
        }
      }
    }
  }
}

/// Reader's other choices: out of it, and always reading this site in it.
private struct ReaderChoices: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let act: MenuAct
  let back: () -> Void

  var body: some View {
    let title = strings.t("pageMenu.reader")
    let reading = browser.readerTab == app.activeTabId
    let here = browser.siteSetting.reader
    PanelSheet(title: title, testID: "reader-choices", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: back) {
      RowGroup {
        ActionRow(strings.t(reading ? "pageMenu.readerSettings" : "pageMenu.showReader"), testID: "reader-open", icon: .reader, action: browser.openReader)
        RowDivider()
        if reading {
          ActionRow(strings.t("reader.exit"), testID: "reader-exit", icon: .close, action: act(browser.exitReader))
          RowDivider()
        }
        ActionRow(strings.t("site.reader"), testID: "reader-here", icon: .globe, toggle: here) {
          browser.changeSiteSetting { $0.reader = !here }
        }
      }
    }
  }
}

/// The languages to read the page in, the app's own first.
private struct TranslateChoices: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let act: MenuAct
  let back: () -> Void

  var body: some View {
    let title = strings.t("pageMenu.translatePage")
    let all = locales()
    let current = strings.locale
    let languages = all.filter { $0.id == current } + all.filter { $0.id != current }
    ChoiceSheet(
      title: title, testID: "translate-choices", words: strings.sheetWords(title),
      choices: languages.map { Choice(id: $0.id, label: $0.name, testID: "translate-to-\($0.id)") }, selected: nil,
      onClose: { browser.panel = nil }, onBack: back
    ) { id in act { browser.translate(to: id) }() }
  }
}

extension View {
  /// Reads the page's headings, and again once it has loaded; nil when it has none.
  func loadOutline(_ browser: BrowserModel, into outline: Binding<BrowserModel.Outline?>) -> some View {
    let identity = [browser.activeTab?.id, browser.activeUrl, browser.readerTab, String(browser.activeNavigation.isLoading)]
    return task(id: identity) {
      outline.wrappedValue = nil
      let headings = await browser.pageOutline()
      if !Task.isCancelled { outline.wrappedValue = headings }
    }
  }
}
