import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// The browser's pages share a UIKit container that shows the active tab or its pair. The views are kept
/// across SwiftUI updates, so a page isn't reloaded when the screen around it changes. A page view is made only once
/// the container is in a window: WebKit restores a saved tab state into a blank page when it is set off screen.
struct PagesHost: UIViewRepresentable {
  @ObservedObject var browser: BrowserModel
  /// False under the tab switcher: no page is active, and VoiceOver skips them all.
  var shown = true
  /// False while search or the private lock lies over a page that stays active: VoiceOver skips the page.
  var readable = true
  /// How much of a page's bottom the floating bar covers. None on a fullscreen site.
  var cover = EngineView.Cover.none
  var split: PaneLayout?

  final class Container: UIView {
    var sync: (() -> Void)?
    var arrange: (() -> Void)?
    let paneTouch = PaneTouch(target: nil, action: nil)

    override func layoutSubviews() {
      super.layoutSubviews()
      arrange?()
    }

    override func didMoveToWindow() {
      super.didMoveToWindow()
      if window != nil { sync?() }
    }
  }

  func makeUIView(context: Context) -> Container {
    // EngineView clips the web content. Its pull indicator can extend above the page.
    Container()
  }

  func updateUIView(_ container: Container, context: Context) {
    let browser = browser
    let shown = shown
    let readable = readable
    let cover = cover
    // SwiftUI's accessibilityHidden stops at the representable; the page views are UIKit's. Hidden, the pages stay in
    // the window and keep playing; the switcher covers them anyway.
    container.isHidden = !shown
    // WebKit's page content answers VoiceOver from its own process, so hiding the views alone can leave it reachable.
    container.accessibilityElementsHidden = !shown || !readable
    if let split {
      if container.paneTouch.view == nil { container.addGestureRecognizer(container.paneTouch) }
      container.paneTouch.focus = { [weak browser, weak container] x in
        guard let browser, let container, shown, browser.overlay == .none,
              browser.activePair == split.pair else { return }
        let id = x < container.bounds.width * split.ratio ? split.pair.leftId : split.pair.rightId
        if id != browser.app.activeTabId { browser.activate(id) }
      }
    } else if container.paneTouch.view != nil {
      container.removeGestureRecognizer(container.paneTouch)
      container.paneTouch.focus = nil
    }
    container.sync = { [weak container] in
      guard let container else { return }
      MainActor.assumeIsolated { Self.sync(container, browser, shown: shown, readable: readable, cover: cover, split: split) }
    }
    container.sync?()
  }

  @MainActor private static func sync(_ container: Container, _ browser: BrowserModel, shown: Bool, readable: Bool, cover: EngineView.Cover, split: PaneLayout?) {
    guard container.window != nil else { return }
    // Every space's: a page kept loaded from the space switched away from still gets hidden here.
    let tabs = browser.app.allTabs
    var visible: [(EngineView, String)] = []
    for id in browser.mounted {
      guard let tab = tabs.first(where: { $0.id == id }) else { continue }
      let view = browser.view(for: tab)
      if view.superview !== container {
        view.frame = container.bounds
        container.addSubview(view)
      }
      let showing = shown && (id == browser.app.activeTabId || split?.pair.contains(id) == true)
      if showing {
        visible.append((view, id))
        view.cover = cover
      }
      view.isHidden = !showing
      let blocked = browser.needsRecovery(id)
      view.isUserInteractionEnabled = !blocked
      view.accessibilityElementsHidden = !showing || !readable || blocked
      view.handoffFocused = id == browser.app.activeTabId
      if view.isActive != showing { view.isActive = showing }
    }
    container.arrange = { [weak container] in
      guard let container else { return }
      for (view, id) in visible {
        let frame = split?.frame(for: id, in: container.bounds) ?? container.bounds
        if view.frame != frame { view.frame = frame }
      }
    }
    container.arrange?()
  }
}

/// The site's saved icon on a tile, else a monogram on a tint picked from its name. Icons are local files, so this
/// never loads anything from the network. It always sits beside the site's name, so VoiceOver skips it.
struct SiteIcon: View {
  @EnvironmentObject private var app: AppModel
  @Environment(\.colorScheme) private var scheme
  let url: String
  var size: CGFloat = 28
  /// Already on a tile of its own (a pin): the icon or the letter alone.
  var bare = false

  private static let tints: [RGBA] = [
    RGBA(0xDC, 0xE8, 0xF5), RGBA(0xF3, 0xE2, 0xD6), RGBA(0xE3, 0xEE, 0xDF), RGBA(0xEC, 0xE1, 0xF2), RGBA(0xF5, 0xE9, 0xC9),
    RGBA(0xDD, 0xEE, 0xEE),
  ]

  var body: some View {
    let host = hostOf(url: url)
    Group {
      if let file = app.favicons[host] {
        // The tile shows empty for the frame the icon takes to decode, not the monogram, which would flash.
        FileImage(uri: file, points: bare ? size : size * 0.72) { image in
          if bare {
            image.resizable().scaledToFit().frame(width: size, height: size)
              .clipShape(RoundedRectangle(cornerRadius: size * 0.14, style: .continuous))
          } else {
            image.resizable().scaledToFit().frame(width: size * 0.72, height: size * 0.72)
              .clipShape(RoundedRectangle(cornerRadius: size * 0.14, style: .continuous))
              .frame(width: size, height: size)
              .background(tile, in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous))
          }
        } placeholder: { failed in
          if failed {
            monogram(host)
          } else {
            Color.clear.frame(width: size, height: size)
              .background(bare ? .clear : tile, in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous))
          }
        }
      } else {
        monogram(host)
      }
    }
    .accessibilityHidden(true)
  }

  private var tile: Color { scheme == .dark ? Color(RGBA(0x2C, 0x2C, 0x2E)) : .white }

  @ViewBuilder private func monogram(_ host: String) -> some View {
    let letter = host.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() } ?? "•"
    if bare {
      Text(verbatim: letter).font(.system(size: size * 0.82, weight: .semibold)).foregroundColor(BayColor.foreground)
        .frame(width: size, height: size)
    } else {
      let hash = host.unicodeScalars.reduce(Int32(0)) { ($0 &* 31) &+ Int32(truncatingIfNeeded: $1.value) }
      Text(verbatim: letter).font(.system(size: size * 0.48, weight: .semibold)).foregroundColor(Color(RGBA(0x26, 0x31, 0x3D)))
        .frame(width: size, height: size)
        .background(Color(Self.tints[Int(hash.magnitude) % Self.tints.count]), in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous))
    }
  }
}

/// Bay's start-page wallpaper: a wash under a fine dot grid, the theme's background for Plain.
struct WallpaperView: View {
  @EnvironmentObject private var app: AppModel
  let id: WallpaperId
  /// What the picker is trying out; the user's own when nil.
  var color: WallpaperColor?
  var grain: Int64?
  @Environment(\.colorScheme) private var scheme

  /// The colours from top to bottom and the grain over them; nil for Plain.
  private var wash: (colors: [Color], grain: Double)? {
    let dark = scheme == .dark
    if id == .color {
      let wash = wallpaperWash(color: color ?? app.preferences.wallpaperColor, dark: dark)
      // Under as much grain as Bay's own have.
      return ([wash.top, wash.middle, wash.bottom].map(Self.color), dark ? 0.05 : 0.07)
    }
    return Wallpapers.palette("\(id)", dark: dark).map { ([$0.top, $0.middle, $0.bottom], $0.grain) }
  }

  private static func color(_ argb: UInt32) -> Color {
    Color(RGBA(Double(argb >> 16 & 0xFF), Double(argb >> 8 & 0xFF), Double(argb & 0xFF)))
  }

  var body: some View {
    Group {
      if id == .photo, let photo = app.wallpaperPhoto {
        let paper = photo.contrast.darkSurface ? Color.black : Color.white
        paper.overlay(
          Image(uiImage: photo.image).resizable().scaledToFill()
            .opacity(1 - Double(photo.contrast.wash))
        ).clipped()
      } else if let wash {
        ZStack {
          LinearGradient(
            stops: zip(wash.colors, [0, 0.55, 1]).map { Gradient.Stop(color: $0, location: $1) },
            startPoint: .top, endPoint: .bottom)
          Image(uiImage: Grain.tile).resizable(resizingMode: .tile).interpolation(.none)
            .opacity(wash.grain * Double(wallpaperGrainScale(level: grain ?? app.preferences.wallpaperGrain)))
        }
      } else {
        BayColor.background
      }
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }
}

/// Film grain over a wallpaper, as desktop Bay draws it (bay-widgets backdrop.rs): a fixed seed, one point a
/// cell, never moving. Each cell is white above the middle and black below, more opaque the further from it, so it
/// shows on light and dark.
enum Grain {
  static let size = 128

  /// Dave Hoskins' hash12, desktop's grainHash.
  static func hash(_ x: Double, _ y: Double) -> Double {
    func fract(_ v: Double) -> Double { v - v.rounded(.down) }
    var p0 = fract(x * 0.1031), p1 = fract(y * 0.1031), p2 = fract(x * 0.1031)
    let d = p0 * (p1 + 33.33) + p1 * (p2 + 33.33) + p2 * (p0 + 33.33)
    p0 += d
    p1 += d
    p2 += d
    return fract((p0 + p1) * p2)
  }

  /// One tile of `size` cells a side, a pixel a cell, tiled at one point a pixel.
  static let tile: UIImage = {
    var pixels = [UInt8](repeating: 0, count: size * size * 4)
    for y in 0..<size {
      for x in 0..<size {
        let g = hash(Double(x), Double(y))
        let alpha = UInt8((abs(g - 0.5) * 2 * 255).rounded())
        // Premultiplied: white's channels are its alpha, black's are 0.
        let value = g < 0.5 ? 0 : alpha
        let i = (y * size + x) * 4
        pixels[i] = value
        pixels[i + 1] = value
        pixels[i + 2] = value
        pixels[i + 3] = alpha
      }
    }
    let image = CGContext(
      data: &pixels, width: size, height: size, bitsPerComponent: 8, bytesPerRow: size * 4, space: CGColorSpaceCreateDeviceRGB(),
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )?.makeImage()
    return image.map { UIImage(cgImage: $0, scale: 1, orientation: .up) } ?? UIImage()
  }()
}

/// A page that failed to load, in plain words, and a way to try again.
struct PageErrorView: View {
  @EnvironmentObject private var strings: Strings
  let message: String
  let portal: Bool
  let retry: () -> Void
  let opened: () -> Void

  var body: some View {
    let id = pageErrorId(message: message)
    let key = portal ? "portal" : String(describing: id)
    VStack(spacing: Space.md) {
      BayIconView(describePageError(message: message).kind == .offline ? .offline : .error, size: 40, color: BayColor.muted)
      BayText(strings.t("pageError.\(key).title"), variant: .headline).multilineTextAlignment(.center)
      BayText(portal || id != .unknown ? strings.t("pageError.\(key).detail") : message, variant: .callout, tone: .muted)
        .multilineTextAlignment(.center)
      if portal { NetworkSignIn(opened: opened) }
      PillButton(strings.t("pageError.tryAgain"), action: retry).accessibilityIdentifier("page-error-retry")
    }
    .padding(Space.xl)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(BayColor.background)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("page-error")
  }
}

/// A shape with only some corners rounded, the top ones unless told (iOS 15 has no UnevenRoundedRectangle).
struct RoundedCornerShape: Shape {
  let radius: CGFloat
  var corners: UIRectCorner = [.topLeft, .topRight]

  func path(in rect: CGRect) -> Path {
    Path(UIBezierPath(roundedRect: rect, byRoundingCorners: corners, cornerRadii: CGSize(width: radius, height: radius)).cgPath)
  }
}

extension View {
  /// Keeps VoiceOver out of all of it while `hidden`. As a container of its own: saying "not hidden" of a plain view
  /// brings back everything hidden inside it.
  func unspoken(_ hidden: Bool) -> some View {
    accessibilityElement(children: .contain).accessibilityHidden(hidden)
  }
}
