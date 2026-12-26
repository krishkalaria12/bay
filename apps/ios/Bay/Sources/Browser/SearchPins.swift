import BayCore
import BayDesign
import SwiftUI

/// The space's pinned tabs over an empty field: one row that slides sideways, each a tap from the tab itself.
struct SearchPins: View {
  @EnvironmentObject private var strings: Strings
  let pins: [SearchPin]
  /// The search inside a pin's site, by the pin, where Bay can.
  let sites: [String: SearchScope]
  let open: (SearchPin) -> Void
  /// Loads the pin's site in the tab showing instead of going to its own; nil where there is no such tab.
  let openHere: ((SearchPin) -> Void)?
  let searchSite: (SearchScope) -> Void

  /// How tall the row is with its heading.
  static func height(_ typeSize: DynamicTypeSize) -> CGFloat {
    TextVariant.footnote.line(typeSize) + Space.sm + SearchSheet.pinIcon + Space.xs + TextVariant.caption.line(typeSize) + Space.sm
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      BayText(strings.t("search.pins"), variant: .footnote, tone: .muted)
        .padding(.horizontal, Space.gutter)
        .accessibilityHidden(true)
      GeometryReader { proxy in
        let width = SearchSheet.pinWidth(room: proxy.size.width - Space.md, count: pins.count)
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(alignment: .top, spacing: 0) {
            ForEach(Array(pins.enumerated()), id: \.element.site.id) { index, pin in
              tile(pin, width: width).accessibilityIdentifier("search-pin-\(index)")
            }
          }
          .padding(.horizontal, Space.md)
        }
      }
    }
    .padding(.bottom, Space.sm)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text(verbatim: strings.t("search.pins")))
    .accessibilityIdentifier("search-pins")
  }

  private func tile(_ pin: SearchPin, width: CGFloat) -> some View {
    Button { open(pin) } label: {
      VStack(spacing: Space.xs) {
        SiteIcon(url: pin.site.url, size: SearchSheet.pinIcon)
        BayText(pin.name, variant: .caption).lineLimit(1).padding(.horizontal, Space.xxs)
      }
      .frame(width: width)
      .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .contextMenu {
      if let openHere {
        Button { openHere(pin) } label: { Label(strings.t("search.openHere"), systemImage: BayIcon.link.symbol) }
          .accessibilityIdentifier("search-pin-here")
      }
      if let site = sites[pin.site.id] {
        Button { searchSite(site) } label: { Label(strings.t("search.thisSite"), systemImage: BayIcon.search.symbol) }
          .accessibilityIdentifier("search-pin-site")
      }
    }
    .accessibilityLabel(Text(verbatim: strings.t("search.pinnedTab", ["name": pin.name])))
  }
}
