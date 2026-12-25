import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// The pages under the bar, told how much of their foot it covers.
private struct ReadingPages: View {
  let browser: BrowserModel
  @ObservedObject var bar: BarMotion
  let shown: Bool
  let readable: Bool
  let stays: Bool
  /// The screen's bottom safe area (the home indicator), which the bar sits above.
  let safeBottom: CGFloat

  var body: some View {
    PairPages(browser: browser, shown: shown, readable: readable, cover: cover)
  }

  /// The page is never laid out again while it scrolls: how far its end comes clear of the bar stays the same, and what
  /// it pins to its foot moves (on iOS 26) once the bar has gone or come back and the page is still.
  private var cover: EngineView.Cover {
    guard !browser.fullscreen, browser.find == nil else { return .none }
    let bar = BarSize.clearance(above: safeBottom) + BarSize.height + Space.sm
    return EngineView.Cover(pinned: self.bar.settled && !stays ? safeBottom : bar, end: bar)
  }
}

extension BarSize {
  /// How far above the screen's edge the bar stands: a little over the home indicator, and never too near the edge.
  static func clearance(above safeBottom: CGFloat) -> CGFloat { max(safeBottom + bottom, minBottom) }
}

/// Bay's one screen: the page showing (or the start page), the floating bar, and what opens over them.
struct BrowserScreen: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduced
  @ObservedObject private var browser: BrowserModel
  @ObservedObject private var lift: TabLift
  private let onSettings: () -> Void
  /// The stand-in check screens, for testing.
  private let onChecks: (() -> Void)?

  /// The screen's bottom safe area (the home indicator), which the bar sits above.
  @State private var safeBottom: CGFloat = 0
  /// The status bar's part of the screen, which pages stay under.
  @State private var safeTop: CGFloat = 0

  init(browser: BrowserModel, onSettings: @escaping () -> Void, onChecks: (() -> Void)? = nil) {
    self.browser = browser
    lift = browser.lift
    self.onSettings = onSettings
    self.onChecks = onChecks
  }

  /// The look of what stands on the wallpaper, or on Private's surface.
  private var wallpaperScheme: ColorScheme {
    if app.showingPrivate { return .dark }
    return app.wallpaperDark.map { $0 ? ColorScheme.dark : .light } ?? scheme
  }

  var body: some View {
    ZStack(alignment: .bottom) {
      SideBackground()
      if #available(iOS 18, *), let page = browser.translations[app.activeTabId] {
        TranslationWorker(browser: browser, page: page).id(page.id)
      }
      // The tab view stands behind the page, which gives way to it on its way into its card.
      if browser.tabsUp || lift.revealed {
        SideBackground()
        tabView
          .environment(\.colorScheme, wallpaperScheme)
          .allowsHitTesting(browser.tabsUp)
          // Search's keyboard comes over it, not under it.
          .ignoresSafeArea(.keyboard)
          .unspoken(browser.overlay != .tabs)
      }
      // The pages stay in place under the tab view, so a page isn't torn down and reloaded on the way back.
      if browser.hasPage || !browser.mounted.isEmpty {
        let shown = browser.hasPage && !browser.covered && pageOut
        ReadingPages(
          browser: browser, bar: browser.bar, shown: shown, readable: browser.overlay != .search && !browser.tabChoicesLocked,
          stays: browser.barStays, safeBottom: safeBottom)
          // Give Find the actual visible viewport so even the last line can clear the keyboard.
          .padding(.bottom, browser.find == nil ? 0 : BarSize.height + BarSize.bottom + Space.sm)
          .padding(.top, safeTop)
          // The strip over the page goes with it, so a page giving way takes its whole screen along.
          .overlay(alignment: .top) { if shown { statusStrip } }
          .givesWay(to: browser.tabSwipe)
          .lifted(browser)
          .ignoresSafeArea(edges: browser.find == nil ? [.top, .bottom] : .top)
          .offset(x: browser.spaceSlide)
          .opacity(shown ? 1 : 0)
          .allowsHitTesting(shown && lift.carried == nil)
      }
      if browser.hasPage {
        // A pair presents its own covers below the header, one per affected pane.
        if browser.fullscreen || browser.activePair == nil, !browser.tabsUp, let tab = browser.activeTab {
          PageRecovery(browser: browser, tab: tab)
        }
      } else if pageOut {
        startScreen.environment(\.colorScheme, wallpaperScheme)
          .padding(.top, safeTop)
          .padding(.bottom, safeBottom)
          .givesWay(to: browser.tabSwipe) { SideBackground() }
          .background { if lift.carried != nil { SideBackground() } }
          .lifted(browser)
          .ignoresSafeArea(edges: [.top, .bottom])
          .allowsHitTesting(lift.carried == nil)
          .unspoken(browser.overlay == .search)
          .offset(x: browser.spaceSlide)
      }
      if browser.overlay == .none {
        TabCoverLayer(browser: browser, swipe: browser.tabSwipe, safeTop: safeTop).offset(x: browser.spaceSlide)
        TabSwipeLayer(browser: browser, wallpaperScheme: wallpaperScheme, safeTop: safeTop)
      }
      if case .picture(let tab) = lift.carried {
        LiftedPicture(browser: browser, tab: tab).id(tab.id)
      }
      if browser.tabChoicesLocked, browser.overlay == .none {
        PrivateLockView(onUnlock: browser.unlock)
      }
      BarStack(browser: browser)
        .padding(.bottom, browser.find == nil ? BarSize.clearance(above: safeBottom) - safeBottom : BarSize.bottom)
        // Search takes the pill along and leaves the rest where it is, fading, to come back to.
        .opacity(browser.overlay == .search ? 0 : 1)
        .animation(reduced ? Motion.fade : .easeOut(duration: Motion.exitDuration), value: browser.overlay == .search)
        .allowsHitTesting(browser.overlay != .search)
        .unspoken(browser.overlay == .search)
        .ignoresSafeArea(browser.searching == nil ? [] : .keyboard, edges: .bottom)
      if browser.fullscreen {
        // The screen's bottom edge on a fullscreen site: a tap brings the bar back for a moment.
        Color.clear
          // The bar's own height at the screen's foot; the bottom inset grows with the keyboard, so it isn't used.
          .frame(height: BarSize.height)
          .contentShape(Rectangle())
          .onTapGesture(perform: browser.peekBar)
          .ignoresSafeArea(edges: .bottom)
          .accessibilityElement()
          .accessibilityAddTraits(.isButton)
          .accessibilityLabel(Text(verbatim: strings.t("site.fullscreen")))
          .accessibilityHint(Text(verbatim: strings.t("site.fullscreen.note")))
          .accessibilityIdentifier("fullscreen-edge")
      }
      if let session = browser.searching {
        SearchCard(browser: browser, session: session, safeBottom: safeBottom, onSettings: onSettings)
          .equatable()
          .transition(.identity)
      }
      Group {
        if browser.drawerOpen {
          BookmarksDrawer(browser: browser)
            .transition(.move(edge: .trailing))
        }
      }
      .zIndex(4)
      .animation(Motion.settle.animation, value: browser.drawerOpen)
      HoldMenuLayer(menu: browser.holdMenu).zIndex(3)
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
          .onAppear { measured(proxy) }
          .onChange(of: proxy.size) { _ in measured(proxy) }
          .onChange(of: proxy.safeAreaInsets) { _ in measured(proxy) }
      }
      // The keyboard is no part of the screen's own edge.
      .ignoresSafeArea(.keyboard, edges: .bottom)
    )
    .baySheet(isPresented: Binding(get: { browser.panel != nil }, set: { if !$0 { browser.panel = nil } }), maxFraction: browser.panel == .link || browser.panel == .spaceOverview ? 0.9 : 0.62) {
      Group {
        switch browser.panel {
        case .translation:
          if let page = browser.translations[app.activeTabId] { TranslationPanel(browser: browser, page: page).id(page.id) }
        case .page:
          PageMenu(browser: browser, onSettings: onSettings, onChecks: onChecks)
        case .spaceOverview:
          SpaceOverview(browser: browser)
        case .spaceEdit:
          if let space = browser.activeSpace { SpaceEditPanel(browser: browser, space: space) }
        case .spaceNew:
          SpaceNewPanel(browser: browser)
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
    // Everything here is dark in Private, in both themes.
    .environment(\.colorScheme, app.showingPrivate ? .dark : scheme)
    .onChange(of: scheme) { _ in browser.schemeChanged() }
    .onChange(of: browser.locked) { _ in
      browser.holdMenu.close()
      browser.screenCleared()
    }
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
      browser.bar.show()
      browser.holdMenu.close()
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

  private func measured(_ proxy: GeometryProxy) {
    let (size, insets) = (proxy.size, proxy.safeAreaInsets)
    safeBottom = insets.bottom
    safeTop = insets.top
    browser.updatePairWidth(size.width)
    browser.tabSwipe.width = size.width
    lift.screen = CGSize(width: size.width, height: size.height + insets.top + insets.bottom)
    lift.safeTop = insets.top
  }

  @ViewBuilder private var tabView: some View {
    if app.showingPrivate {
      PrivateTabs(browser: browser, onSettings: onSettings)
    } else {
      TabSwitcher(browser: browser, onSettings: onSettings)
    }
  }

  /// The page is on the screen, or on its way between it and its card.
  private var pageOut: Bool {
    if case .page = lift.carried { return true }
    return !browser.tabsUp
  }

  /// The strip behind the status bar, in the colour at the top of the page, so the page seems to run under it.
  private var statusStrip: some View {
    // Private's is dark over any page, as the clock on it is light.
    let color = app.showingPrivate ? PrivateColor.surface : TabPicture.back(browser.pageColors[app.activeTabId])
    return color.frame(height: safeTop).allowsHitTesting(false).accessibilityHidden(true)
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
        if app.showingPrivate {
          PrivateStart()
        } else {
          StartPage(onOpen: { browser.open(.url($0), privately: false) }, browser: browser)
        }
        // The bar's tip covers it, keeping its place.
        if browser.tip == .bar {
          searchHint.hidden()
        } else {
          searchHint
        }
      }
      .padding(.bottom, BarSize.height + Space.xxl)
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
    ZStack(alignment: .top) {
      Self.back(color)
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

  /// The page's own colour behind its picture, else the theme's.
  static func back(_ color: [Double]?) -> Color {
    color.flatMap { $0.count >= 3 ? Color(red: $0[0] / 255, green: $0[1] / 255, blue: $0[2] / 255) : nil } ?? BayColor.background
  }

  /// A tab's picture at screen size, decoded now the first time (it must show in this frame) and kept by FileImages.
  static func load(_ snapshot: String?) -> UIImage? {
    guard let path = snapshot.flatMap(URL.init(string:))?.path else { return nil }
    let screen = UIScreen.main.bounds
    return FileImages.now(path, pixels: Int(max(screen.width, screen.height) * UIScreen.main.scale))
  }
}
