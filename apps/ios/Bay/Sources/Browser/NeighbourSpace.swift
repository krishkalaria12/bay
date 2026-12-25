import BayCore
import BayDesign
import SwiftUI

/// A space beside the one showing while a swipe pulls it in: its name and its tabs' pictures, drawn only.
struct NeighbourSpace: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let space: BrowserSpace
  let cardWidth: CGFloat
  let cardHeight: CGFloat
  let gap: CGFloat
  let columns: Int

  var body: some View {
    let name = spaceName(space, strings)
    // Private tabs stay out of sight, as they do in their own space's page until it shows.
    let tabs = app.allTabs.filter { $0.spaceId == space.id && !$0.private }.prefix(8)
    VStack(alignment: .leading, spacing: Space.lg) {
      HStack(spacing: Space.sm) {
        SpaceGlyph(space: space, name: name, size: 30)
        BayText(name, variant: .title).lineLimit(1)
        Spacer(minLength: 0)
      }
      .frame(minHeight: 44)
      LazyVGrid(columns: Array(repeating: GridItem(.fixed(cardWidth), spacing: gap), count: columns), alignment: .leading, spacing: Space.lg) {
        ForEach(Array(tabs), id: \.id) { tab in
          picture(tab)
            .frame(width: cardWidth, height: cardHeight)
            .background(BayColor.surface)
            .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).stroke(BayColor.hairline, lineWidth: 1 / UIScreen.main.scale))
            .elevation(.floating)
        }
      }
    }
    .padding(.horizontal, Space.gutter)
    .padding(.top, Space.sm)
    .frame(maxWidth: .infinity, alignment: .leading)
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  @ViewBuilder private func picture(_ tab: BrowserTab) -> some View {
    if let snapshot = tab.snapshot {
      FileImage(uri: snapshot, points: max(cardWidth, cardHeight)) { image in
        image.resizable().scaledToFill().frame(width: cardWidth, height: cardHeight, alignment: .top).clipped()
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
