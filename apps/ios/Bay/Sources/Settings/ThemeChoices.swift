import BayCore
import BayDesign
import SwiftUI

/// The theme, chosen from three small drawings of Bay's own page and bar.
struct ThemeChoices: View {
  let row: SettingsRow
  let options: [SettingsOption]
  /// Its section says it already on its page, not among what a search finds.
  let titled: Bool
  let choose: (SettingsAction) -> Void
  @Environment(\.dynamicTypeSize) private var sizeCategory

  var body: some View {
    VStack(alignment: .leading, spacing: Space.md) {
      if titled { BayText(row.label).accessibilityAddTraits(.isHeader) }
      // Side by side, the names of the largest text would break into letters.
      if sizeCategory.isAccessibilitySize {
        VStack(alignment: .leading, spacing: Space.md) { ForEach(options, id: \.id) { button($0, beside: true) } }
      } else {
        HStack(alignment: .top, spacing: Space.md) { ForEach(options, id: \.id) { button($0, beside: false) } }
      }
    }
    .padding(Space.lg)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier(row.testId)
  }

  private func button(_ option: SettingsOption, beside: Bool) -> some View {
    Button {
      guard !option.selected else { return }
      Haptics.selection()
      choose(option.action)
    } label: {
      let shape = RoundedRectangle(cornerRadius: Radius.tile, style: .continuous)
      Stack(across: beside) {
        ThemeDrawing(choice: option.id)
          .frame(maxWidth: beside ? 96 : .infinity)
          .frame(height: 124)
          .clipShape(shape)
          .overlay(shape.strokeBorder(option.selected ? BayColor.accent : BayColor.hairline, lineWidth: option.selected ? 2 : 1))
        BayText(option.label, variant: .subhead, weight: option.selected ? .semibold : nil, tone: option.selected ? .accent : .default)
          .multilineTextAlignment(beside ? .leading : .center)
      }
      .frame(maxWidth: .infinity, alignment: beside ? .leading : .center)
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: option.label))
    .accessibilityAddTraits(option.selected ? .isSelected : [])
    .accessibilityIdentifier(option.testId)
  }
}

/// Its parts beside or under each other.
private struct Stack<Content: View>: View {
  let across: Bool
  @ViewBuilder let content: () -> Content

  var body: some View {
    if across { HStack(spacing: Space.lg, content: content) } else { VStack(spacing: Space.sm, content: content) }
  }
}

/// Bay in small: a page with the bar over its foot, in light, in dark, or in both, split from corner to corner, for the
/// phone's own.
private struct ThemeDrawing: View {
  let choice: String

  var body: some View {
    ZStack {
      if choice != "dark" { MiniBay().environment(\.colorScheme, .light) }
      if choice != "light" { MiniBay().environment(\.colorScheme, .dark).mask(LowerHalf(whole: choice == "dark")) }
    }
    .accessibilityHidden(true)
  }
}

private struct LowerHalf: Shape {
  let whole: Bool

  func path(in rect: CGRect) -> Path {
    guard !whole else { return Path(rect) }
    return Path {
      $0.move(to: CGPoint(x: rect.maxX, y: rect.minY))
      $0.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
      $0.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
      $0.closeSubpath()
    }
  }
}

private struct MiniBay: View {
  private static let bar: CGFloat = 16

  var body: some View {
    VStack(alignment: .leading, spacing: Space.xs + 2) {
      RoundedRectangle(cornerRadius: Radius.control / 2, style: .continuous).fill(BayColor.fill).frame(height: 34)
      words(1)
      words(0.8)
      words(0.55)
      Spacer(minLength: 0)
      HStack(spacing: Space.xs) {
        round
        Capsule().fill(BayColor.surface).elevation(.floating)
          .overlay(Capsule().fill(BayColor.muted).frame(width: 18, height: 3))
        round
      }
      .frame(height: Self.bar)
    }
    .padding(Space.sm)
    .background(BayColor.background)
  }

  private var round: some View {
    Circle().fill(BayColor.surface).elevation(.floating)
      .overlay(Circle().fill(BayColor.foreground).frame(width: 4, height: 4))
      .frame(width: Self.bar)
  }

  private func words(_ share: CGFloat) -> some View {
    Capsule().fill(BayColor.muted.opacity(0.45)).frame(height: 4).scaleEffect(x: share, anchor: .leading)
  }
}
