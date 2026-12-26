import BayCore
import BayDesign
import SwiftUI

/// The tab `step` places after the one showing, on its own side: private and other tabs never lead to each other.
func tabBeside(_ tabs: [BrowserTab], active: String, step: Int) -> BrowserTab? {
  guard var index = tabs.firstIndex(where: { $0.id == active }) else { return nil }
  let isPrivate = tabs[index].private
  let direction = step > 0 ? 1 : -1
  var remaining = step
  while remaining != 0 {
    index += direction
    guard tabs.indices.contains(index) else { return nil }
    if tabs[index].private == isPrivate { remaining -= direction }
  }
  return tabs[index]
}

/// A finger's speed in points a second, from where it was when. A finger that stopped before it lifted has none.
struct FingerSpeed {
  private var last: (place: CGFloat, time: Date)?
  private var speed: CGFloat = 0

  /// Longer than this between two moves and the finger had stopped.
  private static let still: TimeInterval = 0.08

  mutating func moved(to place: CGFloat, at time: Date) {
    defer { last = (place, time) }
    guard let last else { return }
    let passed = time.timeIntervalSince(last.time)
    guard passed > 0 else { return }
    let latest = (place - last.place) / passed
    speed = passed > Self.still ? latest : speed * 0.4 + latest * 0.6
  }

  func lifted(at time: Date) -> CGFloat {
    guard let last, time.timeIntervalSince(last.time) <= Self.still else { return 0 }
    return speed
  }
}

/// Sliding the bar sideways to the tab before or after: the next page comes in over this one, which gives way under it,
/// smaller and dimmer. Past a third of the width the bar takes the other page's name, and letting go goes there. Past
/// the last tab a new one comes in, its search up as it lands. Everything here can be caught again while it moves.
/// The tab coming in is its picture, left over its page for a moment once it's shown, until the page has drawn.
@MainActor
final class TabSwipe: ObservableObject {
  /// What a swipe leads to.
  enum Heading: Equatable {
    case tab(BrowserTab)
    case new

    var tab: BrowserTab? {
      if case .tab(let tab) = self { return tab }
      return nil
    }
  }

  /// How far the finger has gone sideways, negative to the left. The page coming in moves just as far.
  let travel = SpringValue(0)
  /// What comes in beside the page, while there is something that way.
  @Published private(set) var incoming: Heading?
  /// Where letting go now would lead, once the swipe is far enough: the bar's words follow it.
  @Published private(set) var heading: Heading?
  /// The tab just swiped or zoomed to, its picture over its page until the page draws.
  @Published private(set) var cover: BrowserTab?
  @Published private(set) var coverShown = false
  /// The page's width; set by the screen.
  var width: CGFloat = 1

  private unowned let browser: BrowserModel
  private var from: CGFloat = 0
  private var speed = FingerSpeed()
  private var held = false
  private var covering: Task<Void, Never>?

  init(_ browser: BrowserModel) {
    self.browser = browser
  }

  /// How much of the width a swipe crosses to count, and the speed in points a second that means going back.
  nonisolated static let commit: CGFloat = 1 / 3
  nonisolated static let backSpeed: CGFloat = 240
  /// The page giving way moves at this much of the finger's speed, gets this much smaller and this much darker.
  static let pageSpeed: CGFloat = 0.3
  static let shrink: CGFloat = 0.08
  static let dim: CGFloat = 0.32
  /// With no tab that way the page gives a little under the finger, and comes back.
  static let stiff: CGFloat = 0.18

  /// Whether a swipe let go here carries on: it's heading past a third of the width, and not on its way back.
  nonisolated static func commits(travel: CGFloat, velocity: CGFloat, width: CGFloat) -> Bool {
    guard travel != 0 else { return false }
    let side: CGFloat = travel < 0 ? -1 : 1
    return (travel + velocity * Motion.foresight) * side >= width * commit && velocity * side > -backSpeed
  }

  func beside(_ step: Int) -> BrowserTab? {
    tabBeside(browser.app.tabs, active: browser.app.activeTabId, step: step)
  }

  /// 0 with the page in its place, 1 with the next one over it.
  func progress(at travel: CGFloat) -> CGFloat {
    incoming == nil ? 0 : min(1, abs(travel) / width)
  }

  /// The finger has gone `distance` since it came down. A page still moving stops under it and goes on from there.
  func moved(_ distance: CGFloat, at time: Date) {
    guard browser.overlay == .none, !browser.tabChoicesLocked else { return }
    if !held {
      held = true
      speed = FingerSpeed()
      from = travel.value
      // Already on its way to the next tab and pushed on: it lands now, and this swipe is for the one after.
      if let heading, distance != 0, from != 0, (distance < 0) == (from < 0) {
        land(heading)
        from = 0
      }
    }
    if cover != nil { uncover() }
    speed.moved(to: distance, at: time)
    let next = min(width, max(-width, from + distance))
    aim(next)
    travel.set(incoming == nil ? next * Self.stiff : next)
    let past = incoming != nil && abs(next) > width * Self.commit
    guard past != (heading != nil) else { return }
    Haptics.tick()
    heading = past ? incoming : nil
  }

  /// The finger left, or was taken away (`time` nil): on to the tab coming in, or back.
  func ended(at time: Date?) {
    guard held else { return }
    held = false
    let velocity = time.map(speed.lifted) ?? 0
    let side: CGFloat = travel.value < 0 ? -1 : 1
    guard time != nil, let target = incoming, Self.commits(travel: travel.value, velocity: velocity, width: width) else {
      heading = nil
      guard !UIAccessibility.isReduceMotionEnabled else { return clear() }
      travel.spring(to: 0, Motion.open, velocity: velocity) { [weak self] in self?.clear() }
      return
    }
    Haptics.commit()
    heading = target
    if UIAccessibility.isReduceMotionEnabled {
      fadeIn(target)
    } else {
      travel.spring(to: side * width, Motion.open, velocity: velocity) { [weak self] in self?.land(target) }
    }
  }

  /// What comes in for the way the finger went: the tab beside this one, a new one past the last, or nothing.
  private func aim(_ travel: CGFloat) {
    let next = travel == 0 ? nil : beside(travel < 0 ? 1 : -1)
    let coming = next.map(Heading.tab) ?? (travel < 0 && browser.hasPage ? .new : nil)
    if coming != incoming { incoming = coming }
  }

  private func land(_ target: Heading) {
    clear()
    if let tab = target.tab {
      cover(tab)
      browser.swiped(to: tab)
    } else {
      browser.swipedToNewTab()
    }
  }

  /// With reduced motion the next page fades in where it will be, instead of sliding there.
  private func fadeIn(_ target: Heading) {
    guard let tab = target.tab else { return land(target) }
    cover = tab
    withAnimation(Motion.fade) { coverShown = true }
    covering?.cancel()
    covering = Task { [weak self] in
      try? await Task.sleep(nanoseconds: UInt64(Motion.fadeDuration * 1_000_000_000))
      if !Task.isCancelled { self?.land(target) }
    }
  }

  private func clear() {
    travel.set(0)
    incoming = nil
    heading = nil
  }

  /// How long the picture stays over a page that has yet to draw, and the longest it waits for one that's slow.
  private static let coverWait: UInt64 = 140_000_000
  private static let coverLimit: TimeInterval = 4

  /// Holds `tab`'s picture over its page until the page has drawn (most of the way loaded), so a tab coming back from
  /// its saved state never shows white. A page already drawn gets none.
  func cover(_ tab: BrowserTab) {
    covering?.cancel()
    // WebKit keeps every loaded page drawn: one that's there already needs no picture, which would only ghost over it.
    guard !drawn(tab.id) else { return uncover() }
    cover = tab
    coverShown = true
    covering = Task { [weak self] in
      let start = Date()
      try? await Task.sleep(nanoseconds: Self.coverWait)
      while !Task.isCancelled, let self, self.browser.app.activeTabId == tab.id, !self.drawn(tab.id), Date().timeIntervalSince(start) < Self.coverLimit {
        try? await Task.sleep(nanoseconds: 50_000_000)
      }
      guard !Task.isCancelled, let self else { return }
      withAnimation(Motion.fade) { self.coverShown = false }
      try? await Task.sleep(nanoseconds: UInt64(Motion.fadeDuration * 1_000_000_000))
      if !Task.isCancelled { self.cover = nil }
    }
  }

  private func uncover() {
    covering?.cancel()
    cover = nil
    coverShown = false
  }

  /// The page has something on screen: it finished loading, or is most of the way there.
  private func drawn(_ id: String) -> Bool {
    guard let state = browser.navigation[id], !state.url.isEmpty else { return false }
    return !state.isLoading || state.progress >= 0.5
  }
}

/// Follows a finger that slides the tabs, on the bar or on pages still moving, and one that drags the bar up.
struct TabDrag: ViewModifier {
  @ObservedObject var browser: BrowserModel
  @ObservedObject var swipe: TabSwipe
  /// The bar, which also opens the tab view when it's dragged up.
  var bar = true
  /// A held button has the finger.
  var blocked = false
  /// Which way the finger went once it could tell: sideways slides between tabs, up opens the tab view.
  @State private var axis: Axis?
  @GestureState private var touching = false

  /// How far a finger goes before it's a swipe rather than a tap.
  private static let slop: CGFloat = 12

  func body(content: Content) -> some View {
    content
      // Above the buttons' own taps. A finger that catches a moving page isn't a tap on what's under it.
      .highPriorityGesture(drag, including: blocked ? .subviews : .all)
      .onChange(of: touching) { now in
        // Cut short (the system took the finger), the page goes back.
        guard !now else { return }
        axis = nil
        swipe.ended(at: nil)
        browser.lift.ended(up: 0, at: nil)
      }
  }

  private var drag: some Gesture {
    DragGesture(minimumDistance: swipe.incoming == nil ? Self.slop : 0, coordinateSpace: .global)
      .updating($touching) { _, held, _ in held = true }
      .onChanged { value in
        if axis == nil { axis = way(of: value.translation) }
        if axis == .horizontal {
          swipe.moved(value.translation.width, at: value.time)
        } else {
          browser.lift.moved(up: -value.translation.height, at: value.time)
        }
      }
      .onEnded { value in
        let way = axis
        axis = nil
        if way == .horizontal {
          swipe.ended(at: value.time)
        } else {
          browser.lift.ended(up: -value.translation.height, at: value.time)
        }
      }
  }

  /// Sideways for the tabs, up for the tab view. A page already moving one way goes on that way.
  private func way(of moved: CGSize) -> Axis {
    if !bar || swipe.incoming != nil { return .horizontal }
    if browser.lift.carried != nil { return .vertical }
    return abs(moved.width) > abs(moved.height) ? .horizontal : .vertical
  }
}

/// The page giving way under one coming in: it follows slower, smaller and darker each moment. What's in it fills the
/// screen without asking for the safe area: a view that has moved no longer reaches it.
private struct GivesWay<Backdrop: View>: ViewModifier {
  @ObservedObject var swipe: TabSwipe
  @ObservedObject var travel: SpringValue
  /// What a see-through screen takes along with it, such as the start page's wallpaper.
  @ViewBuilder let backdrop: Backdrop

  func body(content: Content) -> some View {
    let progress = swipe.progress(at: travel.value)
    content
      .background { if swipe.incoming != nil { backdrop } }
      .overlay(Paint.dim.opacity(TabSwipe.dim * progress).allowsHitTesting(false))
      .scaleEffect(1 - TabSwipe.shrink * progress)
      .offset(x: swipe.incoming == nil ? travel.value : travel.value * TabSwipe.pageSpeed)
  }
}

extension View {
  func givesWay(to swipe: TabSwipe, @ViewBuilder with backdrop: () -> some View = { EmptyView() }) -> some View {
    modifier(GivesWay(swipe: swipe, travel: swipe.travel, backdrop: backdrop))
  }

  func tabDrag(_ browser: BrowserModel, bar: Bool = true, blocked: Bool = false) -> some View {
    modifier(TabDrag(browser: browser, swipe: browser.tabSwipe, bar: bar, blocked: blocked))
  }
}

/// The tab coming in over the page. A finger on it catches the pages as one on the bar does.
struct TabSwipeLayer: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  @ObservedObject var swipe: TabSwipe
  @ObservedObject var travel: SpringValue
  let wallpaperScheme: ColorScheme
  let safeTop: CGFloat

  init(browser: BrowserModel, wallpaperScheme: ColorScheme, safeTop: CGFloat) {
    self.browser = browser
    self.wallpaperScheme = wallpaperScheme
    self.safeTop = safeTop
    swipe = browser.tabSwipe
    travel = browser.tabSwipe.travel
  }

  var body: some View {
    if let incoming = swipe.incoming {
      Group {
        if let tab = incoming.tab, !tab.url.isEmpty {
          let color = browser.pageColors[tab.id]
          TabPicture(tab: tab, color: color)
            .padding(.top, safeTop)
            .background(TabPicture.back(color))
        } else {
          newTab.environment(\.colorScheme, wallpaperScheme)
        }
      }
      .compositingGroup()
      .elevation(.lifted)
      .offset(x: travel.value + (travel.value < 0 ? swipe.width : -swipe.width))
      .ignoresSafeArea(edges: [.top, .bottom])
      .accessibilityHidden(true)
      Color.clear.contentShape(Rectangle()).tabDrag(browser, bar: false)
        .accessibilityHidden(true)
    }
  }

  /// The new tab coming in past the last tab: the start page's wallpaper, and what it's for.
  private var newTab: some View {
    ZStack {
      WallpaperView(id: app.preferences.wallpaper)
      VStack(spacing: Space.md) {
        BayIconView(.add, size: 40, color: BayColor.foreground.opacity(0.7))
        BayText(strings.t("tabs.newTab"), variant: .headline, tone: .overWallpaper)
      }
    }
    .allowsHitTesting(false)
  }
}

/// The tab just swiped or zoomed to, as its picture, over its page until the page draws.
struct TabCoverLayer: View {
  let browser: BrowserModel
  @ObservedObject var swipe: TabSwipe
  let safeTop: CGFloat

  var body: some View {
    if let tab = swipe.cover {
      let color = browser.pageColors[tab.id]
      TabPicture(tab: tab, color: color)
        .padding(.top, safeTop)
        .background(TabPicture.back(color))
        .opacity(swipe.coverShown ? 1 : 0)
        .lifted(browser)
        .ignoresSafeArea(edges: [.top, .bottom])
    }
  }
}
