import BayCore
import BayDesign
import SwiftUI

/// A space's colour: its glyph, its dot in the bar and the wash at the top of its page.
func spaceColor(_ color: SpaceColor) -> Color {
  switch color {
  case .gray: return SpaceTint.gray
  case .blue: return SpaceTint.blue
  case .green: return SpaceTint.green
  case .orange: return SpaceTint.orange
  case .red: return SpaceTint.red
  case .violet: return SpaceTint.violet
  }
}

/// A space's name as the user sees it: the first space shows in the current language while it keeps its first name.
@MainActor func spaceName(_ space: BrowserSpace, _ strings: Strings) -> String {
  space.id == "personal" && space.name == "Personal" ? strings.t("space.personal") : space.name
}

/// A space's mark: its emoji, or its first letter on its colour in a rounded square.
struct SpaceGlyph: View {
  let space: BrowserSpace
  let name: String
  let size: CGFloat

  var body: some View {
    Group {
      if let icon = space.icon {
        Text(verbatim: icon).font(.system(size: size * 0.82)).frame(width: size, height: size)
      } else {
        Text(verbatim: String(name.trimmingCharacters(in: .whitespaces).first ?? "•").uppercased())
          .font(.system(size: size * 0.5, weight: .bold))
          .foregroundColor(Paint.onColor)
          .frame(width: size, height: size)
          .background(spaceColor(space.color), in: RoundedRectangle(cornerRadius: size * 0.3, style: .continuous))
      }
    }
    .accessibilityHidden(true)
  }
}
