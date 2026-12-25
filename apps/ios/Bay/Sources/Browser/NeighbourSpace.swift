import BayCore
import BayDesign
import SwiftUI

/// A space beside the one showing while a swipe pulls it in: its name and its tabs' pictures, drawn only.
struct NeighbourSpace: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.dynamicTypeSize) private var textSize
  let space: BrowserSpace

  var body: some View {
    let name = spaceName(space, strings)
    VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: Space.sm) {
        SpaceGlyph(space: space, name: name, size: 30)
        BayText(name, variant: .title).lineLimit(1)
        Spacer(minLength: 0)
      }
      .frame(minHeight: TabViewHeader.height)
      .padding(.horizontal, Space.gutter)
      .padding(.vertical, Space.sm)
      GeometryReader { geometry in cards(in: geometry.size) }
    }
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  /// The first screenful, standing where the tab view puts it.
  private func cards(in size: CGSize) -> some View {
    // Private tabs stay out of sight, as they do in their own space's page until it shows.
    let tabs = app.allTabs.filter { $0.spaceId == space.id && !$0.private && !$0.url.isEmpty }.prefix(12)
    let layout = TabGridLayout(width: size.width - 2 * Space.gutter, caption: TextVariant.caption.line(textSize))
    let room = size.height - Space.sm - TabSwitcher.foot
    let rows = CGFloat((tabs.count + layout.columns - 1) / layout.columns)
    let fits = rows * (layout.cell + Space.lg) - Space.lg <= room
    return LazyVGrid(columns: layout.items, alignment: .leading, spacing: Space.lg) {
      ForEach(0..<layout.leading(cards: tabs.count, above: 0, room: room), id: \.self) { _ in Color.clear.frame(height: 1) }
      ForEach(Array(tabs), id: \.id) { tab in
        picture(tab, layout.card)
          .frame(width: layout.card.width, height: layout.card.height)
          .background(BayColor.surface)
          .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
          .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).stroke(BayColor.hairline, lineWidth: 1 / UIScreen.main.scale))
          .elevation(.floating)
          .frame(height: layout.cell, alignment: .top)
      }
    }
    .padding(.horizontal, Space.gutter)
    .padding(.top, Space.sm)
    .padding(.bottom, TabSwitcher.foot)
    .frame(width: size.width, height: size.height, alignment: fits ? .bottom : .top)
    .clipped()
  }

  @ViewBuilder private func picture(_ tab: BrowserTab, _ card: CGSize) -> some View {
    if let snapshot = tab.snapshot {
      FileImage(uri: snapshot, points: max(card.width, card.height)) { image in
        image.resizable().scaledToFill().frame(width: card.width, height: card.height, alignment: .top).clipped()
      } placeholder: { failed in
        if failed, !tab.url.isEmpty { SiteIcon(url: tab.url, size: 32) } else { Color.clear }
      }
    } else if !tab.url.isEmpty {
      SiteIcon(url: tab.url, size: 32)
    } else {
      WallpaperView(id: app.preferences.wallpaper)
    }
  }
}
