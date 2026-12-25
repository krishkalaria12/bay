import BayCore
import BayDesign
import SwiftUI

/// Caveat, the pen's hand (SIL OFL), registered from the bundle the first time it's drawn.
enum PenFont {
  @MainActor private static let name: String? = {
    guard let url = Bundle.main.url(forResource: "Caveat-SemiBold", withExtension: "ttf"),
      let provider = CGDataProvider(url: url as CFURL), let font = CGFont(provider)
    else { return nil }
    CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
    return font.postScriptName as String?
  }()

  @MainActor static func hand(_ size: CGFloat) -> Font {
    name.map { Font.custom($0, size: size) } ?? .system(size: size, weight: .semibold)
  }
}

// MARK: - Links

/// The tabs under the one in front: straight, peeking out above it.
struct LinksBehind: View {
  let colors: FirstRunColors

  var body: some View {
    let card = hero(step: .links)
    ZStack(alignment: .topLeading) {
      ForEach(0..<2, id: \.self) { i in
        let w = CGFloat(card.width) * (0.92 - 0.06 * CGFloat(i))
        RoundedRectangle(cornerRadius: CGFloat(card.radius), style: .continuous)
          .fill(colors.tile)
          .opacity(0.55 - 0.15 * Double(i))
          .frame(width: w, height: CGFloat(card.height))
          .offset(x: 201 - w / 2, y: CGFloat(card.y) - 12 - 11 * CGFloat(i))
          .zIndex(Double(-i))
      }
    }
    .accessibilityHidden(true)
  }
}

/// A tab: the page's picture and title, its lines, its address on glass.
struct WelcomeTab: View {
  let link: WelcomeLink
  let height: CGFloat
  @EnvironmentObject private var strings: Strings

  var body: some View {
    let title = strings.t(link.title)
    GeometryReader { proxy in
      VStack(spacing: 0) {
        ZStack(alignment: .bottomLeading) {
          LinearGradient(colors: link.colors.map { Color(hexString: $0) }, startPoint: .topLeading, endPoint: .bottomTrailing)
          BayText(title, variant: .title, weight: .heavy, color: .white)
            .padding(Space.lg)
        }
        .frame(height: proxy.size.height * 0.62)
        VStack(alignment: .leading, spacing: 9) {
          ForEach(0..<3, id: \.self) { i in
            Capsule()
              .fill(Color(hex: 0xECEAF1))
              .frame(width: i == 2 ? proxy.size.width * 0.5 : nil, height: 9)
              .frame(maxWidth: .infinity, alignment: .leading)
          }
        }
        .padding(Space.lg)
        Spacer(minLength: 0)
      }
      .background(Color.white)
      .overlay(alignment: .bottom) {
        HStack(spacing: 7) {
          WelcomeSiteIcon(host: link.host, size: 14)
          BayText(link.host, variant: .footnote, color: Color(hex: 0x1C1B19))
        }
        .frame(maxWidth: .infinity, minHeight: 34)
        .welcomeGlass(Capsule())
        .padding(.horizontal, 14)
        .padding(.bottom, 12)
      }
    }
    .environment(\.colorScheme, .light)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: "\(title), \(link.host)"))
  }
}

/// A link on its way in from another app: a pill at the top that grows into the tab in front.
struct LinkPill: View {
  let colors: FirstRunColors
  let link: WelcomeLink
  let landing: Bool
  let card: StageRect

  var body: some View {
    let pill = CGRect(x: 201 - 95, y: -6, width: 190, height: 40)
    let r = landing ? card.cgRect : pill
    HStack(spacing: Space.sm) {
      BayIconView(link.from == "mail" ? .share : .link, size: IconSize.inline, color: .white)
        .frame(width: 28, height: 28)
        .background(FirstRunColors.green, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
      BayText(link.host, variant: .callout, weight: .medium, color: colors.ink).lineLimit(1)
      Spacer(minLength: 0)
    }
    .padding(.leading, 6)
    .padding(.trailing, 14)
    .opacity(landing ? 0 : 1)
    .frame(width: r.width, height: r.height, alignment: .leading)
    .welcomeGlass(RoundedRectangle(cornerRadius: landing ? CGFloat(card.radius) : 20, style: .continuous))
    .offset(x: r.minX, y: r.minY)
    .accessibilityHidden(true)
  }
}
