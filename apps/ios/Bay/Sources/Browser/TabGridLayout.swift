import BayCore
import BayDesign
import SwiftUI

/// The grid's measures at a width: as many columns as hold cards of a good size, and what a row of them takes.
struct TabGridLayout {
  static let gap: CGFloat = 10
  /// A card is a little taller than wide, like a phone's page shrunk down.
  private static let cardRatio: CGFloat = 1.32

  let columns: Int
  let card: CGSize
  /// The words under a card.
  let caption: CGFloat

  init(width: CGFloat, caption: CGFloat) {
    columns = Int(tabGridColumns(width: width, gap: Self.gap))
    let cardWidth = floor((width - Self.gap * CGFloat(columns - 1)) / CGFloat(columns))
    card = CGSize(width: cardWidth, height: (cardWidth * Self.cardRatio).rounded())
    self.caption = caption
  }

  var cell: CGFloat { card.height + Space.xs + caption }
  var items: [GridItem] {
    Array(repeating: GridItem(.fixed(card.width), spacing: Self.gap, alignment: .top), count: columns)
  }

  /// Empty places before the first card, so the newest stands nearest the + while all of them fit on the screen.
  func leading(cards: Int, above: CGFloat, room: CGFloat) -> Int {
    guard cards > 0 else { return 0 }
    return Int(
      tabGridPlacement(
        cards: UInt32(cards), columns: UInt32(columns), cardHeight: cell, gap: Space.lg, above: above, room: max(0, room)
      ).leadingCells)
  }
}

/// The cards' names, worked out again only when the tabs change: a card being carried redraws the grid every frame.
@MainActor
final class CardNames {
  private var tabs: [BrowserTab] = []
  private var names: [String: CardTitle] = [:]

  func of(_ tabs: [BrowserTab]) -> [String: CardTitle] {
    if tabs != self.tabs {
      self.tabs = tabs
      names = Dictionary(zip(tabs.map(\.id), cardTitles(tabs: tabs)), uniquingKeysWith: { first, _ in first })
    }
    return names
  }
}

extension View {
  /// Cards scrolled under the tab view's header go out softly.
  func tabTopFade() -> some View {
    mask(
      VStack(spacing: 0) {
        LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: Space.sm)
        Color.black
      }
      .ignoresSafeArea(edges: .bottom))
  }
}

/// What a space says without an open page.
struct NoTabs: View {
  @EnvironmentObject private var strings: Strings

  var body: some View {
    VStack(spacing: Space.xs) {
      BayText(strings.t("tabs.empty"), variant: .headline)
      BayText(strings.t("tabs.emptyDetail"), variant: .subhead, tone: .overWallpaper)
    }
    .multilineTextAlignment(.center)
    .frame(maxWidth: .infinity)
    .padding(.top, Space.xxl)
    // Clear of the message that offers the last tabs back.
    .padding(.bottom, BarSize.height + Space.xxl)
    .accessibilityElement(children: .combine)
    .accessibilityIdentifier("tabs-empty")
  }
}
