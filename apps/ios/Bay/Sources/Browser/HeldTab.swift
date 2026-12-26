import BayCore
import BayDesign
import SwiftUI

/// Where in a held tab's sheet one is: a step in from its list, or `pin` when the sheet opened on it.
private enum HeldStep: Hashable { case pin, group, pair, space, more, life }

/// What to do with a tab whose card was held: pin, group or pair it, move it to another space, copy its link, the rest
/// under More, and Close nearest the thumb; whether it sleeps is the last line. Pinning a page from its menu opens the
/// same sheet straight on the pin.
struct HeldTabSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let tab: BrowserTab
  private let floor: Int
  @State private var steps: [HeldStep]

  init(browser: BrowserModel, tab: BrowserTab) {
    self.browser = browser
    self.tab = tab
    let held = browser.overlay == .tabs
    floor = held ? 0 : 1
    _steps = State(initialValue: held ? [] : [.pin])
  }

  var body: some View {
    let step = steps.last
    SheetLevels(step, depth: steps.count) { page(step) }
      .modifier(TabMoveConfirmation(browser: browser, inPanel: true))
  }

  @ViewBuilder private func page(_ step: HeldStep?) -> some View {
    switch step {
    case nil: main
    case .pin: PinPage(browser: browser, tab: tab, title: title, back: canGoBack ? { back() } : nil)
    case .group: groupPage
    case .pair: pairPage
    case .space: spacePage
    case .more: morePage
    case .life: lifePage
    }
  }

  private var title: String { tab.title.isEmpty ? displayUrl(url: tab.url) : tab.title }
  private var canGoBack: Bool { steps.count > floor }
  private func open(_ step: HeldStep) { steps.append(step) }
  private func back() { if canGoBack { steps.removeLast() } }
  private func close() { browser.panel = nil }

  /// Closes the sheet, then does what was picked.
  private func act(_ action: @escaping () -> Void) -> () -> Void {
    {
      close()
      action()
    }
  }

  // MARK: The list

  private var main: some View {
    let offers = HeldOffer.offers(
      privately: tab.private, pinned: browser.pinForTab(tab) != nil, pairable: !pairs.isEmpty, spaces: app.spaces.count)
    return PanelSheet(title: title, testID: "pin-menu", words: strings.sheetWords(title), onClose: close, header: AnyView(TabHeader(tab: tab, title: title))) {
      RowGroup {
        ForEach(offers, id: \.self) { offer in
          if offer != offers.first { RowDivider() }
          row(offer)
        }
      }
      RowGroup {
        ActionRow(lifeStatus, testID: "tab-life", icon: .dark, chevron: true) { open(.life) }
      }
      .padding(.top, Space.sm)
    }
  }

  @ViewBuilder private func row(_ offer: HeldOffer) -> some View {
    switch offer {
    case .pin:
      let kind = browser.pinForTab(tab)?.kind
      ActionRow(
        strings.t("pin.pinAs"), testID: "tab-sheet-pin", icon: .pin,
        value: kind.map { strings.t($0 == .essential ? "pin.essentialShort" : "pin.pinned") }, chevron: true) { open(.pin) }
    case .group:
      ActionRow(strings.t("tabGroup.group"), testID: "tab-sheet-group", icon: .tabs, value: browser.group(for: tab.id)?.title, chevron: true) { open(.group) }
    case .pair: ActionRow(strings.t("tabPair.create"), testID: "tab-sheet-pair", icon: .unfold, chevron: true) { open(.pair) }
    case .space: ActionRow(strings.t("tabSheet.moveToSpace"), testID: "tab-sheet-space", icon: .globe, chevron: true) { open(.space) }
    case .copy: ActionRow(strings.t("pageMenu.copyLink"), testID: "tab-sheet-copy", icon: .link, action: act { browser.copy(tab.url) })
    case .more: ActionRow(strings.t("bar.more"), testID: "tab-sheet-more", icon: .more, chevron: true) { open(.more) }
    case .close: ActionRow(strings.t("pin.close"), testID: "pin-menu-close-tab", icon: .close, action: act { browser.discard(tab.id) })
    }
  }

  // MARK: A step in

  /// The groups it can join, a new one with tabs picked beside it, and leaving the one it's in.
  private var groupPage: some View {
    let title = strings.t("tabGroup.group")
    let current = browser.group(for: tab.id)
    return PanelSheet(title: title, testID: "tab-group", words: strings.sheetWords(title), onClose: close, onBack: back) {
      RowGroup {
        ForEach(app.tabGroups.filter { $0.id != current?.id }, id: \.id) { group in
          ActionRow(
            strings.t("tabGroup.addTo", ["name": group.title]), testID: "tab-group-add-\(group.id)",
            leading: AnyView(Circle().fill(spaceColor(group.color)).frame(width: 14, height: 14).frame(width: IconSize.control)),
            action: act {
              browser.saveGroup(TabGroupDraft(ids: [tab.id], group: group), title: group.title, color: group.color, collapsed: group.collapsed)
            })
          RowDivider()
        }
        if current != nil {
          ActionRow(strings.t("tabGroup.remove"), testID: "tab-group-remove", icon: .minus, action: act { browser.ungroup([tab.id]) })
          RowDivider()
        }
        // A group is two tabs at least: the others are picked in the grid, this one already ticked.
        ActionRow(strings.t("tabGroup.create"), testID: "tab-group-new", icon: .add, action: act { browser.tabSelection = [tab.id] })
      }
    }
  }

  /// The tabs it can stand beside, on a screen wide enough for two.
  private var pairs: [BrowserTab] {
    guard browser.widePairs else { return [] }
    return TabPair.choices(for: tab.id, tabs: app.tabs, pinTabs: app.pinTabs, pairs: app.tabPairs)
  }

  private var pairPage: some View {
    let title = strings.t("tabPair.create")
    let choices = pairs
    return PanelSheet(title: title, testID: "tab-pair", words: strings.sheetWords(title), onClose: close, onBack: back) {
      RowGroup {
        ForEach(choices, id: \.id) { other in
          if other.id != choices.first?.id { RowDivider() }
          ActionRow(
            other.title.isEmpty ? siteName(url: other.url) : other.title, testID: "tab-pair-with-\(other.id)", detail: displayUrl(url: other.url),
            leading: AnyView(SiteIcon(url: other.url, size: IconSize.control)), action: act { browser.pairTabs(tab.id, other.id) })
        }
      }
    }
  }

  private var spacePage: some View {
    let title = strings.t("tabSheet.moveToSpace")
    let spaces = app.spaces.filter { $0.id != tab.spaceId }
    return PanelSheet(title: title, testID: "tab-move", words: strings.sheetWords(title), onClose: close, onBack: back) {
      RowGroup {
        ForEach(spaces, id: \.id) { space in
          if space.id != spaces.first?.id { RowDivider() }
          let name = spaceName(space, strings)
          ActionRow(name, testID: "tab-move-\(space.id)", leading: AnyView(SpaceGlyph(space: space, name: name, size: 24))) { browser.moveTab(tab, to: space.id) }
        }
      }
    }
  }

  /// What's done to a tab less often: sent, copied, or put elsewhere among the others by hand.
  private var morePage: some View {
    let title = strings.t("bar.more")
    let tabs = browser.switcherTabs
    let index = tabs.firstIndex { $0.id == tab.id }
    return PanelSheet(title: title, testID: "tab-more", words: strings.sheetWords(title), onClose: close, onBack: back) {
      RowGroup {
        ActionRow(strings.t("pageMenu.share"), testID: "tab-sheet-share", icon: .share, action: act { browser.share(tab.url) })
        RowDivider()
        ActionRow(strings.t("tabSheet.duplicate"), testID: "tab-sheet-duplicate", icon: .copy, action: act { browser.duplicate(tab) })
        if !tab.private {
          if browser.pinForTab(tab) == nil {
            RowDivider()
            ActionRow(strings.t("tabGroup.select"), testID: "tab-sheet-select", icon: .check, action: act { browser.tabSelection = [tab.id] })
          }
          if tabs.count > 1, let index {
            RowDivider()
            ActionRow(strings.t("pin.earlier"), testID: "tab-earlier", icon: .back, disabled: index == 0, action: move(from: index, by: -1, in: tabs))
            RowDivider()
            ActionRow(
              strings.t("pin.later"), testID: "tab-later", icon: .forward, disabled: index + 1 == tabs.count, action: move(from: index, by: 1, in: tabs))
          }
        }
      }
    }
  }

  private func move(from index: Int, by step: Int, in tabs: [BrowserTab]) -> () -> Void {
    act {
      guard tabs.indices.contains(index + step) else { return }
      browser.reorderTab(tab.id, beside: tabs[index + step].id, after: step > 0)
    }
  }

  // MARK: Sleep

  /// Whether the tab sleeps, and what keeps it awake: the live reason, including a change while the sheet is open.
  private var lifeStatus: String {
    let reason = browser.reason(for: tab)
    let status = strings.t("tabLife.\(reason)")
    return Self.keepsAwake.contains(reason) ? strings.t("tabLife.protected") + " · " + status : status
  }

  private static let keepsAwake: Set = ["draft", "transfer", "call", "pip", "media", "kept"]

  private var lifePage: some View {
    let reason = browser.reason(for: tab)
    let kept = browser.keptAwake.contains(tab.id)
    return PanelSheet(title: title, testID: "tab-life-page", words: strings.sheetWords(title), onClose: close, onBack: back) {
      BayText(lifeStatus, variant: .footnote, weight: .semibold, tone: .muted)
        .padding(.horizontal, Space.lg).padding(.bottom, Space.sm)
        .accessibilityIdentifier("tab-life-status")
      RowGroup {
        if reason == "sleeping" {
          ActionRow(strings.t("tabLife.wake"), testID: "tab-life-wake", icon: .play) { browser.wake(tab) }
          RowDivider()
        } else if reason == "warm" {
          ActionRow(strings.t("tabLife.sleep"), testID: "tab-life-sleep", icon: .dark) { browser.sleep(tab) }
          RowDivider()
        }
        ActionRow(strings.t(kept ? "tabLife.allowSleep" : "tabLife.keep"), testID: kept ? "tab-life-allow" : "tab-life-keep", icon: .shield) {
          browser.toggleKeepAwake(tab)
        }
      }
      BayText(strings.t("tabLife.help"), variant: .footnote, tone: .muted)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, Space.lg).padding(.top, Space.sm)
        .accessibilityIdentifier("tab-life-help")
    }
  }
}

/// What a held tab's sheet offers, from the top.
enum HeldOffer: Hashable {
  case pin, group, pair, space, copy, more, close

  /// A pinned tab stays out of groups, a private one out of everything that would be kept.
  static func offers(privately: Bool, pinned: Bool, pairable: Bool, spaces: Int) -> [HeldOffer] {
    var offers: [HeldOffer] = []
    if !privately {
      offers.append(.pin)
      if !pinned { offers.append(.group) }
      if pairable { offers.append(.pair) }
      if spaces > 1 { offers.append(.space) }
    }
    return offers + [.copy, .more, .close]
  }
}
