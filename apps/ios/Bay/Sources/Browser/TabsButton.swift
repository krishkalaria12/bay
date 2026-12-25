import BayCore
import BayDesign
import SwiftUI

/// The Tabs button: the tabs used last, fanned, and how many are open. A tap opens the tab view; holding it brings the
/// column of spaces.
struct TabsButton: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let privately: Bool
  /// Holding Tabs: the column of spaces above the bar, and the one under the finger.
  @Binding var sliding: Bool
  @State private var slideTarget: SlideTarget?
  /// When a hold last let go, so the tap the lift also makes doesn't open the tab view.
  @State private var holdEnded = Date.distantPast
  @GestureState private var holding = false
  @State private var holdOrigin = ""
  @State private var previews: [BrowserTab] = []
  @State private var targets: [SlideTarget: CGRect] = [:]
  @Environment(\.layoutDirection) private var direction
  @State private var tabsFrame: CGRect = .zero

  /// Tabs, with the open tabs' count. Holding it brings the column of spaces, the one showing on a soft grey circle: slide
  /// to one and lift to switch, or to + for a new one. Lifting without sliding puts it away.
  var body: some View {
    let app = browser.app
    // As the tab view counts them: a pinned site's open tab shows in Pinned, not among the tabs.
    let count = browser.switcherTabs.count
    let spaced = app.spaces.count > 1
    let space = browser.activeSpace
    let tabsLabel = count > 1 ? strings.t("bar.tabsOpen", ["count": "\(count)"]) : strings.t("bar.tabs")
    let label = spaced && space != nil ? strings.t("bar.inSpace", ["label": tabsLabel, "space": spaceName(space!, strings)]) : tabsLabel
    return Button {
      // A hold's lift comes as a tap too, before or just after the hold ends.
      guard !sliding, Date().timeIntervalSince(holdEnded) > 0.4 else { return }
      browser.count(.tabsTap)
      browser.lift.open()
    } label: {
      TabStack(browser: browser, count: count)
        .frame(width: BarSize.button, height: BarSize.button)
        .contentShape(Circle())
        .bayGlass(Circle(), tint: privately ? PrivateColor.surface : nil)
        .elevation(.floating)
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityShowsLargeContentViewer { Label(tabsLabel, systemImage: BayIcon.tabs.symbol) }
    .accessibilityHint(Text(verbatim: strings.t("tabs.holdHint")))
    .simultaneousGesture(spaceSlide)
    .onChange(of: holding) { active in
      // Gesture cancellation (including a system interruption) doesn't call onEnded.
      if !active, sliding { dismissHold() }
    }
    .onChange(of: app.activeTabId) { _ in if sliding { dismissHold() } }
    .onChange(of: browser.locked) { if $0, sliding { dismissHold() } }
    // The spaces stand in a column above the button while it's held, the nearest first.
    .overlay(alignment: .bottom) {
      if sliding {
        SpaceSlideColumn(spaces: app.spaces, current: app.activeSpaceId, target: slideTarget)
          .fixedSize()
          // Lifted clear of the button: an alignment guide here was dropped, which left the column over the button.
          .offset(y: -(SpaceSlideColumn.gap + tabsFrame.height))
          .transition(.scale(scale: 0.8, anchor: .bottom).combined(with: .opacity))
      }
    }
    .overlay(alignment: .bottom) {
      if sliding, !browser.tabChoicesLocked, !previews.isEmpty || app.store.canJumpTab(forward: false) || app.store.canJumpTab(forward: true) {
        RecentSlide(browser: browser, previews: previews, target: slideTarget, frames: $targets)
          .fixedSize()
          .offset(x: (direction == .leftToRight ? 1 : -1) * (SpaceSlideColumn.cell / 2 + Space.sm + RecentSlide.width / 2),
                  y: -(SpaceSlideColumn.gap + tabsFrame.height))
          .transition(.opacity)
      }
    }
    .animation(Motion.settle.animation, value: sliding)
    // The button's place on screen: the column stands on it, so the cell under the finger is worked out from it.
    .background(GeometryReader { proxy in
      Color.clear
        .onAppear { tabsFrame = proxy.frame(in: .global) }
        .onChange(of: proxy.frame(in: .global)) { tabsFrame = $0 }
    })
    .modifier(SpaceActions(browser: browser))
    .accessibilityIdentifier("bar-tabs")
  }

  /// Hold Tabs, then slide: the space under the finger grows and ticks; lifting switches to it. Lifting where it
  /// started, or well away from the column, lets go of nothing.
  private var spaceSlide: some Gesture {
    LongPressGesture(minimumDuration: 0.35)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($holding) { _, held, _ in held = true }
      .onChanged { value in
        guard case .second(true, let drag) = value else { return }
        if !sliding {
          guard !browser.tabChoicesLocked else { return }
          holdOrigin = browser.app.activeTabId
          previews = Array(browser.recentChoices.prefix(3))
          sliding = true
          Haptics.tick()
        }
        guard let drag else { return }
        let moved = hypot(drag.translation.width, drag.translation.height) > 12
        let next = moved ? targets.first { $0.value.contains(drag.location) }?.key
          ?? SpaceSlideColumn.target(at: drag.location, above: tabsFrame, count: browser.app.spaces.count) : nil
        if next != slideTarget {
          slideTarget = next
          if next != nil { Haptics.selection() }
        }
      }
      .onEnded { value in
        guard sliding else { return }
        let target = slideTarget
        let valid = holdOrigin == browser.app.activeTabId && !browser.tabChoicesLocked
        dismissHold()
        guard case .second(true, _) = value, valid else { return }
        switch target {
        case .space(let index):
          if browser.app.spaces.indices.contains(index) { browser.switchSpace(browser.app.spaces[index].id) }
        case .add: browser.newSpace()
        case .recent(let id): browser.pickRecent(id)
        case .trail(let forward): browser.jumpTab(forward: forward)
        case nil: break
        }
      }
  }

  private func dismissHold() {
    holdEnded = Date()
    sliding = false
    slideTarget = nil
    previews = []
    targets = [:]
  }
}

/// The Tabs button's face: the tabs used last before the one showing, as two small fanned cards
/// of their pictures, with the open tabs' count on a badge at their corner from two tabs on. The button's label says the
/// count, so VoiceOver skips it.
struct TabStack: View {
  @ObservedObject var browser: BrowserModel
  let count: Int

  var body: some View {
    let cards = browser.recentTabs
    ZStack(alignment: .topLeading) {
      ForEach(Array(cards.enumerated().reversed()), id: \.element.id) { index, tab in
        let front = index == 0
        TabStackCard(tab: tab, size: CGSize(width: 19, height: 26))
          .rotationEffect(.degrees(cards.count == 1 ? 0 : front ? 6 : -9))
          .offset(x: front && cards.count > 1 ? 7 : 3.5, y: front ? 1 : 3)
      }
    }
    .frame(width: 26, height: 30, alignment: .topLeading)
    .overlay(alignment: .topTrailing) {
      if count > 1 {
        // On one line however many there are: the badge grows past the cards rather than wrapping inside them.
        Text(verbatim: count > 99 ? "99+" : "\(count)")
          .font(.system(size: 9.5, weight: .bold))
          .lineLimit(1)
          .fixedSize()
          .foregroundColor(BayColor.background)
          .padding(.horizontal, 4)
          .frame(minWidth: 16, minHeight: 16)
          .background(BayColor.foreground, in: Capsule())
          .overlay(Capsule().stroke(BayColor.surface, lineWidth: 1.5))
          .offset(x: 12, y: -8)
      }
    }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
    .accessibilityIdentifier("tab-count")
  }
}

/// One of the Tabs button's small cards: the tab's picture from its top, else its site's icon on the card.
private struct TabStackCard: View {
  let tab: BrowserTab
  let size: CGSize

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 4, style: .continuous)
    ZStack {
      BayColor.surface
      if let snapshot = tab.snapshot {
        FileImage(uri: snapshot, points: size.width * 3) { image in
          image.resizable().scaledToFill().frame(width: size.width, height: size.height, alignment: .top).clipped()
        } placeholder: { _ in
          if !tab.url.isEmpty { SiteIcon(url: tab.url, size: size.width * 0.55) }
        }
      } else if !tab.url.isEmpty {
        SiteIcon(url: tab.url, size: size.width * 0.55)
      }
    }
    .frame(width: size.width, height: size.height)
    .clipShape(shape)
    .overlay(shape.stroke(BayColor.foreground.opacity(0.18), lineWidth: 1))
    .shadow(color: .black.opacity(0.25), radius: 1.5, y: 1)
  }
}

/// VoiceOver can't hold and slide, so Tabs offers each other space as an action, and a new one. iOS 15 has no list of
/// actions; there Tabs opens the tab view, whose spaces are buttons.
private struct SpaceActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  func body(content: Content) -> some View {
    if #available(iOS 16, *) {
      content.accessibilityActions {
        ForEach(browser.app.spaces.filter { $0.id != browser.app.activeSpaceId }, id: \.id) { other in
          Button(strings.t("tabs.switchSpace", ["name": spaceName(other, strings)])) { browser.switchSpace(other.id) }
        }
        Button(strings.t("tabsMenu.newSpace")) { browser.newSpace() }
        // VoiceOver can't slide to the recent tabs either.
        ForEach([false, true].filter { browser.app.store.canJumpTab(forward: $0) }, id: \.self) { forward in
          Button(strings.t(forward ? "tabs.trailForward" : "tabs.trailBack")) { browser.jumpTab(forward: forward) }
        }
      }
    } else {
      content
    }
  }
}

/// What a held Tabs button's finger is over in the row of spaces.
enum SlideTarget: Hashable {
  case space(Int)
  case add
  case recent(String)
  case trail(Bool)
}

/// The three most recent pages, frozen at touch-down. The bar owns the only gesture.
/// Leaving a closed tab's slot empty prevents its neighbour moving under the finger.
private struct RecentSlide: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let previews: [BrowserTab]
  let target: SlideTarget?
  @Binding var frames: [SlideTarget: CGRect]

  static let width: CGFloat = 222

  var body: some View {
    let title = previews.first { target == .recent($0.id) && live($0) }
    VStack(spacing: Space.sm) {
      if !previews.isEmpty {
        BayText(title.map { $0.title.isEmpty ? hostOf(url: $0.url) : $0.title } ?? strings.t("tabs.recent"),
                variant: .footnote, weight: .semibold)
          .lineLimit(1).frame(maxWidth: .infinity)
        HStack(spacing: Space.xs) {
          ForEach(previews, id: \.id) { tab in
            let selected = target == .recent(tab.id)
            let width = (Self.width - 2 * Space.sm - CGFloat(previews.count - 1) * Space.xs) / CGFloat(previews.count)
            ZStack {
              if live(tab) {
                BayColor.fill
                if let snapshot = tab.snapshot {
                  FileImage(uri: snapshot, points: max(width, 84)) { image in
                    image.resizable().scaledToFill().frame(width: width, height: 84, alignment: .top).clipped()
                  } placeholder: { _ in SiteIcon(url: tab.url, size: 24) }
                } else {
                  SiteIcon(url: tab.url, size: 24)
                }
              }
            }
            .frame(width: width, height: 84)
            .clipShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            .overlay {
              if selected && live(tab) {
                RoundedRectangle(cornerRadius: Radius.control, style: .continuous).strokeBorder(BayColor.accent, lineWidth: 3)
              }
            }
            .background { if live(tab) { measure(.recent(tab.id)) } }
          }
        }
      }
      HStack(spacing: Space.xs) {
        ForEach([false, true], id: \.self) { forward in
          let enabled = browser.app.store.canJumpTab(forward: forward)
          HStack(spacing: Space.xs) {
            BayIconView(forward ? .forward : .back, size: IconSize.small, color: BayColor.foreground)
            BayText(strings.t(forward ? "tabs.trailForward" : "tabs.trailBack"), variant: .caption)
              .lineLimit(2).minimumScaleFactor(0.8)
          }
          .frame(maxWidth: .infinity, minHeight: 44)
          .background(target == .trail(forward) ? BayColor.accent.opacity(0.32) : BayColor.fill,
                      in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
          .opacity(enabled ? 1 : 0.4)
          .background { if enabled { measure(.trail(forward)) } }
        }
      }
    }
    .padding(Space.sm)
    .frame(width: Self.width)
    .background(SpaceSlideColumn.solid(RoundedRectangle(cornerRadius: Radius.card, style: .continuous)))
    .allowsHitTesting(false)
    .accessibilityHidden(true)
    .accessibilityIdentifier("recent-slide")
  }

  private func live(_ tab: BrowserTab) -> Bool {
    browser.app.tabs.contains { $0.id == tab.id && $0.private == tab.private }
  }

  private func measure(_ key: SlideTarget) -> some View {
    GeometryReader { proxy in
      Color.clear
        .onAppear { frames[key] = proxy.frame(in: .global) }
        .onChange(of: proxy.frame(in: .global)) { frames[key] = $0 }
        .onDisappear { frames.removeValue(forKey: key) }
    }
  }
}

/// The column of spaces above a held Tabs button: each space's glyph in a cell of its own, the nearest space at the
/// bottom, the one under the finger larger with its name over the column, the space showing on a soft circle, and a
/// new space on top.
struct SpaceSlideColumn: View {
  @EnvironmentObject private var strings: Strings
  let spaces: [BrowserSpace]
  let current: String
  let target: SlideTarget?

  static let cell: CGFloat = 52

  private var targetName: String? {
    switch target {
    case .space(let index): return spaces.indices.contains(index) ? spaceName(spaces[index], strings) : nil
    case .add: return strings.t("tabsMenu.newSpace")
    case .recent, .trail, nil: return nil
    }
  }

  /// An opaque surface with the bar buttons' edge, so the page never shows through the spaces.
  static func solid<S: InsettableShape>(_ shape: S) -> some View {
    shape.fill(BayColor.background).overlay(shape.strokeBorder(BayColor.hairline, lineWidth: 1))
      .elevation(.floating)
  }

  /// The space between the Tabs button and the column standing on it.
  static let gap: CGFloat = Space.md

  /// The cell under `point`, in the column standing `gap` above the Tabs button at `button`, counting up from its
  /// bottom; nothing far to either side of it.
  static func target(at point: CGPoint, above button: CGRect, count: Int) -> SlideTarget? {
    guard button.height > 0, abs(point.x - button.midX) < cell / 2 + Space.sm else { return nil }
    let bottom = button.minY - gap
    let index = Int(((bottom - Space.sm - point.y) / cell).rounded(.down))
    if index == count { return .add }
    return (0..<count).contains(index) ? .space(index) : nil
  }

  var body: some View {
    VStack(spacing: Space.xs) {
      // What's under the finger, named over the column.
      if let name = targetName {
        BayText(name, variant: .footnote, weight: .semibold).lineLimit(1).fixedSize()
          .padding(.horizontal, Space.sm)
          .padding(.vertical, Space.xxs)
          .background(Self.solid(Capsule()))
      }
      VStack(spacing: 0) {
        BayIconView(.add, size: target == .add ? IconSize.control : IconSize.row, color: target == .add ? BayColor.foreground : BayColor.muted)
          .frame(width: Self.cell, height: Self.cell)
          .background {
            if target == .add { Circle().fill(BayColor.fill).frame(width: 44, height: 44) }
          }
        ForEach(Array(spaces.enumerated().reversed()), id: \.element.id) { index, space in
          let hovered = target == .space(index)
          SpaceGlyph(space: space, name: spaceName(space, strings), size: hovered ? 30 : 24)
            .frame(width: Self.cell, height: Self.cell)
            // The space showing sits on a soft circle; the one under the finger on a wash of its own colour.
            .background {
              if hovered {
                Circle().fill(spaceColor(space.color).opacity(0.22)).frame(width: 44, height: 44)
              } else if space.id == current {
                Circle().fill(BayColor.fill).frame(width: 40, height: 40)
              }
            }
        }
      }
      .padding(.vertical, Space.sm)
      .background(Self.solid(RoundedRectangle(cornerRadius: Self.cell / 2, style: .continuous)))
    }
    .animation(.easeOut(duration: 0.12), value: target)
    .accessibilityHidden(true)
    .accessibilityIdentifier("space-slide-row")
  }
}
