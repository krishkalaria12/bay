import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// Interpolate the inset before handing it to UIKit. A representable alone gets only the final value.
private struct ReadingPages: View, Animatable {
  let browser: BrowserModel
  let shown: Bool
  let readable: Bool
  nonisolated var coveredBottom: CGFloat

  nonisolated var animatableData: CGFloat {
    get { coveredBottom }
    set { coveredBottom = newValue }
  }

  var body: some View {
    PairPages(browser: browser, shown: shown, readable: readable, coveredBottom: coveredBottom)
  }
}

/// Bay's one screen: the page showing (or the start page), the floating bar, and what opens over them.
struct BrowserScreen: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.colorScheme) private var scheme
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  /// The stand-in check screens, for testing.
  var onChecks: (() -> Void)?

  private static let barHeight: CGFloat = 52
  /// The screen's bottom safe area (the home indicator), which the bar sits above.
  @State private var safeBottom: CGFloat = 0
  /// The switcher has come up: from a page it fades in behind the page shrinking into its card.
  @State private var switcherRevealed = true

  /// How small the switcher goes as a card grows back into its page.
  private static let switcherFrom: CGFloat = 0.94

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
  @Environment(\.accessibilitySwitchControlEnabled) private var switchControl

  private var wallpaperScheme: ColorScheme {
    app.wallpaperDark.map { $0 ? ColorScheme.dark : .light } ?? scheme
  }

  private var reading: Bool {
    browser.barHidden && browser.hasPage && browser.overlay == .none && !browser.fullscreen &&
      browser.find == nil && browser.picking == nil && browser.tip == nil &&
      browser.failure?.tabId != app.activeTabId && !voiceOver && !switchControl
  }

  private var barAnimation: Animation {
    if reduceMotion { return .linear(duration: 0.12) }
    return reading ? .easeIn(duration: 0.14) : .spring(response: 0.25, dampingFraction: 0.88)
  }

  /// Fixed site controls follow the bar's visibility and always clear the home indicator.
  private var coveredBottom: CGFloat {
    guard !browser.fullscreen, browser.find == nil else { return 0 }
    if reading { return safeBottom }
    return max(safeBottom, Space.md) + Space.xs + Self.barHeight + Space.sm
  }

  var body: some View {
    ZStack(alignment: .bottom) {
      WallpaperView(id: app.preferences.wallpaper)
      if #available(iOS 18, *), let page = browser.translations[app.activeTabId] {
        TranslationWorker(browser: browser, page: page).id(page.id)
      }
      if browser.hasPage && browser.overlay != .tabs { statusStrip }
      // The pages stay in place under the switcher, so a page isn't torn down and reloaded on the way back.
      if browser.hasPage || !browser.mounted.isEmpty {
        let shown = browser.hasPage && browser.overlay != .tabs && !browser.covered
        ReadingPages(browser: browser, shown: shown, readable: browser.overlay != .search && !browser.tabChoicesLocked, coveredBottom: coveredBottom)
          .animation(reduceMotion ? nil : barAnimation, value: reading)
          // Give Find the actual visible viewport so even the last line can clear the keyboard.
          .padding(.bottom, browser.find == nil ? 0 : FindBar.height + Space.xs)
          .ignoresSafeArea(browser.find == nil ? .all : [], edges: .bottom)
          .offset(x: browser.spaceSlide + browser.swipeOffset)
          .opacity(shown ? 1 : 0)
          .allowsHitTesting(shown)
        if shown { swipePictures }
      }
      if let tab = browser.swipeCover, browser.overlay == .none {
        TabPicture(tab: tab, color: browser.pageColors[tab.id]).opacity(browser.swipeCoverShown ? 1 : 0)
          .offset(x: browser.spaceSlide)
      }
      if browser.overlay == .tabs {
        // In from a page, the page shrinks into its card as the switcher comes up behind it; back to a page, the card
        // grows into it as the switcher falls away.
        let shownSwitcher = switcherRevealed && browser.zoom == nil
        WallpaperView(id: app.preferences.wallpaper)
        TabSwitcher(browser: browser, onSettings: onSettings)
          .environment(\.colorScheme, wallpaperScheme)
          .opacity(shownSwitcher ? 1 : 0)
          // Only falling away: coming up it keeps its size, so the cards are where the page reads them to land.
          .scaleEffect(browser.zoom == nil ? 1 : Self.switcherFrom)
          .animation(Motion.open.animation, value: browser.zoom == nil)
          .onAppear(perform: revealSwitcher)
        if let tab = browser.opening {
          TabMorph(
            tab: tab, color: browser.pageColors[tab.id], wallpaper: app.preferences.wallpaper, card: { [browser] in browser.cardFrame(for: tab.id) },
            shrinking: true, onDone: browser.openingDone)
        }
      } else if browser.hasPage {
        // A pair presents its own covers below the header, one per affected pane.
        if browser.fullscreen || browser.activePair == nil, let tab = browser.activeTab {
          PageRecovery(browser: browser, tab: tab)
        }
      } else if browser.overlay == .none {
        startScreen.environment(\.colorScheme, wallpaperScheme).offset(x: browser.spaceSlide)
      }
      if let zoom = browser.zoom {
        TabMorph(
          tab: zoom.tab, color: browser.pageColors[zoom.tab.id], wallpaper: app.preferences.wallpaper, card: { zoom.frame }, shrinking: false,
          onDone: browser.zoomFinished)
      }
      if browser.locked, browser.activeTab?.private == true, browser.overlay == .none {
        PrivateLockView(onUnlock: browser.unlock)
      }
      if browser.overlay != .search {
        VStack(spacing: Space.md) {
          if let player = browser.player {
            MiniPlayer(browser: browser, tab: player.tab, media: player.media)
          }
          if let item = browser.downloadToast {
            DownloadToast(browser: browser, item: item, compact: reading).id(item.id)
          }
          if let selection = browser.selection, selection.tabId == app.activeTabId, browser.overlay == .none,
             browser.panel == nil, !browser.covered, !browser.fullscreen, browser.find == nil,
             browser.picking == nil, !(browser.locked && browser.activeTab?.private == true) {
            SelectionActions(browser: browser, selection: selection)
          }
          if let toast = browser.toast, toast.editor == nil || toast.editor != browser.panel {
            ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id)
          }
          if browser.tip == .bar {
            TipCard(title: strings.t("tip.bar.title"), body_: strings.t("tip.bar.body")) { app.dispatch(.tipSeen(id: .bar)) }
          } else if browser.tip == .blocking {
            TipCard(title: strings.t("tip.blocking.title"), body_: strings.t("tip.blocking.body")) { app.dispatch(.tipSeen(id: .blocking)) }
          }
          // The picker's card sits over the bar, which stays: Settings and the page menu are still in reach.
          if let mode = browser.picking, browser.hasPage {
            PickerCard(browser: browser, mode: mode)
          }
          if browser.find != nil, browser.hasPage {
            FindBar(browser: browser)
          } else if browser.overlay == .tabs, browser.tabSelection != nil {
            TabSelectionBar(browser: browser)
          } else if !reading {
            BrowserBar(browser: browser, onSettings: onSettings, onChecks: onChecks)
              .transition(reduceMotion ? .opacity : .scale(scale: 0.94, anchor: .center).combined(with: .opacity))
          }
        }
        .animation(barAnimation, value: reading)
        .padding(.horizontal, Space.edge)
        .padding(.bottom, Space.xs)
        // Fullscreen also moves the toast and player out of the way.
        .offset(y: browser.fullscreen ? 140 : 0)
        .animation(.easeOut(duration: 0.2), value: browser.fullscreen)
        .animation(.easeOut(duration: 0.2), value: browser.toast?.id)
      }
      if browser.fullscreen {
        // The screen's bottom edge on a fullscreen site: a tap brings the bar back for a moment.
        Color.clear
          // The bar's own height at the screen's foot; the bottom inset grows with the keyboard, so it isn't used.
          .frame(height: Self.barHeight)
          .contentShape(Rectangle())
          .onTapGesture(perform: browser.peekBar)
          .ignoresSafeArea(edges: .bottom)
          .accessibilityElement()
          .accessibilityAddTraits(.isButton)
          .accessibilityLabel(Text(verbatim: strings.t("site.fullscreen")))
          .accessibilityHint(Text(verbatim: strings.t("site.fullscreen.note")))
          .accessibilityIdentifier("fullscreen-edge")
      }
      if browser.overlay == .search {
        SearchCard(
          browser: browser, initialText: browser.searchInNewTab ? "" : (browser.activeTab?.url ?? ""),
          // A new tab starts as a normal one unless asked for private; editing a private tab's address stays private.
          privately: browser.searchPrivately || (!browser.searchInNewTab && (browser.activeTab?.private ?? false)),
          page: browser.searchOverPage, onSettings: onSettings)
        .environment(\.colorScheme, searchOverDarkPage ? .dark : scheme)
      }
      Group {
        if browser.drawerOpen {
          BookmarksDrawer(browser: browser)
            .transition(.move(edge: .trailing))
        }
      }
      .zIndex(4)
      .animation(Motion.settle.animation, value: browser.drawerOpen)
      VStack {
        if let note = browser.topNote {
          TopPill(note: note, onDone: browser.dismissTopNote).id(note.id).padding(.top, Space.xs)
        }
        Spacer(minLength: 0)
      }
      .animation(Motion.settle.animation, value: browser.topNote?.id)
    }
    .background(
      GeometryReader { proxy in
        Color.clear
          .onAppear {
            safeBottom = proxy.safeAreaInsets.bottom
            browser.updatePairWidth(proxy.size.width)
          }
          .onChange(of: proxy.size.width) { browser.updatePairWidth($0) }
          .onChange(of: proxy.safeAreaInsets.bottom) { safeBottom = $0 }
      }
    )
    .baySheet(isPresented: Binding(get: { browser.panel != nil }, set: { if !$0 { browser.panel = nil } }), maxFraction: browser.panel == .link || browser.panel == .spaceOverview ? 0.9 : 0.62) {
      Group {
        switch browser.panel {
        case .translation:
          if let page = browser.translations[app.activeTabId] { TranslationPanel(browser: browser, page: page).id(page.id) }
        case .page:
          PageMenu(browser: browser, onSettings: onSettings)
        case .spaceOverview:
          SpaceOverview(browser: browser)
        case .spaceEdit:
          if let space = browser.activeSpace { SpaceEditPanel(browser: browser, space: space) }
        case .history:
          HistoryPanel(browser: browser)
        case .save:
          SavePanel(browser: browser)
        case .downloads:
          DownloadsPanel(browser: browser)
        case .import:
          ImportPanel(browser: browser)
        case .siteSettings:
          SiteSettingsPanel(browser: browser, onSettings: onSettings)
        case .link:
          if let link = browser.link { LinkMenu(browser: browser, link: link) }
        case .pin:
          if let tab = browser.pinTab { PinPanel(browser: browser, tab: tab) }
        case .reader:
          ReaderPanel(browser: browser)
        case .inspect:
          if let element = browser.inspected { InspectPanel(browser: browser, element: element) }
        case .request:
          if let request = browser.shownRequest?.request { PageRequestPanel(browser: browser, request: request).id(request.id) }
        case nil:
          EmptyView()
        }
      }
      .environmentObject(strings)
      .environmentObject(app)
    }
    .onChange(of: scheme) { _ in browser.schemeChanged() }
    .onChange(of: browser.locked) { _ in browser.screenCleared() }
    .onChange(of: browser.covered) { _ in browser.screenCleared() }
    .onChange(of: browser.panel) { _ in browser.screenCleared() }
    .onChange(of: app.preferences) { _ in browser.preferencesChanged() }
    .onChange(of: browser.tip) { browser.tipShown($0) }
    .onAppear {
      browser.refreshMounted()
    }
    .onChange(of: app.activeTabId) { _ in
      browser.forgetFolderOrigin()
      browser.selection = nil
      browser.resetBarScroll()
      browser.refreshMounted()
      browser.leaveRequest()
      browser.screenCleared()
      browser.pauseMediaLeft()
    }
    .onChange(of: browser.overlay) { _ in
      browser.screenCleared()
      browser.forgetFolderOrigin()
      browser.pauseMediaLeft()
    }
    .onChange(of: browser.drawerOpen) { _ in
      browser.screenCleared()
      browser.forgetFolderOrigin()
    }
    .statusBarHidden(browser.fullscreen)
    .onChange(of: app.tabs.map(\.url)) { _ in browser.refreshMounted() }
  }

  /// The switcher comes up behind the page shrinking into its card; opened any other way it's simply there.
  private func revealSwitcher() {
    guard browser.opening != nil else {
      switcherRevealed = true
      return
    }
    switcherRevealed = false
    DispatchQueue.main.async {
      withAnimation(Motion.settle.animation) { switcherRevealed = true }
    }
  }



  /// A swipe along the bar: the tab coming in beside the moving page.
  @ViewBuilder private var swipePictures: some View {
    if let tab = browser.swipeIncoming {
      let width = UIScreen.main.bounds.width + Self.swipeGap
      TabPicture(tab: tab, color: browser.pageColors[tab.id])
        .offset(x: browser.swipeOffset + (browser.swipeOffset < 0 ? width : -width))
    }
    if browser.swipeIncomingNew {
      newTabPicture.environment(\.colorScheme, wallpaperScheme).offset(x: browser.swipeOffset + UIScreen.main.bounds.width + Self.swipeGap)
    }
  }

  /// The new tab coming in past the last tab: the start page's wallpaper, and what it's for.
  private var newTabPicture: some View {
    ZStack {
      WallpaperView(id: app.preferences.wallpaper)
      VStack(spacing: Space.md) {
        BayIconView(.add, size: 40, color: BayColor.foreground.opacity(0.7))
        BayText(strings.t("tabs.newTab"), variant: .headline, tone: .overWallpaper)
      }
    }
    .ignoresSafeArea()
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  /// The gap between the page and the tab coming in beside it.
  private static let swipeGap: CGFloat = 12

  /// Search opened over a dark page is dark too, so the sheet doesn't glare over it.
  private var searchOverDarkPage: Bool {
    guard browser.searchKeepsPage, let rgb = browser.pageColors[app.activeTabId], rgb.count >= 3 else { return false }
    return isDarkColor(red: rgb[0], green: rgb[1], blue: rgb[2])
  }

  /// The strip behind the status bar, in the colour at the top of the page, so the page seems to run under it.
  private var statusStrip: some View {
    let rgb = browser.pageColors[app.activeTabId]
    let color = rgb.map { Color(red: $0[0] / 255, green: $0[1] / 255, blue: $0[2] / 255) } ?? BayColor.background
    // A line at the top of the safe area whose background reaches up under the status bar.
    return VStack(spacing: 0) {
      Color.clear.frame(height: 0).background(color.ignoresSafeArea(edges: .top))
      Spacer(minLength: 0)
    }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  /// The start page: the whole screen opens search, with the pins and recent pages beside it.
  private var startScreen: some View {
    ZStack(alignment: .bottom) {
      Color.clear.contentShape(Rectangle())
        .onTapGesture { browser.search(inNewTab: false) }
        .accessibilityElement()
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(Text(verbatim: strings.t("start.tapToSearch")))
        .accessibilityIdentifier("start-screen")
      VStack(spacing: Space.xl) {
        StartPage(onOpen: { browser.open(.url($0), privately: false) }, browser: browser)
        // The bar's tip covers it, keeping its place.
        if browser.tip == .bar {
          searchHint.hidden()
        } else {
          searchHint
        }
      }
      .padding(.bottom, Self.barHeight + Space.xxl)
    }
  }

  /// "Tap to search", pointing down at the bar.
  private var searchHint: some View {
    VStack(spacing: 2) {
      BayText(strings.t("start.tapToSearch"), variant: .subhead, weight: .medium, tone: .overWallpaper)
      BayIconView(.down, size: IconSize.small, color: BayColor.foreground.opacity(0.7))
    }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}

/// The retry action belongs to this page, even if the other pane has since taken focus.
struct PageRecovery: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let tab: BrowserTab

  var body: some View {
    if browser.recovering.contains(tab.id) || browser.rendererStopped.contains(tab.id) {
      rendererCover
    } else if let failure = browser.failures[tab.id] {
      PageErrorView(message: failure.message, portal: failure.portal, retry: {
        browser.retry(tab.id)
      }) {
        if !tab.private {
          browser.app.telemetry.browserAction(action: .networkSignIn, nowMs: AppModel.now())
        }
      }
    }
  }

  private var rendererCover: some View {
    ZStack {
      if tab.snapshot != nil {
        TabPicture(tab: tab, color: browser.pageColors[tab.id]).id(tab.id)
      }
      VStack(spacing: Space.md) {
        if tab.snapshot == nil { SiteIcon(url: tab.url, size: 44) }
        if browser.rendererStopped.contains(tab.id) {
          BayText(strings.t("tabLife.stopped"), variant: .headline)
            .multilineTextAlignment(.center)
          PillButton(strings.t("tabLife.reload")) { browser.reloadStopped(tab) }
            .accessibilityIdentifier("renderer-reload")
        } else {
          ProgressView()
          BayText(strings.t("tabLife.recovering"), variant: .callout)
            .accessibilityIdentifier("renderer-recovering")
        }
      }
      .padding(Space.xl)
      .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
      .padding(Space.xl)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(BayColor.background)
  }
}

/// A tab's picture where its page would be, or its title on a plain page when it has none yet.
struct TabPicture: View {
  let tab: BrowserTab
  let color: [Double]?
  /// Read as the picture first shows, so it never comes in blank.
  @State private var image: UIImage?

  init(tab: BrowserTab, color: [Double]?) {
    self.tab = tab
    self.color = color
    _image = State(initialValue: Self.load(tab.snapshot))
  }

  var body: some View {
    let back = color.flatMap { $0.count >= 3 ? Color(red: $0[0] / 255, green: $0[1] / 255, blue: $0[2] / 255) : nil } ?? BayColor.background
    ZStack(alignment: .top) {
      back
      if let image {
        // Across the width, top at the top, as the page lies: zoomed to fill, it didn't line up with the page.
        GeometryReader { geometry in
          Image(uiImage: image).resizable().aspectRatio(contentMode: .fit).frame(width: geometry.size.width)
        }
        .clipped()
      } else {
        VStack(spacing: Space.md) {
          SiteIcon(url: tab.url, size: 48)
          BayText(pageTitle(title: tab.title, url: tab.url), variant: .headline).multilineTextAlignment(.center).lineLimit(2)
          BayText(displayUrl(url: tab.url), variant: .footnote, tone: .muted).lineLimit(1)
        }
        .padding(Space.xl)
        .frame(maxHeight: .infinity)
      }
    }
    .ignoresSafeArea(edges: .bottom)
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  /// A tab's picture at screen size, decoded now the first time (it must show in this frame) and kept by FileImages.
  static func load(_ snapshot: String?) -> UIImage? {
    guard let path = snapshot.flatMap(URL.init(string:))?.path else { return nil }
    let screen = UIScreen.main.bounds
    return FileImages.now(path, pixels: Int(max(screen.width, screen.height) * UIScreen.main.scale))
  }
}
