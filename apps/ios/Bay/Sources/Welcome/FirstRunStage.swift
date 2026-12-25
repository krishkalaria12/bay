import BayCore
import BayDesign
import SwiftUI

/// The drawing, 402 wide in its own units, its top under ‹ and Skip: the glass object and whatever the page has around
/// it. The screen scales it to fit between the bar and the words.
struct FirstRunStage: View {
  let colors: FirstRunColors
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let step = run.step
    let rect = hero(step: step)
    ZStack(alignment: .topLeading) {
      if step == .welcome {
        DriftRows(colors: colors)
          .offset(y: 48)
          .parallax(-12)
          .transition(.opacity.animation(run.motion(.easeOut(duration: 0.3))))
          .accessibilityHidden(true)
        GlassName(colors: colors)
          .parallax(5)
          .transition(
            .asymmetric(
              insertion: .opacity.animation(run.motion(.easeOut(duration: 0.4))),
              removal: .modifier(active: Melt(from: run.content.letters, into: hero(step: .desktop)), identity: Melt(from: run.content.letters, into: nil))))
      }
      if step == .desktop {
        DesktopPicture()
          .offset(x: 31, y: 90)
          .parallax(-7)
          .transition(.opacity.combined(with: .offset(y: 14)).animation(run.motion(.easeOut(duration: 0.4))))
      }
      if step == .field {
        FieldWays(colors: colors)
          .offset(x: 20, y: 160)
          .parallax(3)
          .transition(.opacity.combined(with: .offset(y: 14)).animation(run.motion(.easeOut(duration: 0.34).delay(0.12))))
      }
      if step == .private {
        PrivateAround(colors: colors)
          .parallax(-6)
          .transition(.opacity.animation(run.motion(.easeOut(duration: 0.3))))
      }
      if step == .links {
        LinksBehind(colors: colors)
          .parallax(-8)
          .transition(.opacity.animation(run.motion(.easeOut(duration: 0.3))))
      }
      HeroGlass(colors: colors, rect: rect)
      if step == .links, let coming = run.linkComing {
        LinkPill(colors: colors, link: run.content.links[coming], landing: run.linkLanding, card: rect)
          .parallax(10)
          .transition(.opacity.combined(with: .offset(y: -16)))
      }
    }
    .frame(width: CGFloat(run.content.stageWidth), height: CGFloat(run.content.stageHeight), alignment: .topLeading)
  }
}

extension StageRect {
  var cgRect: CGRect { CGRect(x: x, y: y, width: width, height: height) }
}

/// The one glass object, in this page's shape, with this page's thing in it.
private struct HeroGlass: View {
  let colors: FirstRunColors
  let rect: StageRect
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    let step = run.step
    let shape = RoundedRectangle(cornerRadius: CGFloat(rect.radius), style: .continuous)
    let tone: WelcomeGlassTone = step == .private && run.privateOn ? .night : step == .links || step == .end ? .solid : .clear
    content(step)
      .frame(width: CGFloat(rect.width), height: CGFloat(rect.height))
      .clipShape(shape)
      .welcomeGlass(shape, tone: tone)
      .offset(x: CGFloat(rect.x), y: CGFloat(rect.y))
      .parallax(6)
      // Only the fade waits for the letters to start squeezing; the shape itself moves on the page's spring.
      .opacity(step == .welcome ? 0 : 1)
      .animation(run.motion(step == .welcome ? .easeOut(duration: 0.2) : .easeOut(duration: 0.3).delay(0.12)), value: step == .welcome)
      .allowsHitTesting(step != .welcome)
  }

  @ViewBuilder private func content(_ step: WelcomeStep) -> some View {
    ZStack {
      switch step {
      case .welcome: Color.clear
      case .desktop: DesktopLink(colors: colors)
      case .field: TypingField(colors: colors)
      case .private: PrivateField(colors: colors)
      case .links: WelcomeTab(link: run.content.links[run.linkShown], height: CGFloat(rect.height))
      case .end: EndField(colors: colors)
      }
    }
    .id(step == .links ? "links.\(run.linkShown)" : "\(step)")
    .transition(.opacity.animation(run.motion(.easeOut(duration: 0.28))))
  }
}

// MARK: - The welcome: the name in glass

/// Sites drifting by in three rows, the middle one the other way; through the glass letters they show bent.
private struct DriftRows: View {
  let colors: FirstRunColors
  @EnvironmentObject private var run: FirstRun

  var body: some View {
    TimelineView(.animation(minimumInterval: nil, paused: run.reduced)) { context in
      let t = context.date.timeIntervalSinceReferenceDate
      ZStack(alignment: .topLeading) {
        row(0, t: t, period: 26, reverse: false).offset(y: 10)
        row(4, t: t, period: 31, reverse: true).offset(y: 108)
        row(8, t: t, period: 22, reverse: false).offset(y: 206)
      }
    }
    .frame(width: CGFloat(run.content.stageWidth), height: 300, alignment: .topLeading)
    .clipped()
    .mask(
      LinearGradient(
        stops: [
          .init(color: .clear, location: 0), .init(color: .black, location: 0.14), .init(color: .black, location: 0.86),
          .init(color: .clear, location: 1),
        ], startPoint: .leading, endPoint: .trailing)
    )
    .opacity(0.6)
  }

  private func row(_ first: Int, t: Double, period: Double, reverse: Bool) -> some View {
    let sites = run.content.driftSites
    let span = CGFloat(9) * (76 + 18)
    var p = CGFloat((t / period).truncatingRemainder(dividingBy: 1))
    if run.reduced { p = 0.18 }
    if reverse { p = 1 - p }
    return HStack(spacing: 18) {
      ForEach(0..<18, id: \.self) { k in
        WelcomeSiteIcon(host: sites[(first + k % 9) % sites.count], size: 40)
          .frame(width: 76, height: 76)
          .background(colors.tile, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
          .shadow(color: Color(hex: 0x141C36).opacity(0.1), radius: 9, y: 6)
      }
    }
    .fixedSize()
    .offset(x: -p * span)
  }
}

/// A site's own icon, shipped with Bay: a fresh install has been nowhere yet, so there's no saved one.
struct WelcomeSiteIcon: View {
  let host: String
  let size: CGFloat

  var body: some View {
    if let image = UIImage(named: "WelcomeSites/\(host)") {
      Image(uiImage: image)
        .resizable()
        .interpolation(.high)
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: size * 0.22, style: .continuous))
    } else {
      Color.clear.frame(width: size, height: size)
    }
  }
}

/// The name in Liquid Glass: the letters refract the sites drifting under them. A finger on them: jelly.
private struct GlassName: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var run: FirstRun
  @State private var squish = CGSize(width: 1, height: 1)

  var body: some View {
    let r = run.content.letters.cgRect
    let shape = NameShape(text: strings.t("welcome.name.text"))
    ZStack(alignment: .topLeading) {
      shape
        .fill(Color(hex: 0x141C36).opacity(0.16))
        .frame(width: r.width, height: r.height)
        .blur(radius: 10)
        .offset(x: r.minX, y: r.minY + 10)
      Color.clear
        .frame(width: r.width, height: r.height)
        .welcomeGlass(shape)
        .contentShape(shape)
        .onTapGesture(perform: run.poke)
        .scaleEffect(x: squish.width, y: squish.height, anchor: .bottom)
        .offset(x: r.minX, y: r.minY)
        .accessibilityElement()
        .accessibilityLabel(Text(verbatim: strings.t("welcome.name")))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("welcome-name")
    }
    .frame(width: CGFloat(run.content.stageWidth), height: CGFloat(run.content.stageHeight), alignment: .topLeading)
    .onChange(of: run.pokes) { _ in jelly() }
  }

  /// The prototype's jelly: wider and lower, then back past rest, settling.
  private func jelly() {
    guard !run.reduced else { return }
    let frames: [(CGFloat, CGFloat, Double)] = [(1.1, 0.86, 0.1), (0.93, 1.08, 0.13), (1.04, 0.97, 0.13), (0.985, 1.015, 0.12), (1, 1, 0.22)]
    var at = 0.0
    for (x, y, duration) in frames {
      DispatchQueue.main.asyncAfter(deadline: .now() + at) {
        withAnimation(.easeInOut(duration: duration)) { squish = CGSize(width: x, height: y) }
      }
      at += duration
    }
  }
}

/// Get Started: the letters squeeze into the next page's glass and blur away while that glass grows out of them.
private struct Melt: ViewModifier {
  let from: StageRect
  let into: StageRect?

  func body(content: Content) -> some View {
    let a = from.cgRect
    let b = into?.cgRect ?? a
    content
      .scaleEffect(x: b.width / a.width, y: b.height / a.height, anchor: UnitPoint(x: a.midX / 402, y: a.midY / 560))
      .offset(x: b.midX - a.midX, y: b.midY - a.midY)
      .blur(radius: into == nil ? 0 : 8)
      .opacity(into == nil ? 1 : 0)
  }
}

/// The name as a shape: the system font's heaviest letters, kerned tight, fitted to the rect.
private struct NameShape: Shape {
  let text: String

  func path(in rect: CGRect) -> Path {
    let glyphs = Self.glyphs(text)
    let unit = glyphs.boundingBoxOfPath
    guard unit.width > 0, unit.height > 0 else { return Path() }
    let k = min(rect.width / unit.width, rect.height / unit.height)
    let x = rect.midX - unit.midX * k
    let y = rect.midY - unit.midY * k
    return Path(glyphs).applying(CGAffineTransform(a: k, b: 0, c: 0, d: k, tx: x, ty: y))
  }

  // SAFETY: shapes are drawn on the main thread only, so the cache is never touched from two at once.
  nonisolated(unsafe) private static var cache: [String: CGPath] = [:]

  private static func glyphs(_ text: String) -> CGPath {
    do {
      if let path = cache[text] { return path }
      let font = UIFont.systemFont(ofSize: 182, weight: .heavy)
      let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: font, .kern: -7]))
      let path = CGMutablePath()
      for run in (CTLineGetGlyphRuns(line) as? [CTRun]) ?? [] {
        let count = CTRunGetGlyphCount(run)
        guard count > 0 else { continue }
        let attributes = CTRunGetAttributes(run) as NSDictionary
        // SAFETY: CoreText always puts the run's CTFont under this key.
        let runFont = attributes[kCTFontAttributeName as String].map { $0 as! CTFont } ?? (font as CTFont)
        var ids = [CGGlyph](repeating: 0, count: count)
        var points = [CGPoint](repeating: .zero, count: count)
        CTRunGetGlyphs(run, CFRange(location: 0, length: count), &ids)
        CTRunGetPositions(run, CFRange(location: 0, length: count), &points)
        for i in 0..<count {
          guard let glyph = CTFontCreatePathForGlyph(runFont, ids[i], nil) else { continue }
          // CoreText draws up from the baseline: flip it for the screen.
          path.addPath(glyph, transform: CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: points[i].x, ty: -points[i].y))
        }
      }
      cache[text] = path
      return path
    }
  }
}

// MARK: - The desktop

/// Bay's site, where the desktop app is.
private let baySite = "https://baybrowser.in"

/// Bay on a Mac, as its site shows it.
private struct DesktopPicture: View {
  @EnvironmentObject private var strings: Strings

  var body: some View {
    Image("WelcomeMac")
      .resizable()
      .interpolation(.high)
      .scaledToFill()
      .frame(width: 340, height: 202)
      .clipShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
      .shadow(color: Color(hex: 0x141C36).opacity(0.18), radius: 13, y: 18)
      .accessibilityLabel(Text(verbatim: strings.t("welcome.desktop.picture")))
  }
}

/// Under the picture: one capsule, Bay for Mac, its address and Copy.
private struct DesktopLink: View {
  let colors: FirstRunColors
  @EnvironmentObject private var strings: Strings

  var body: some View {
    HStack(spacing: Space.md) {
      Image(decorative: "bay-mark")
        .resizable()
        .frame(width: 40, height: 40)
        .clipShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 1) {
        BayText(strings.t("welcome.desktop.app"), weight: .semibold, color: colors.ink).lineLimit(1)
        BayText(baySite.replacingOccurrences(of: "https://", with: ""), variant: .subhead, color: colors.words).lineLimit(1)
      }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: strings.t("welcome.desktop.siteLabel")))
      Spacer(minLength: 4)
      CopyButton(text: baySite)
    }
    .padding(.horizontal, 14)
  }
}

/// Copy → Copied, with the clipboard turning into a check; back after two seconds.
private struct CopyButton: View {
  let text: String
  @EnvironmentObject private var strings: Strings
  @State private var copied = false

  var body: some View {
    let label = strings.t(copied ? "welcome.copied" : "welcome.copy")
    Button {
      UIPasteboard.general.string = text
      withAnimation(.easeOut(duration: 0.2)) { copied = true }
      DispatchQueue.main.asyncAfter(deadline: .now() + 2) { withAnimation(.easeOut(duration: 0.2)) { copied = false } }
    } label: {
      HStack(spacing: 6) {
        BayIconView(copied ? .check : .copy, size: IconSize.inline, color: Color(hex: 0x1C1B19))
        BayText(label, variant: .subhead, weight: .semibold, color: Color(hex: 0x1C1B19))
      }
      .padding(.horizontal, 14)
      .frame(minHeight: 36)
      .background(Color.white.opacity(0.9), in: Capsule())
      .shadow(color: .black.opacity(0.08), radius: 2, y: 1)
      .contentShape(Capsule())
    }
    .buttonStyle(Pressed())
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityIdentifier("welcome-copy-link")
  }
}

// MARK: - The field and its three ways
