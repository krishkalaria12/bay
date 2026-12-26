import BayCore
import BayDesign
import LocalAuthentication
import SwiftUI

/// The welcome over the browser, until it's done.
struct FirstRunView: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var run: FirstRun
  @Environment(\.colorScheme) private var scheme
  /// The bottom block's height (words, the setting, the button): the stage above it scales down when they'd meet.
  @State private var bottom: CGFloat = 300

  var body: some View {
    let night = run.step == .private && run.privateOn
    // Night reads like dark mode: light ink on the dark ground.
    let colors = FirstRunColors.of(night ? .dark : scheme)
    ZStack {
      FirstRunGround(colors: colors, night: night)
        .opacity(run.step == .end ? 0 : 1)
        .animation(run.motion(.easeOut(duration: 0.45)), value: run.step == .end)
        .ignoresSafeArea()
      GeometryReader { proxy in
        let width = min(proxy.size.width, FirstRunLayout.column)
        screen(CGSize(width: width, height: max(1, proxy.size.height)), colors: colors)
          .frame(width: width, height: proxy.size.height)
          .frame(maxWidth: .infinity)
      }
    }
    .environment(\.colorScheme, night ? .dark : scheme)
    .environmentObject(run)
    .opacity(run.leaving ? 0 : 1)
    .onAppear { FirstRunTilt.shared.start() }
    .onDisappear { FirstRunTilt.shared.stop() }
    .accessibilityElement(children: .contain)
    .accessibilityAddTraits(.isModal)
    .accessibilityIdentifier("welcome")
  }

  private func screen(_ size: CGSize, colors: FirstRunColors) -> some View {
    let stageWidth = CGFloat(run.content.stageWidth)
    let available = size.height - bottom - FirstRunLayout.stageTop - FirstRunLayout.stageGap
    let needs = CGFloat(stageNeeds(step: run.step))
    let k = max(0.45, min(size.width / stageWidth, FirstRunLayout.maxScale, available / needs))
    // The drawing a little above the middle of the room it has.
    let air = max(0, (available - needs * k) * 0.4)
    return ZStack(alignment: .top) {
      FirstRunStage(colors: colors)
        .frame(width: stageWidth, height: CGFloat(run.content.stageHeight), alignment: .topLeading)
        .scaleEffect(k, anchor: .topLeading)
        .frame(width: stageWidth * k, height: CGFloat(run.content.stageHeight) * k, alignment: .topLeading)
        .padding(.top, FirstRunLayout.stageTop + air)
        .animation(run.morph, value: k)
        .animation(run.morph, value: air)
      VStack(spacing: 0) {
        FirstRunBar(colors: colors)
        Spacer(minLength: 0)
        FirstRunBottom(colors: colors, maxWords: max(120, size.height * 0.42))
          .background(
            GeometryReader { inner in
              Color.clear.preference(key: BottomHeight.self, value: inner.size.height)
            })
      }
      .frame(width: size.width, height: size.height)
    }
    .onPreferenceChange(BottomHeight.self) { bottom = $0 }
  }
}

private struct BottomHeight: PreferenceKey {
  static let defaultValue: CGFloat = 300
  static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

/// The page's numbers: the bar, the stage's top under it and its air above the words, the widest column (an iPad)
/// and the drawing's largest scale.
private enum FirstRunLayout {
  static let barHeight: CGFloat = 48
  static let stageTop: CGFloat = 48
  static let stageGap: CGFloat = 16
  static let column: CGFloat = 440
  static let maxScale: CGFloat = 1.1
}

/// The first run's colours: Bay's paper and ink, with the icon's evening in it. Yab draws its ground in the system's
/// blue; Bay's comes from its icon instead: the setting sun's coral glowing at the top by day, dusk's violet by night.
struct FirstRunColors {
  let ground: Color
  let groundTop: Color
  let glow: Color
  let dot: Color
  /// Titles and anything read first.
  let ink: Color
  /// The words under a title: opaque, so they keep their contrast over the glow.
  let words: Color
  /// Placeholders, the dots not on screen, hairlines.
  let faint: Color
  /// The caret, a way's light, the pen.
  let accent: Color
  let button: Color
  let buttonText: Color
  /// Tiles drifting behind the name, and the tabs behind the one in front.
  let tile: Color
  let hairline: Color

  static func of(_ scheme: ColorScheme) -> FirstRunColors { scheme == .dark ? dark : light }

  static let light = FirstRunColors(
    ground: Color(hex: 0xF4F0E8), groundTop: Color(hex: 0xF7E6DC), glow: Color(hex: 0xE8613C), dot: Color(hex: 0x1C1B19).opacity(0.06),
    ink: Color(hex: 0x1C1B19), words: Color(hex: 0x4A4741), faint: Color(hex: 0x1C1B19).opacity(0.32), accent: Color(hex: 0xE8613C),
    button: Color(hex: 0x1C1B19), buttonText: Color(hex: 0xF4F0E8), tile: .white, hairline: Color(hex: 0x1C1B19).opacity(0.1))

  static let dark = FirstRunColors(
    ground: Color(hex: 0x121216), groundTop: Color(hex: 0x1C1A2A), glow: Color(hex: 0x6A5A9A), dot: Color(hex: 0xF3F2EF).opacity(0.045),
    ink: Color(hex: 0xF3F2EF), words: Color(hex: 0xD1CDC6), faint: Color(hex: 0xF3F2EF).opacity(0.32), accent: Color(hex: 0xF0784F),
    button: Color(hex: 0xF3F2EF), buttonText: Color(hex: 0x121216), tile: Color.white.opacity(0.12), hairline: Color(hex: 0xF3F2EF).opacity(0.1))

  /// Private's night: the ground once the glasses are on.
  static let night = Color(hex: 0x060608)
  /// The green of a link's app.
  static let green = Color(hex: 0x34C759)
}

extension Color {
  init(hex: UInt32) {
    self.init(red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
  }

  /// `#RRGGBB`, as the core writes the links' colours.
  init(hexString: String) {
    self.init(hex: UInt32(hexString.dropFirst(), radix: 16) ?? 0)
  }
}

/// The ground: Bay's paper under the icon's glow, its dots barely there; Bay's night in dark mode; night once private.
private struct FirstRunGround: View {
  let colors: FirstRunColors
  let night: Bool
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    ZStack {
      LinearGradient(
        stops: [.init(color: colors.groundTop, location: 0), .init(color: colors.ground, location: 0.42), .init(color: colors.ground, location: 1)],
        startPoint: .top, endPoint: .bottom)
      RadialGradient(colors: [colors.glow.opacity(0.26), colors.glow.opacity(0)], center: UnitPoint(x: 0.5, y: -0.08), startRadius: 0, endRadius: 520)
      Canvas { context, size in
        var dots = Path()
        for x in stride(from: 9.0, to: size.width, by: 18) {
          for y in stride(from: 9.0, to: size.height, by: 18) {
            dots.addEllipse(in: CGRect(x: x - 1, y: y - 1, width: 2, height: 2))
          }
        }
        context.fill(dots, with: .color(colors.dot))
      }
      .padding(-12)
      .parallax(-4)
      FirstRunColors.night
        .opacity(night ? 1 : 0)
        .animation(run.motion(.easeInOut(duration: 0.45)), value: night)
    }
    .accessibilityHidden(true)
  }
}

// MARK: - Glass

/// How a glass object reads: `clear` lets what's behind show (the field, the desktop link), `solid` hides it (a tab
/// card in front of others, the last page's field) and `night` is the private page with the glasses on.
enum WelcomeGlassTone {
  case clear, solid, night
}

/// Liquid Glass on iOS 26; before it, a thin material with the tone's tint and a hairline.
private struct WelcomeGlass<S: Shape>: ViewModifier {
  let shape: S
  let tone: WelcomeGlassTone
  @Environment(\.colorScheme) private var scheme

  func body(content: Content) -> some View {
    if #available(iOS 26, *) {
      content.glassEffect(.regular.tint(tint), in: shape)
    } else {
      content
        .background(
          ZStack {
            shape.fill(.ultraThinMaterial)
            shape.fill(tint)
            shape.stroke(Color.primary.opacity(0.08), lineWidth: 0.5)
          })
    }
  }

  private var tint: Color {
    switch tone {
    case .clear: return Color.white.opacity(scheme == .dark ? 0.08 : 0.2)
    case .solid: return scheme == .dark ? Color(red: 0.16, green: 0.16, blue: 0.18).opacity(0.95) : Color.white.opacity(0.94)
    case .night: return Color(red: 0.1, green: 0.1, blue: 0.12).opacity(0.9)
    }
  }
}

extension View {
  func welcomeGlass<S: Shape>(_ shape: S, tone: WelcomeGlassTone = .clear) -> some View {
    modifier(WelcomeGlass(shape: shape, tone: tone))
  }
}

/// 0.96 under the finger.
struct Pressed: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .scaleEffect(configuration.isPressed ? 0.96 : 1)
      .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
  }
}

// MARK: - The frame: ‹, the dots, Skip

private struct FirstRunBar: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let back = welcomeBack(step: run.step) != nil
    let skip = run.step != .end
    HStack {
      Button(action: run.back) {
        BayIconView(.back, size: IconSize.small, color: colors.ink)
          .frame(width: 44, height: 44)
          .welcomeGlass(Circle())
      }
      .buttonStyle(Pressed())
      .opacity(back ? 1 : 0)
      .allowsHitTesting(back)
      .accessibilityLabel(Text(verbatim: strings.t("welcome.back")))
      .accessibilityIdentifier("welcome-back")
      .accessibilityHidden(!back)
      Spacer(minLength: 0)
      Button(action: run.skip) {
        BayText(strings.t("welcome.skip"), weight: .medium, color: colors.ink)
          .padding(.horizontal, Space.lg)
          .frame(minHeight: 44)
          .welcomeGlass(Capsule())
      }
      .buttonStyle(Pressed())
      .opacity(skip ? 1 : 0)
      .allowsHitTesting(skip)
      .accessibilityIdentifier("welcome-skip")
      .accessibilityHidden(!skip)
    }
    .overlay {
      HStack(spacing: 6) {
        ForEach(0..<run.pages, id: \.self) { i in
          Capsule()
            .fill(i == run.page ? colors.ink : colors.faint)
            .frame(width: i == run.page ? 22 : 7, height: 7)
        }
      }
      .animation(run.spring(run.content.motion.dots), value: run.page)
      .opacity(run.step == .end ? 0 : 1)
      .accessibilityHidden(true)
    }
    .padding(.horizontal, Space.lg)
    .padding(.top, Space.xs)
    .frame(height: FirstRunLayout.barHeight)
    .animation(run.motion(.easeOut(duration: 0.25)), value: back)
  }
}

// MARK: - The words, the setting, the button

private struct FirstRunBottom: View {
  let colors: FirstRunColors
  let maxWords: CGFloat
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun
  /// The words' own height, measured off screen.
  @State private var wordsHeight: CGFloat = 0

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Group {
        // As tall as the words; only text too large for the room scrolls.
        if wordsHeight > maxWords {
          ScrollView(showsIndicators: false) { words }.frame(height: maxWords)
        } else {
          words
        }
      }
      .background(
        words.hidden().accessibilityHidden(true)
          .background(GeometryReader { proxy in Color.clear.preference(key: WordsHeight.self, value: proxy.size.height) }))
      .onPreferenceChange(WordsHeight.self) { wordsHeight = $0 }
      .id(run.step)
      .transition(
        .asymmetric(
          insertion: .opacity.combined(with: .offset(y: 8)).animation(run.motion(.easeOut(duration: 0.3).delay(0.08))),
          removal: .opacity.animation(run.motion(.easeOut(duration: 0.14)))))
      SettingRow(colors: colors)
        .padding(.top, 22)
      CallButton(colors: colors)
        .padding(.top, Space.lg)
    }
    .padding(.horizontal, Space.section)
    .padding(.bottom, 6)
    .opacity(run.step == .end ? 0 : 1)
    .animation(run.motion(.easeOut(duration: 0.2)), value: run.step == .end)
  }

  @ViewBuilder private var words: some View {
    if let keys = Self.keys(run.step) {
      VStack(alignment: .leading, spacing: 10) {
        BayText(strings.t(keys.title), variant: .display, weight: .bold, color: colors.ink)
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityAddTraits(.isHeader)
          .accessibilityIdentifier("welcome-title")
        BayText(strings.t(keys.words), color: colors.words)
          .lineSpacing(3)
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityIdentifier("welcome-words")
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.horizontal, 6)
      .fixedSize(horizontal: false, vertical: true)
    }
  }

  private static func keys(_ step: WelcomeStep) -> (title: String, words: String)? {
    switch step {
    case .welcome: return ("welcome.title.welcome", "welcome.words.welcome")
    case .desktop: return ("welcome.title.desktop", "welcome.words.desktop")
    case .field: return ("welcome.title.field", "welcome.words.field")
    case .private: return ("welcome.title.private", "welcome.words.private")
    case .links: return ("welcome.title.links", "welcome.words.links")
    case .end: return nil
    }
  }
}

private struct WordsHeight: PreferenceKey {
  static let defaultValue: CGFloat = 0
  static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// The page's one setting, on glass: the field page's keyboard, the private page's lock.
private struct SettingRow: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    Group {
      if run.step == .field || run.step == .private {
        let keyboard = run.step == .field
        let on = keyboard ? app.preferences.openSearchOnLaunch : app.preferences.lockPrivateTabs
        let label = strings.t(keyboard ? "settings.searchOnLaunch" : "settings.lockPrivate")
        let detail = strings.t(keyboard ? "settings.searchOnLaunch.detail" : "settings.lockPrivate.detail")
        Toggle(isOn: Binding(get: { on }, set: { _ in change(keyboard: keyboard, on: on) })) {
          VStack(alignment: .leading, spacing: Space.xxs) {
            BayText(label, weight: .medium, color: colors.ink)
            BayText(detail, variant: .footnote, color: colors.words)
          }
          .fixedSize(horizontal: false, vertical: true)
        }
        .tint(BayColor.accent)
        .padding(.leading, Space.section)
        .padding(.trailing, Space.lg)
        .padding(.vertical, 10)
        .frame(minHeight: 64)
        .welcomeGlass(RoundedRectangle(cornerRadius: 30, style: .continuous))
        .accessibilityHint(Text(verbatim: detail))
        .accessibilityIdentifier(keyboard ? "welcome-keyboard" : "welcome-lock")
      }
    }
    .id(run.step)
    .transition(
      .asymmetric(
        insertion: .opacity.animation(run.motion(.easeOut(duration: 0.24).delay(0.1))),
        removal: .opacity.animation(run.motion(.easeOut(duration: 0.12)))))
  }

  private func change(keyboard: Bool, on: Bool) {
    Haptics.selection()
    if keyboard {
      app.dispatch(.preferences(update: .openSearchOnLaunch(!on)))
      return
    }
    guard !on else {
      app.dispatch(.lockPrivateTabs(enabled: false))
      return
    }
    // Turning the lock on proves Face ID, Touch ID or the passcode works before relying on it.
    let context = LAContext()
    var problem: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem) else { return }
    let prompt = strings.t("lock.prompt")
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: prompt) { success, _ in
      guard success else { return }
      Task { @MainActor in app.dispatch(.lockPrivateTabs(enabled: true)) }
    }
  }
}

/// The page's one button, in ink.
private struct CallButton: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let (key, id) = what
    let label = strings.t(key)
    Button(action: run.forward) {
      BayText(label, variant: .headline, color: colors.buttonText)
        .frame(maxWidth: .infinity, minHeight: 56)
        .background(colors.button, in: Capsule(style: .continuous))
        .shadow(color: .black.opacity(0.18), radius: 11, y: 8)
        .contentShape(Capsule(style: .continuous))
    }
    .buttonStyle(Pressed())
    .disabled(run.step == .end)
    .animation(run.motion(.easeOut(duration: 0.2)), value: label)
    .accessibilityIdentifier(id)
  }

  private var what: (String, String) {
    switch run.step {
    case .welcome: return ("welcome.start", "welcome-start")
    case .links: return ("welcome.makeDefault", "welcome-make-default")
    default: return ("welcome.continue", "welcome-next")
    }
  }
}

// MARK: - The stage: the drawing above the words
