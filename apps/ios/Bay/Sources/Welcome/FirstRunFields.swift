import BayCore
import BayDesign
import SwiftUI

/// The field's glyph column and its inset: the ways use the same, so glyphs and words stand in one line down.
private enum Field {
  static let glyph: CGFloat = 24
  static let inset: CGFloat = 18
  static let row: CGFloat = 64
  static let width: CGFloat = 362
}

/// The field types a phrase; the phrase lands whole in its way. A tap types the next one at once.
struct TypingField: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    HStack(spacing: Space.md) {
      BayIconView(.search, size: IconSize.control, color: colors.faint)
        .frame(width: Field.glyph)
      HStack(spacing: 1) {
        if run.typed.isEmpty {
          BayText(strings.t("search.placeholder"), variant: .headline, weight: .regular, color: colors.faint)
        } else {
          BayText(run.typed, variant: .headline, weight: .regular, color: colors.ink)
            .transition(.opacity.combined(with: .offset(y: 26)))
        }
        Caret(color: colors.accent)
      }
      .lineLimit(1)
      Spacer(minLength: 0)
      BayIconView(.private, size: IconSize.row, color: colors.ink)
    }
    .padding(.horizontal, Field.inset)
    .contentShape(Rectangle())
    .onTapGesture(perform: run.tapField)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: strings.t("search.placeholder")))
    .accessibilityAddTraits(.isButton)
    .accessibilityIdentifier("welcome-demo-field")
  }
}

private struct Caret: View {
  let color: Color
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    TimelineView(.periodic(from: .now, by: 0.53)) { context in
      let on = run.reduced || Int(context.date.timeIntervalSinceReferenceDate / 0.53) % 2 == 0
      RoundedRectangle(cornerRadius: 1)
        .fill(color)
        .frame(width: 2, height: 24)
        .opacity(on ? 1 : 0)
    }
  }
}

/// Search, Go to site, Your tabs: one glass card of three rows, each a quiet glyph and its name, with the last phrase
/// it took under the name.
struct FieldWays: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let ways: [(String, BayIcon)] = [
      (strings.t("welcome.way.search"), .search), (strings.t("welcome.way.go"), .link), (strings.t("welcome.way.tabs"), .tabs),
    ]
    VStack(spacing: 0) {
      ForEach(Array(ways.enumerated()), id: \.offset) { i, way in
        if i > 0 {
          Rectangle()
            .fill(colors.hairline)
            .frame(height: 0.5)
            .padding(.leading, Field.inset + Field.glyph + Space.md)
        }
        let landed = run.landed[i]
        HStack(spacing: Space.md) {
          BayIconView(way.1, size: IconSize.row, color: colors.words)
            .frame(width: Field.glyph)
          VStack(alignment: .leading, spacing: 1) {
            if landed.isEmpty {
              BayText(way.0, variant: .headline, weight: .regular, color: colors.ink)
            } else {
              BayText(way.0, variant: .footnote, weight: .semibold, color: colors.faint)
              BayText(landed, variant: .headline, weight: .regular, color: colors.ink)
                .lineLimit(1)
                .id(landed)
                .transition(.asymmetric(insertion: .opacity.combined(with: .offset(y: -22)), removal: .opacity))
            }
          }
          Spacer(minLength: 0)
        }
        .padding(.horizontal, Field.inset)
        .frame(height: Field.row)
        .background(colors.accent.opacity(run.lit == i ? 0.1 : 0))
      }
    }
    .frame(width: Field.width)
    .clipShape(RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))
    .welcomeGlass(RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: ways.map(\.0).joined(separator: ", ")))
  }
}

// MARK: - Private

private let nightInk = Color.white.opacity(0.88)

/// The private page's field: tap the glasses and the page goes night.
struct PrivateField: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let night = run.privateOn
    HStack(spacing: Space.md) {
      BayIconView(.search, size: IconSize.row, color: night ? Color.white.opacity(0.7) : colors.faint)
        .frame(width: Field.glyph)
      BayText(strings.t("search.placeholder"), color: night ? Color.white.opacity(0.5) : colors.faint)
        .lineLimit(1)
      Spacer(minLength: 0)
      Button(action: run.togglePrivate) {
        HStack(spacing: Space.sm) {
          BayText(strings.t("welcome.private.label"), weight: .medium, color: nightInk)
            .fixedSize()
            .frame(width: night ? nil : 0, alignment: .leading)
            .opacity(night ? 1 : 0)
            .clipped()
          BayIconView(.private, size: IconSize.control, color: night ? .white : colors.ink)
        }
        .frame(minWidth: 44, minHeight: 44)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityLabel(Text(verbatim: strings.t(night ? "welcome.private.off" : "welcome.private.onLabel")))
      .accessibilityIdentifier("welcome-glasses")
    }
    .padding(.leading, Field.inset)
    .padding(.trailing, 10)
  }
}

/// Around it: "tap the glasses" in the pen, and once they're on, what private means, in chips.
struct PrivateAround: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let night = run.privateOn
    let width = CGFloat(run.content.stageWidth)
    let chips = [
      [strings.t("welcome.private.chip.device"), strings.t("welcome.private.chip.closed")],
      [strings.t("welcome.private.chip.history"), strings.t("welcome.private.chip.blocked")],
    ]
    ZStack(alignment: .topLeading) {
      VStack(spacing: 10) {
        BayIconView(.private, size: 46, color: nightInk)
        BayText(strings.t("welcome.private.on"), variant: .headline, weight: .medium, color: nightInk)
      }
      .frame(width: width)
      .offset(y: 48)
      .opacity(night ? 1 : 0)
      .animation(run.motion(.easeOut(duration: 0.35).delay(night ? 0.1 : 0)), value: night)
      VStack(spacing: 10) {
        ForEach(Array(chips.enumerated()), id: \.offset) { r, row in
          HStack(spacing: Space.sm) {
            ForEach(Array(row.enumerated()), id: \.offset) { c, chip in
              BayText(chip, variant: .subhead, weight: .semibold, color: .white)
                .padding(.horizontal, 14)
                .frame(height: 34)
                .background(Color.white.opacity(0.12), in: Capsule())
                .overlay(Capsule().strokeBorder(Color.white.opacity(0.22), lineWidth: 0.6))
                .scaleEffect(night ? 1 : 0.7)
                .opacity(night ? 1 : 0)
                .animation(
                  run.spring(run.content.motion.chips).delay(night ? 0.12 + Double(r * 2 + c) * 0.07 : 0), value: night)
            }
          }
        }
      }
      .frame(width: width)
      .offset(y: 238)
      ZStack(alignment: .topLeading) {
        Text(verbatim: strings.t("welcome.private.pen"))
          .font(PenFont.hand(26))
          .foregroundColor(colors.accent)
        PenArrow()
          .stroke(colors.accent, style: StrokeStyle(lineWidth: 2.4, lineCap: .round, lineJoin: .round))
          .frame(width: 40, height: 46)
          .offset(x: 120, y: 22)
      }
      .offset(x: 206, y: 92)
      .opacity(night ? 0 : 1)
      .animation(run.motion(.easeOut(duration: 0.3)), value: night)
    }
    .frame(width: width, height: CGFloat(run.content.stageHeight), alignment: .topLeading)
    .allowsHitTesting(false)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: night ? ([strings.t("welcome.private.on")] + chips.flatMap { $0 }).joined(separator: ", ") : ""))
    .accessibilityHidden(!night)
  }

  private struct PenArrow: Shape {
    func path(in rect: CGRect) -> Path {
      var path = Path()
      path.move(to: CGPoint(x: 8, y: 2))
      path.addCurve(to: CGPoint(x: 26, y: 36), control1: CGPoint(x: 18, y: 10), control2: CGPoint(x: 24, y: 20))
      path.move(to: CGPoint(x: 18, y: 30))
      path.addLine(to: CGPoint(x: 26, y: 37))
      path.addLine(to: CGPoint(x: 31, y: 28))
      return path
    }
  }
}

/// The last page: the glass is the search field, where the real one opens.
struct EndField: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings

  var body: some View {
    HStack(spacing: 10) {
      BayIconView(.search, size: IconSize.small, color: colors.faint)
      BayText(strings.t("search.placeholder"), variant: .callout, color: colors.faint).lineLimit(1)
      Spacer(minLength: 0)
      BayIconView(.private, size: IconSize.small, color: colors.ink)
    }
    .padding(.leading, 14)
    .padding(.trailing, 12)
    .accessibilityHidden(true)
  }
}
