import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// The floating bar. Over a page and the start page: the tabs, where you are with the menu at its end, and a new tab.
/// In the tab view: Private, the spaces and a new tab.
struct BrowserBar: View {
  @ObservedObject var browser: BrowserModel

  var body: some View {
    Group {
      if browser.tabsUp {
        TabViewBar(browser: browser)
      } else {
        PageBar(browser: browser, menu: browser.holdMenu)
      }
    }
    .frame(height: BarSize.height)
    .frame(maxWidth: BarSize.maxWidth)
  }
}

/// A round button of the bar, filled in while it's `on`, with a small count at its corner when there is one.
struct BarButton: View {
  private let icon: BayIcon
  private let label: String
  private let tint: Color?
  private let on: Bool
  private let badge: Int
  private let action: () -> Void

  init(_ icon: BayIcon, label: String, tint: Color? = nil, on: Bool = false, badge: Int = 0, action: @escaping () -> Void) {
    self.icon = icon
    self.label = label
    self.tint = tint
    self.on = on
    self.badge = badge
    self.action = action
  }

  var body: some View {
    Button(action: action) {
      BayIconView(icon, size: IconSize.control, color: on ? BayColor.background : BayColor.foreground, weight: .medium)
        .overlay(alignment: .topTrailing) {
          if badge > 0 { CountBadge(count: badge, inverted: on).offset(x: 12, y: -10) }
        }
        .frame(width: BarSize.button, height: BarSize.button)
        .contentShape(Circle())
        .background { if on { Circle().fill(BayColor.foreground) } }
        .bayGlass(Circle(), tint: tint)
        .elevation(.floating)
    }
    .buttonStyle(.pressFeedback)
    .accessibilityAddTraits(on ? .isSelected : [])
    .accessibilityLabel(Text(verbatim: label))
    // The bar's text stops growing before the largest sizes, so holding a button there shows it enlarged.
    .accessibilityShowsLargeContentViewer { Label(label, systemImage: icon.symbol) }
  }
}

/// How many of something are open, at the corner of what opens them. On one line however many there are.
struct CountBadge: View {
  let count: Int
  var inverted = false

  var body: some View {
    Text(verbatim: count > 99 ? "99+" : "\(count)")
      .font(.system(size: 9.5, weight: .bold))
      .lineLimit(1)
      .fixedSize()
      .foregroundColor(inverted ? BayColor.foreground : BayColor.background)
      .padding(.horizontal, 4)
      .frame(minWidth: 16, minHeight: 16)
      .background(inverted ? BayColor.background : BayColor.foreground, in: Capsule())
      .overlay(Capsule().stroke(BayColor.surface, lineWidth: 1.5))
      .accessibilityHidden(true)
  }
}

private struct PageBar: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  @ObservedObject var menu: HoldMenu
  @Environment(\.accessibilityReduceMotion) private var reduced
  /// A held Tabs slides across the spaces.

  var body: some View {
    let privately = browser.inPrivate
    HStack(spacing: BarSize.gap) {
      TabsButton(browser: browser, privately: privately)
      AddressPill(browser: browser, swipe: browser.tabSwipe, privately: privately)
      // The start page's address already searches for a new page, so it has no + beside it.
      if browser.hasPage {
        BarButton(.add, label: strings.t(privately ? "bar.newPrivateTab" : "bar.newTab"), tint: privately ? PrivateColor.surface : nil) {
          guard !menu.swallowsTap else { return }
          browser.searchNewTab(privately: privately)
        }
        .holdMenu(menu, side: .end) { newTabItems(privately) }
        .holdActions { Array(newTabItems(privately).dropFirst()) }
        .accessibilityIdentifier("bar-new-tab")
        .transition(reduced ? .opacity : .scale(scale: 0.6).combined(with: .opacity))
      }
    }
    .animation(reduced ? Motion.fade : Motion.snap.animation, value: browser.hasPage)
    .tabDrag(browser, blocked: menu.isOpen)
    // The ring round the bar the bar tip means, a little outside it.
    .overlay {
      if browser.tip == .bar {
        Capsule().stroke(BayColor.accent, lineWidth: 2.5).padding(-Space.xs).allowsHitTesting(false)
      }
    }
  }

  /// Holding +: the tab a tap would start comes first, then its other kind and, outside Private, the tab closed last.
  private func newTabItems(_ privately: Bool) -> [HoldItem] {
    let normal = HoldItem(id: "hold-new-tab", label: strings.t("bar.newTab"), icon: .add) { browser.searchNewTab(privately: false) }
    let hidden = HoldItem(id: "hold-new-private", label: strings.t("bar.newPrivateTab"), icon: .private) { browser.searchNewTab(privately: true) }
    if privately { return [hidden, normal] }
    guard let closed = browser.lastClosed else { return [normal, hidden] }
    return [normal, hidden, HoldItem(id: "hold-reopen", label: strings.t("bar.reopenTab"), icon: .history) { browser.restoreArchived(closed) }]
  }
}

/// Where you are, or are heading while the bar is swiped: tap it to edit the address, hold it for what's done with one.
/// The menu sits at its end.
private struct AddressPill: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @ObservedObject var swipe: TabSwipe
  let privately: Bool

  /// The page the pill names. A locked private page's name stays as covered as the page.
  private var url: String {
    if browser.tabChoicesLocked { return "" }
    if let heading = swipe.heading { return heading.tab?.url ?? "" }
    return browser.hasPage ? browser.activeUrl : ""
  }

  var body: some View {
    let preferences = app.preferences
    let address = barAddress(
      url: url, customUrl: preferences.searchEngineId == "custom" ? preferences.customSearchUrl : nil, privately: privately)
    HStack(spacing: 0) {
      Button {
        guard !browser.holdMenu.swallowsTap else { return }
        behindLock(browser.searchFromBar)
      } label: {
        AddressFace(address: address, url: url)
      }
      .buttonStyle(.pressFeedback)
      .holdMenu(browser.holdMenu, side: .start, items: items)
      .accessibilityLabel(Text(verbatim: spoken(address)))
      .accessibilityShowsLargeContentViewer {
        Label(address.text.isEmpty ? strings.t("search.placeholder") : address.text, systemImage: BayIcon.search.symbol)
      }
      .modifier(NeighbourActions(browser: browser))
      .holdActions(items)
      .accessibilityIdentifier("bar-search")
      MenuButton(browser: browser) {
        behindLock {
          app.dispatch(.tipSeen(id: .blocking))
          browser.panel = .page
        }
      }
    }
    .frame(height: BarSize.button)
    .background(LoadWash(state: browser.hasPage && swipe.heading == nil ? browser.activeNavigation : .empty).id(app.activeTabId))
    .clipShape(Capsule())
    .bayGlass(Capsule(), tint: privately ? PrivateColor.surface : nil)
    .elevation(.floating)
    // Search's field is this pill grown, and draws it from the first frame to the last.
    .opacity(browser.searching == nil ? 1 : 0)
    .animation(nil, value: browser.searching == nil)
    .modifier(LoadingSpoken(tab: app.activeTabId, loading: browser.hasPage && browser.activeNavigation.isLoading))
  }

  /// What a tap would show of a locked page waits for the unlock.
  private func behindLock(_ action: () -> Void) {
    if browser.tabChoicesLocked { browser.unlock() } else { action() }
  }

  /// Holding the address: the likeliest nearest the finger, so lowest.
  private func items() -> [HoldItem] {
    guard browser.hasPage, !browser.tabChoicesLocked else { return [] }
    var items = [HoldItem(id: "hold-share", label: strings.t("pageMenu.share"), icon: .share, pick: browser.share)]
    items.append(
      browser.activeNavigation.isLoading
        ? HoldItem(id: "hold-stop", label: strings.t("pageMenu.stop"), icon: .close, pick: browser.stop)
        : HoldItem(id: "hold-reload", label: strings.t("pageMenu.reload"), icon: .reload, pick: browser.reload))
    if browser.clipboardHasText {
      items.append(HoldItem(id: "hold-paste", label: strings.t("search.pasteAndGo"), icon: .paste, pick: browser.pasteAndGo))
    }
    items.append(HoldItem(id: "hold-copy", label: strings.t("pageMenu.copyLink"), icon: .link, pick: browser.copyLink))
    return items
  }

  /// What a tap edits, then private and not secure when it's so.
  private func spoken(_ address: BarAddress) -> String {
    let what: String
    if address.text.isEmpty {
      what = strings.t("search.placeholder")
    } else if address.searched {
      what = strings.t("bar.editSearch", ["words": address.text])
    } else {
      what = strings.t("bar.editAddress", ["site": address.text])
    }
    return [what, address.privately ? strings.t("tabs.private") : nil, address.notSecure ? strings.t("pageMenu.notSecure") : nil]
      .compactMap { $0 }.joined(separator: ", ")
  }
}

/// The pill as search leaves it and comes back to it: its look alone. A tap on it on its way back brings the field up
/// again.
struct SearchPill: View {
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel

  var body: some View {
    let privately = browser.inPrivate
    let url = browser.hasPage && !browser.tabChoicesLocked ? browser.activeUrl : ""
    let preferences = app.preferences
    let address = barAddress(
      url: url, customUrl: preferences.searchEngineId == "custom" ? preferences.customSearchUrl : nil, privately: privately)
    HStack(spacing: 0) {
      AddressFace(address: address, url: url)
      BayIconView(.more, size: IconSize.control, weight: .medium).frame(width: BarSize.button, height: BarSize.button)
    }
    .frame(height: BarSize.button)
    .bayGlass(Capsule(), tint: privately ? PrivateColor.surface : nil)
    .elevation(.floating)
    .onTapGesture(perform: browser.searchFromBar)
    .accessibilityHidden(true)
  }
}

/// The icon and words of where you are.
private struct AddressFace: View {
  @EnvironmentObject private var strings: Strings
  @Environment(\.dynamicTypeSize) private var typeSize
  let address: BarAddress
  let url: String

  var body: some View {
    let empty = address.text.isEmpty
    HStack(spacing: Space.sm) {
      AddressIcon(address: address, url: url)
      Text(verbatim: empty ? strings.t("search.placeholder") : address.text)
        .font(.system(size: size, weight: .medium))
        .foregroundColor(empty ? BayColor.muted : BayColor.foreground)
        .lineLimit(1)
        // A long site is cut at its front, where anyone can write anything; its real domain is at the end.
        .truncationMode(address.searched || empty ? .tail : .head)
      Spacer(minLength: 0)
    }
    .padding(.leading, Space.md)
    .frame(maxWidth: .infinity, minHeight: BarSize.button)
    .contentShape(Rectangle())
  }

  /// Grows with the phone's text, up to where a site's name would no longer fit beside the buttons.
  private var size: CGFloat {
    min(TextVariant.callout.scaledSize(typeSize), TextVariant.callout.size * BarSize.textMaxScale)
  }
}

/// The icon of where you are: the site's own, or what there is to know before it.
struct AddressIcon: View {
  let address: BarAddress
  let url: String

  var body: some View {
    switch address.icon {
    case .site: SiteIcon(url: url, size: IconSize.row, bare: true)
    case .private: BayIconView(.private, size: IconSize.row)
    case .notSecure: BayIconView(.lockOpen, size: IconSize.row, color: BayColor.danger, weight: .medium)
    case .results: BayIconView(.search, size: IconSize.row)
    case .start: BayIconView(.search, size: IconSize.row, color: BayColor.muted)
    }
  }
}

/// The tabs beside this one as actions, for a screen reader, which can't swipe the bar.
private struct NeighbourActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel

  func body(content: Content) -> some View {
    let sides = [(1, "bar.nextTab"), (-1, "bar.previousTab")]
    if #available(iOS 16, *) {
      content.accessibilityActions {
        ForEach(sides.filter { browser.tabSwipe.beside($0.0) != nil }, id: \.0) { step, label in
          Button(strings.t(label)) { go(step) }
        }
      }
    } else {
      content
        .accessibilityAction(named: Text(verbatim: strings.t(sides[0].1))) { go(sides[0].0) }
        .accessibilityAction(named: Text(verbatim: strings.t(sides[1].1))) { go(sides[1].0) }
    }
  }

  private func go(_ step: Int) {
    guard !browser.tabChoicesLocked, let tab = browser.tabSwipe.beside(step) else { return }
    browser.swiped(to: tab)
  }
}

/// ••• at the pill's end: a ring runs round it while a file comes in, then a dot stays until the file has been seen.
private struct MenuButton: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let action: () -> Void

  var body: some View {
    let mark = browser.downloadMark
    Button(action: action) {
      BayIconView(.more, size: IconSize.control, weight: .medium)
        .frame(width: BarSize.button, height: BarSize.button)
        .contentShape(Rectangle())
        .overlay {
          switch mark {
          case .coming(let progress): DownloadRing(progress: progress)
          case .came:
            Circle().fill(BayColor.accent).frame(width: 8, height: 8).offset(x: 11, y: -11)
              .accessibilityIdentifier("bar-downloaded")
          case nil: EmptyView()
          }
        }
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: spoken(mark)))
    .accessibilityShowsLargeContentViewer { Label(strings.t("bar.menu"), systemImage: BayIcon.more.symbol) }
    .accessibilityIdentifier("bar-more")
    // The ring round the button the blocking tip means.
    .overlay {
      if browser.tip == .blocking {
        Circle().stroke(BayColor.accent, lineWidth: 2.5).padding(Space.xs).allowsHitTesting(false)
      }
    }
  }

  private func spoken(_ mark: BrowserModel.DownloadMark?) -> String {
    switch mark {
    case .coming(let progress?): return strings.t("bar.menuDownloading", ["percent": "\(Int(progress * 100))"])
    case .coming(nil): return strings.t("bar.menuDownloadingUnknown")
    case .came: return strings.t("bar.menuDownloaded")
    case nil: return strings.t("bar.menu")
    }
  }
}

/// How much has come in, round •••; a file that doesn't say its size turns a short arc instead.
private struct DownloadRing: View {
  let progress: Double?
  @Environment(\.accessibilityReduceMotion) private var reduced
  @State private var turned = false

  private static let size: CGFloat = 32
  private static let line = StrokeStyle(lineWidth: 2.5, lineCap: .round)

  var body: some View {
    ZStack {
      Circle().stroke(BayColor.foreground.opacity(0.14), style: Self.line)
      Circle().trim(from: 0, to: progress ?? 0.25).stroke(BayColor.accent, style: Self.line)
        .rotationEffect(.degrees(turned ? 270 : -90))
        .animation(progress == nil && !reduced ? .linear(duration: 1.2).repeatForever(autoreverses: false) : nil, value: turned)
        .animation(Motion.settle.animation, value: progress)
    }
    .frame(width: Self.size, height: Self.size)
    .onAppear { turned = progress == nil && !reduced }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
    .accessibilityIdentifier("bar-downloading")
  }
}

/// Says when a page starts loading and when it's there, and nothing in between.
private struct LoadingSpoken: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let tab: String
  let loading: Bool
  @State private var said = false

  func body(content: Content) -> some View {
    content.task(id: LoadStep(tab: tab, loading: loading, progress: 0)) {
      guard UIAccessibility.isVoiceOverRunning, loading != said else { return }
      // A stop that a redirect starts again at once is still the same load.
      if !loading { try? await Task.sleep(nanoseconds: LoadWash.settle * 2) }
      guard !Task.isCancelled else { return }
      said = loading
      UIAccessibility.post(notification: .announcement, argument: strings.t(loading ? "tabLife.loading" : "bar.pageLoaded"))
    }
  }
}

/// The accent washing over the pill as its page loads: it runs to the end and fades once the page is there. WebKit's
/// progress starts over on redirects, and a load can stop and start again within a moment, so within one load the wash
/// only moves forward, and a stop only finishes it once it has lasted. Each tab gets a wash of its own (`.id`).
private struct LoadWash: View {
  let state: NavigationState
  @Environment(\.accessibilityReduceMotion) private var reduced
  @State private var fill: Double = 0
  @State private var shown = false

  /// Enough to see it move, with the site's name still plain to read through it.
  private static let strength = 0.14
  /// Where the wash starts, so a load shows at once; how far it creeps on its own while the page says nothing new; how
  /// long a stopped load waits before finishing it, for the load that often follows at once; how long it takes to go.
  private static let start = 0.08
  private static let creepLimit = 0.92
  static let settle: UInt64 = 160_000_000
  private static let fade = 0.2

  var body: some View {
    GeometryReader { geometry in
      BayColor.accent.opacity(Self.strength)
        .frame(width: geometry.size.width * min(max(fill, 0), 1))
    }
    .opacity(shown ? 1 : 0)
    .onAppear {
      if state.isLoading {
        fill = max(state.progress, Self.start)
        shown = true
      }
    }
    // One task per load and per step of progress: it eases the wash forward, then creeps it on while the page is busy.
    .task(id: LoadStep(tab: "", loading: state.isLoading, progress: state.progress)) { await follow() }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
    .accessibilityIdentifier(state.isLoading ? "page-progress" : "")
  }

  private func follow() async {
    if state.isLoading {
      // A new load after the last one finished starts the wash again; one that resumes keeps its place.
      if !shown || fill >= 1 { fill = 0 }
      withAnimation(Motion.tapAnimation(reduced: reduced)) { shown = true }
      move(to: max(state.progress, Self.start, fill), duration: 0.32)
      while !Task.isCancelled {
        try? await Task.sleep(nanoseconds: 400_000_000)
        guard !Task.isCancelled else { return }
        move(to: fill + max(0, Self.creepLimit - fill) * 0.08, duration: 0.38)
      }
    } else if shown {
      try? await Task.sleep(nanoseconds: Self.settle)
      guard !Task.isCancelled else { return }
      move(to: 1, duration: Self.fade)
      try? await Task.sleep(nanoseconds: UInt64(Self.fade * 1_000_000_000))
      guard !Task.isCancelled else { return }
      withAnimation(.easeOut(duration: Self.fade)) { shown = false }
      try? await Task.sleep(nanoseconds: UInt64(Self.fade * 1_000_000_000))
      if !Task.isCancelled { fill = 0 }
    }
  }

  private func move(to value: Double, duration: Double) {
    guard value > fill || value == 0 else { return }
    withAnimation(reduced ? nil : .easeOut(duration: duration)) { fill = value }
  }
}

/// What restarts a load's task: it starting or stopping, new progress, or another tab.
private struct LoadStep: Equatable {
  let tab: String
  let loading: Bool
  let progress: Double
}
