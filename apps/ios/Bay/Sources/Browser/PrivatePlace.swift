import BayCore
import BayDesign
import SwiftUI

/// What the tab view and the start page stand on: the wallpaper, or Private's own surface, which fades in over it.
struct SideBackground: View {
  @EnvironmentObject private var app: AppModel

  var body: some View {
    ZStack {
      WallpaperView(id: app.preferences.wallpaper)
      if app.showingPrivate {
        PrivateColor.surface.ignoresSafeArea().transition(.opacity)
      }
    }
    .animation(Motion.fade, value: app.showingPrivate)
  }
}

/// Private's tab view: its cards, what Private is while there are none, or the lock. It has no space to swipe to.
struct PrivateTabs: View {
  @Environment(\.accessibilityReduceMotion) private var reduced
  @Environment(\.dynamicTypeSize) private var textSize
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  @StateObject private var cardDrag = TabDrop()
  @State private var cardNames = CardNames()

  var body: some View {
    GeometryReader { geometry in
      VStack(spacing: 0) {
        TabViewHeader(browser: browser, space: nil, onFeed: {}, onSettings: onSettings)
          .disabled(browser.tabSelection != nil)
          .frame(minHeight: TabViewHeader.height)
          .padding(.horizontal, Space.gutter)
          .padding(.vertical, Space.sm)
        if browser.locked {
          PrivateLockView(onUnlock: browser.unlock)
        } else {
          cards(width: geometry.size.width - 2 * Space.gutter)
        }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("private-tabs")
    .accessibilityAction(.escape) { browser.lift.close() }
    .onChange(of: browser.switcherTabs.map(\.id)) { ids in
      if let selection = browser.tabSelection, !selection.isSubset(of: ids) { browser.tabSelection = selection.intersection(ids) }
    }
    .onDisappear { if !browser.tabsUp { browser.tabSelection = nil } }
  }

  /// Few tabs stand at the list's foot, by the bar; more than fit scroll. It opens at the tab showing.
  private func cards(width: CGFloat) -> some View {
    let tabs = browser.switcherTabs
    let names = cardNames.of(tabs)
    let lines: CGFloat = names.values.contains { $0.site != nil } ? 2 : 1
    let layout = TabGridLayout(width: width, caption: TextVariant.caption.line(textSize) * lines)
    return GeometryReader { geometry in
      let height = geometry.size.height
      ScrollViewReader { reader in
        ScrollView(showsIndicators: false) {
          Group {
            if tabs.isEmpty {
              NoPrivateTabs()
            } else {
              grid(tabs, names: names, layout: layout, room: height - Space.sm - TabSwitcher.foot)
            }
          }
          .padding(.top, Space.sm)
          .padding(.bottom, TabSwitcher.foot)
          .frame(width: width)
          .frame(minHeight: height, alignment: .bottom)
          .padding(.horizontal, Space.gutter)
          .background {
            Color.clear.contentShape(Rectangle()).onTapGesture { if browser.tabSelection == nil { browser.lift.close() } }
          }
        }
        .tabTopFade()
        .onAppear { reader.scrollTo(app.activeTabId, anchor: .center) }
      }
    }
  }

  private func grid(_ tabs: [BrowserTab], names: [String: CardTitle], layout: TabGridLayout, room: CGFloat) -> some View {
    let leading = layout.leading(cards: tabs.count, above: 0, room: room)
    return LazyVGrid(columns: layout.items, alignment: .leading, spacing: Space.lg) {
      ForEach(0..<leading, id: \.self) { _ in Color.clear.frame(height: 1).accessibilityHidden(true) }
      ForEach(Array(tabs.enumerated()), id: \.element.id) { index, tab in
        TabCard(
          tab: tab, name: names[tab.id], index: index, count: tabs.count, layout: layout, active: tab.id == app.activeTabId, percent: 0,
          browser: browser, lift: browser.lift, groupColor: nil, cardDrag: cardDrag
        )
        .transition(.opacity)
      }
    }
    .modifier(TabGridHeight(rows: (leading + tabs.count + layout.columns - 1) / layout.columns, pitch: layout.cell + Space.lg))
    .animation(reduced ? nil : .easeInOut(duration: 0.28), value: tabs.map(\.id))
  }
}

/// What stands in Private's tab view while no private tab is open.
private struct NoPrivateTabs: View {
  @EnvironmentObject private var strings: Strings

  var body: some View {
    PrivateNote(title: strings.t("private.empty"), variant: .headline, words: [strings.t("private.notice")])
      .padding(.vertical, Space.xxl)
      .accessibilityIdentifier("private-empty")
  }
}

/// The start page of a private tab says what Private keeps from the phone, and what it doesn't.
struct PrivateStart: View {
  @EnvironmentObject private var strings: Strings

  var body: some View {
    PrivateNote(title: strings.t("tabs.private"), variant: .display, words: [strings.t("private.notice"), strings.t("private.kept")])
      .padding(.horizontal, Space.xxl)
      .frame(maxHeight: .infinity)
      .accessibilityIdentifier("private-start")
  }
}

private struct PrivateNote: View {
  let title: String
  let variant: TextVariant
  let words: [String]

  private static let maxWidth: CGFloat = 360

  var body: some View {
    VStack(spacing: Space.md) {
      BayIconView(.private, size: 40, color: PrivateColor.ink)
      BayText(title, variant: variant, color: PrivateColor.ink).accessibilityAddTraits(.isHeader)
      ForEach(words, id: \.self) { BayText($0, variant: .subhead, color: PrivateColor.muted) }
    }
    .multilineTextAlignment(.center)
    .frame(maxWidth: Self.maxWidth)
    .frame(maxWidth: .infinity)
    .accessibilityElement(children: .contain)
  }
}

/// The glasses at the bar's start open Private and close it, with how many private tabs are open.
struct PrivateButton: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  private var label: String {
    switch browser.privateCount {
    case 0: return strings.t("private.tabs")
    case 1: return strings.t("private.one")
    case let count: return strings.t("private.count", ["count": "\(count)"])
    }
  }

  var body: some View {
    BarButton(.private, label: label, on: browser.inPrivate, badge: browser.privateCount, action: browser.togglePrivate)
      .accessibilityIdentifier("bar-private")
  }
}

/// The way out of Private in words, beside the glasses that lead out of it too.
struct BackToSpace: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  var body: some View {
    if let space = browser.activeSpace {
      let name = spaceName(space, strings)
      Button(action: browser.leavePrivate) {
        HStack(spacing: Space.sm) {
          SpaceGlyph(space: space, name: name, size: IconSize.control)
          BayText(strings.t("private.back", ["space": name]), variant: .callout).lineLimit(1)
        }
        .padding(.horizontal, Space.lg)
        .frame(height: BarSize.height)
        .contentShape(Capsule())
        .bayGlass(Capsule(), tint: PrivateColor.fill)
        .elevation(.floating)
      }
      .buttonStyle(.pressFeedback)
      .accessibilityIdentifier("private-back")
    }
  }
}
