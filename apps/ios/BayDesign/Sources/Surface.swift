import SwiftUI

/// Marks over photos and custom colours keep the same contrast in either appearance.
public enum Paint {
  public static let onColor = Color.white
  public static let overPicture = Color.black.opacity(0.45)
  public static let progressTrack = Color.black.opacity(0.12)
  public static let cardShadow = Color.black.opacity(0.25)
  public static let knob = Color.white
  public static let knobShade = Color.black.opacity(0.18)
  public static let dim = Color.black

  public static func ground(dark: Bool) -> Color { dark ? .black : .white }
}

extension View {
  /// The shadow under something that floats; none while `shown` is false (a row nobody has picked up).
  public func elevation(_ elevation: Elevation, shown: Bool = true) -> some View {
    shadow(color: .black.opacity(shown ? elevation.opacity : 0), radius: elevation.radius, y: elevation.y)
  }

  /// Puts Bay's floating surface behind the view: Liquid Glass on iOS 26, a thin material before it.
  public func baySurface(radius: CGFloat) -> some View {
    bayGlass(RoundedRectangle(cornerRadius: radius, style: .continuous))
  }

  /// Puts a capsule of glass (iOS 26) or material behind the view.
  public func bayCapsule() -> some View {
    bayGlass(Capsule())
  }

  /// The same surface in any shape, in `tint` where the theme's own colour won't do (Private's bar).
  public func bayGlass<S: InsettableShape>(_ shape: S, tint: Color? = nil) -> some View {
    modifier(GlassModifier(shape: shape, tint: tint))
  }
}

private struct GlassModifier<S: InsettableShape>: ViewModifier {
  let shape: S
  let tint: Color?
  @Environment(\.accessibilityReduceTransparency) private var solid

  /// Liquid Glass takes its light or dark from what's behind it, so over a white page in dark mode it went pale grey
  /// under white icons. Tinted with the theme's surface it keeps the theme on any page, still letting a little of the
  /// page through.
  private static var strength: Double { 0.7 }

  func body(content: Content) -> some View {
    if solid {
      edged(content.background(tint ?? BayColor.surface, in: shape))
    } else if #available(iOS 26, *) {
      content.glassEffect(.regular.tint((tint ?? BayColor.surface).opacity(Self.strength)), in: shape)
    } else {
      edged(content.background((tint ?? .clear).opacity(Self.strength), in: shape).background(.regularMaterial, in: shape))
    }
  }

  private func edged<Content: View>(_ content: Content) -> some View {
    content.overlay(shape.strokeBorder(BayColor.hairline, lineWidth: 0.5).allowsHitTesting(false))
  }
}
