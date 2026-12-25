import BayCore
import BayDesign
import SwiftUI

/// The Tabs button: the tabs used last, fanned, and how many are open on this side. A tap opens the tab view. Holding it
/// brings the spaces with their names, the nearest first, then a new space and Private, under the tabs used last.
struct TabsButton: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let privately: Bool

  /// How many of the tabs used last a held Tabs shows.
  private static let recent = 3

  var body: some View {
    // As the tab view counts them: a pinned site's open tab shows in Pinned, not among the tabs.
    let count = browser.tabChoicesLocked ? 0 : browser.switcherTabs.count
    let label = count > 1 ? strings.t("bar.tabsOpen", ["count": "\(count)"]) : strings.t("bar.tabs")
    Button {
      // A hold's lift comes as a tap too, before or just after the hold ends.
      guard !browser.holdMenu.swallowsTap else { return }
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
    .holdMenu(browser.holdMenu, side: .start, items: spaces, tiles: used)
    .accessibilityLabel(Text(verbatim: spoken(label)))
    .accessibilityShowsLargeContentViewer { Label(label, systemImage: BayIcon.tabs.symbol) }
    .accessibilityHint(Text(verbatim: strings.t("tabs.holdHint")))
    .holdActions { spaces().filter { !$0.current } + used().filter { $0.tab == nil } }
    .accessibilityIdentifier("bar-tabs")
  }

  private func spoken(_ tabs: String) -> String {
    if privately { return tabs + ", " + strings.t("tabs.private") }
    guard app.spaces.count > 1, let space = browser.activeSpace else { return tabs }
    return strings.t("bar.inSpace", ["label": tabs, "space": spaceName(space, strings)])
  }

  /// The spaces from the bottom up, then a new one, then Private. In Private no space is the one showing.
  private func spaces() -> [HoldItem] {
    let places = app.spaces.map { space -> HoldItem in
      let name = spaceName(space, strings)
      return HoldItem(
        id: "hold-space-\(space.id)", label: name, icon: .tabs, spoken: strings.t("tabs.switchSpace", ["name": name]),
        space: space, current: !privately && space.id == app.activeSpaceId
      ) { browser.switchSpace(space.id) }
    }
    return [
      HoldItem(
        id: "hold-private", label: strings.t("tabs.private"), icon: .private, spoken: strings.t("private.tabs"), current: privately,
        pick: browser.enterPrivate),
      HoldItem(id: "hold-new-space", label: strings.t("tabsMenu.newSpace"), icon: .add, pick: browser.newSpace),
    ] + places.reversed()
  }

  /// The tabs used last on this side, and the steps back and forward through them.
  private func used() -> [HoldItem] {
    guard !browser.tabChoicesLocked else { return [] }
    let recent = browser.recentChoices.prefix(Self.recent).enumerated().map { index, tab in
      HoldItem(id: "hold-recent-\(index)", label: tab.title.isEmpty ? hostOf(url: tab.url) : tab.title, icon: .tabs, tab: tab) {
        browser.pickRecent(tab.id)
      }
    }
    let trail = [false, true].filter { app.store.canJumpTab(forward: $0) }.map { forward in
      HoldItem(
        id: forward ? "hold-trail-forward" : "hold-trail-back", label: strings.t(forward ? "tabs.trailForward" : "tabs.trailBack"),
        icon: forward ? .forward : .back
      ) { browser.jumpTab(forward: forward) }
    }
    return recent + trail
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
      if count > 1 { CountBadge(count: count).offset(x: 12, y: -8) }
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
