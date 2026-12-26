import BayCore
import BayDesign
import SwiftUI

/// A wallpaper of the user's own: the start page as it will look, beside the wheel its colour comes from, over its grain.
struct WallpaperTuning: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  // Under the finger only the preview changes. The store hears where it ended.
  @State private var picking: WallpaperColor?
  @State private var graining: Double?

  /// The grain each wallpaper comes with, which the slider holds on to when it passes.
  private static let ownGrain = 50.0

  var body: some View {
    let shown = picking == nil ? app.preferences.wallpaper : .color
    let color = picking ?? app.preferences.wallpaperColor
    let grain = graining ?? Double(app.preferences.wallpaperGrain)
    let shape = RoundedRectangle(cornerRadius: Radius.tile, style: .continuous)
    // Plain and the user's photo are drawn without grain.
    let grained = shown != .plain && shown != .photo
    VStack(spacing: Space.md) {
      HStack(spacing: Space.lg) {
        WallpaperView(id: shown, color: color, grain: Int64(grain)).ignoresSafeArea(edges: [])
          .frame(width: 112, height: 180)
          .clipShape(shape)
          .overlay(shape.stroke(BayColor.foreground.opacity(0.1), lineWidth: 1))
        ColorWheel(color: color, picked: { picking = $0 }, done: choose)
          .accessibilityLabel(Text(verbatim: strings.t("settings.wallpaper.wheel")))
          .accessibilityIdentifier("settings-wallpaper-wheel")
      }
      VStack(spacing: 0) {
        HStack {
          BayText(strings.t("settings.wallpaper.grain"), variant: .callout)
          Spacer()
          BayText(strings.percent(Int(grain)), variant: .callout, tone: .muted)
        }
        .accessibilityElement(children: .combine)
        Slider(
          value: Binding(get: { grain }, set: { graining = abs($0 - Self.ownGrain) <= 2 ? Self.ownGrain : $0.rounded() }),
          in: 0...100,
          onEditingChanged: { editing in if !editing { keepGrain() } }
        )
        .tint(BayColor.accentFill)
        .frame(minHeight: 44)
        .accessibilityLabel(Text(verbatim: strings.t("settings.wallpaper.grain")))
        .accessibilityIdentifier("settings-wallpaper-grain")
      }
      .disabled(!grained)
      .opacity(grained ? 1 : 0.4)
    }
    .padding(Space.lg)
    .background(BayColor.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
  }

  private func choose(_ color: WallpaperColor) {
    picking = nil
    app.dispatch(.wallpaperColor(hue: color.hue, saturation: color.saturation))
    app.telemetry.browserAction(action: .wallpaperColor, nowMs: AppModel.now())
  }

  private func keepGrain() {
    guard let level = graining.map({ Int64($0) }) else { return }
    graining = nil
    guard level != app.preferences.wallpaperGrain else { return }
    app.dispatch(.wallpaperGrain(level: level))
    app.telemetry.browserAction(action: .wallpaperGrain, nowMs: AppModel.now())
  }
}

/// Every hue around the rim, paling to white in the middle.
private struct ColorWheel: View {
  let color: WallpaperColor
  let picked: (WallpaperColor) -> Void
  let done: (WallpaperColor) -> Void

  private static let knob: CGFloat = 26
  /// The hues around the wheel, clockwise from the right, back to where they began.
  private static let hues = stride(from: 0.0, through: 360, by: 30).map { Color(hue: $0 / 360, saturation: 1, brightness: 1) }

  var body: some View {
    GeometryReader { box in
      let side = min(box.size.width, box.size.height)
      let reach = (side - Self.knob) / 2
      let turn = color.hue * .pi / 180
      ZStack {
        Circle().fill(AngularGradient(colors: Self.hues, center: .center))
        Circle().fill(RadialGradient(colors: [Paint.knob, Paint.knob.opacity(0)], center: .center, startRadius: 0, endRadius: side / 2))
        Circle().strokeBorder(BayColor.foreground.opacity(0.1), lineWidth: 1)
        Circle().fill(Color(hue: color.hue / 360, saturation: color.saturation, brightness: 1))
          .overlay(Circle().strokeBorder(Paint.knob, lineWidth: 3))
          .overlay(Circle().stroke(Paint.knobShade, lineWidth: 1))
          .frame(width: Self.knob, height: Self.knob)
          .offset(x: cos(turn) * color.saturation * reach, y: sin(turn) * color.saturation * reach)
      }
      .frame(width: side, height: side)
      .contentShape(Circle())
      .gesture(
        DragGesture(minimumDistance: 0)
          .onChanged { picked(at($0.location, side: side, reach: reach)) }
          .onEnded { done(at($0.location, side: side, reach: reach)) }
      )
    }
    .aspectRatio(1, contentMode: .fit)
    .accessibilityElement()
    .accessibilityAdjustableAction { step in
      done(WallpaperColor(hue: (color.hue + (step == .increment ? 15 : 345)).truncatingRemainder(dividingBy: 360), saturation: color.saturation))
    }
  }

  private func at(_ point: CGPoint, side: CGFloat, reach: CGFloat) -> WallpaperColor {
    let dx = point.x - side / 2
    let dy = point.y - side / 2
    let hue = (atan2(dy, dx) * 180 / .pi + 360).truncatingRemainder(dividingBy: 360)
    return WallpaperColor(hue: hue, saturation: min(1, hypot(dx, dy) / reach))
  }
}
