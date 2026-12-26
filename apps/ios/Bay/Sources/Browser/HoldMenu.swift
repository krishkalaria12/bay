import BayCore
import BayDesign
import SwiftUI

/// One choice in a held button's menu. A space has its own mark in place of the icon, and is ticked when it's `current`;
/// a tab stands among the pictures over the lines. A screen reader's action is named `spoken`.
struct HoldItem: Identifiable {
  let id: String
  let label: String
  let icon: BayIcon
  var spoken: String?
  var space: BrowserSpace?
  var tab: BrowserTab?
  var current = false
  let pick: () -> Void
}

/// Where a held button's menu stands: over the button's start, or against the bar's end.
enum HoldSide { case start, end }

/// The menu a held button of the bar opens above it. The finger that held can slide to a line and let go there, in one
/// movement; let go anywhere else, the menu stays to be tapped.
@MainActor
final class HoldMenu: ObservableObject {
  @Published private(set) var items: [HoldItem] = []
  /// What stands side by side over the lines: tabs, and small buttons under them.
  @Published private(set) var tiles: [HoldItem] = []
  @Published private(set) var isOpen = false
  /// The line under the sliding finger.
  @Published private(set) var hovered: String?
  private(set) var side = HoldSide.start
  /// What it stands over, on screen.
  private(set) var anchor: CGRect = .zero
  /// Each line on screen.
  var rows: [String: CGRect] = [:]
  private var closedAt = Date.distantPast

  /// The lift that ends a hold comes as a tap too, just before or after the hold itself ends.
  var swallowsTap: Bool { isOpen || Date().timeIntervalSince(closedAt) < 0.4 }

  func open(_ items: [HoldItem], tiles: [HoldItem] = [], side: HoldSide, over anchor: CGRect) {
    guard !items.isEmpty else { return }
    self.items = items
    self.tiles = tiles
    self.side = side
    self.anchor = anchor
    rows = [:]
    hovered = nil
    isOpen = true
    Haptics.tick()
  }

  func close() {
    guard isOpen else { return }
    isOpen = false
    hovered = nil
    closedAt = Date()
  }

  func slide(to point: CGPoint) {
    let over = Self.row(in: rows, at: point)
    guard over != hovered else { return }
    hovered = over
    if over != nil { Haptics.selection() }
  }

  /// The finger let go: the line under it is picked, and none leaves the menu up.
  func lift() {
    if let item = (items + tiles).first(where: { $0.id == hovered }) { pick(item) }
  }

  func pick(_ item: HoldItem) {
    close()
    item.pick()
  }

  /// With more spaces than have room even at a line's least height, the farthest are left to the tab view.
  nonisolated static func lines(_ items: [HoldItem], height: CGFloat, room: CGFloat) -> [HoldItem] {
    var lines = items
    while CGFloat(lines.count) * height > room, let far = lines.firstIndex(where: { $0.space != nil && !$0.current }) {
      lines.remove(at: far)
    }
    return lines
  }

  /// How far beside a line a sliding finger still means it.
  private nonisolated static let beside: CGFloat = 24

  nonisolated static func row(in rows: [String: CGRect], at point: CGPoint) -> String? {
    rows.first { $0.value.contains(point) }?.key ?? rows.first { $0.value.insetBy(dx: -beside, dy: 0).contains(point) }?.key
  }
}

/// Opens the menu when the button it's on is held, and follows the finger over it until it lifts.
private struct HoldMenuGesture: ViewModifier {
  let menu: HoldMenu
  let side: HoldSide
  let items: () -> [HoldItem]
  let tiles: () -> [HoldItem]
  @Environment(\.dynamicTypeSize) private var typeSize
  @State private var frame: CGRect = .zero

  private static let hold = 0.45
  /// A held finger's tremble isn't a slide.
  private static let slop: CGFloat = 12

  func body(content: Content) -> some View {
    content
      .background(GeometryReader { proxy in
        Color.clear
          .onAppear { frame = proxy.frame(in: .global) }
          .onChange(of: proxy.frame(in: .global)) { frame = $0 }
      })
      .simultaneousGesture(
        LongPressGesture(minimumDuration: Self.hold)
          .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
          .onChanged { value in
            guard case .second(true, let drag) = value else { return }
            if !menu.isOpen { menu.open(items(), tiles: tiles(), side: side, over: frame) }
            guard menu.isOpen, let drag, hypot(drag.translation.width, drag.translation.height) > Self.slop else { return }
            menu.slide(to: drag.location)
          }
          .onEnded { _ in menu.lift() },
        // At the largest text sizes a hold shows the button enlarged instead. Each line has another way to it.
        including: typeSize.isAccessibilitySize ? .subviews : .all)
  }
}

extension View {
  func holdMenu(
    _ menu: HoldMenu, side: HoldSide, items: @escaping () -> [HoldItem], tiles: @escaping () -> [HoldItem] = { [] }
  ) -> some View {
    modifier(HoldMenuGesture(menu: menu, side: side, items: items, tiles: tiles))
  }

  /// A held menu's lines as a screen reader's actions, since it can't hold and slide. iOS 15 has no list of actions.
  @ViewBuilder func holdActions(_ items: @escaping () -> [HoldItem]) -> some View {
    if #available(iOS 16, *) {
      accessibilityActions {
        ForEach(items()) { item in Button(item.spoken ?? item.label, action: item.pick) }
      }
    } else {
      self
    }
  }
}

/// The held button's menu over a dim screen, just above the bar.
struct HoldMenuLayer: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var menu: HoldMenu
  @Environment(\.accessibilityReduceMotion) private var reduced

  private static let width: CGFloat = 232
  private static let row: CGFloat = 50
  /// The least a line gives up its height to, when many spaces have to be reached in one slide.
  private static let smallRow: CGFloat = 32
  private static let tile: CGFloat = 84
  private static let corner: CGFloat = 22
  /// How small the menu starts, growing out of the bar.
  private static let small: CGFloat = 0.92

  var body: some View {
    GeometryReader { proxy in
      let screen = proxy.frame(in: .global)
      if menu.isOpen {
        BayColor.backdrop
          .ignoresSafeArea()
          .contentShape(Rectangle())
          .onTapGesture(perform: menu.close)
          .accessibilityElement()
          .accessibilityAddTraits(.isButton)
          .accessibilityLabel(Text(verbatim: strings.t("tabSheet.close")))
          .accessibilityIdentifier("hold-menu-close")
          .transition(.opacity)
        card(room: menu.anchor.minY - screen.minY - Space.md - Space.sm)
          .frame(width: Self.width)
          .padding(.leading, x(in: screen))
          .frame(width: screen.width, height: max(0, menu.anchor.minY - screen.minY - Space.md), alignment: .bottomLeading)
          .transition(reduced ? .opacity : .scale(scale: Self.small, anchor: menu.side == .start ? .bottomLeading : .bottomTrailing).combined(with: .opacity))
      }
    }
    .onChange(of: menu.isOpen) { _ in UIAccessibility.post(notification: .screenChanged, argument: nil) }
    .animation(reduced ? Motion.fade : menu.isOpen ? Motion.snap.animation : .easeOut(duration: Motion.exitDuration), value: menu.isOpen)
  }

  /// The menu's left edge: over the button's own, or ending where the bar ends, and always on screen.
  private func x(in screen: CGRect) -> CGFloat {
    let left = menu.side == .start ? menu.anchor.minX : menu.anchor.maxX - Self.width
    return max(Space.sm, min(screen.width - Space.sm - Self.width, left - screen.minX))
  }

  /// Every line has to be on the screen to be slid to: they give up height for that, and the tiles over them go first.
  private func card(room: CGFloat) -> some View {
    let shape = RoundedRectangle(cornerRadius: Self.corner, style: .continuous)
    let pictures = menu.tiles.filter { $0.tab != nil }
    let steps = menu.tiles.filter { $0.tab == nil }
    let over = (pictures.isEmpty ? 0 : Self.tile + Space.sm) + (steps.isEmpty ? 0 : Self.row) + Space.sm
    let items = HoldMenu.lines(menu.items, height: Self.smallRow, room: room)
    let count = CGFloat(items.count)
    let tiled = !menu.tiles.isEmpty && room >= over + Self.smallRow * count
    let height = min(Self.row, max(Self.smallRow, (tiled ? room - over : room) / count))
    return VStack(spacing: 0) {
      if tiled {
        VStack(spacing: Space.sm) {
          if !pictures.isEmpty { HStack(spacing: Space.xs) { ForEach(pictures) { picture($0) } } }
          if !steps.isEmpty { HStack(spacing: Space.xs) { ForEach(steps) { step($0) } } }
        }
        .padding([.horizontal, .top], Space.sm)
      }
      ForEach(items) { line($0, height: height) }
    }
    .clipShape(shape)
    .baySurface(radius: Self.corner)
    .elevation(.lifted)
    .accessibilityElement(children: .contain)
    .accessibilityAddTraits(.isModal)
    .accessibilityAction(.escape, menu.close)
    .accessibilityIdentifier("hold-menu")
  }

  private func line(_ item: HoldItem, height: CGFloat) -> some View {
    let tight = height < Self.row
    return choice(item) {
      HStack(spacing: Space.md) {
        if let space = item.space {
          SpaceGlyph(space: space, name: item.label, size: IconSize.control)
        } else {
          BayIconView(item.icon, size: IconSize.control, color: BayColor.muted)
        }
        BayText(item.label).lineLimit(tight || item.space != nil ? 1 : 2)
        Spacer(minLength: 0)
        if item.current { BayIconView(.check, size: IconSize.small, color: BayColor.accent) }
      }
      .padding(.horizontal, Space.lg)
      .padding(.vertical, tight ? 0 : Space.sm)
      .frame(minHeight: height)
      .background(menu.hovered == item.id ? BayColor.fill : .clear)
    }
    .accessibilityAddTraits(item.current ? .isSelected : [])
  }

  /// One of the tabs used last: its picture, or its site's icon when it keeps none.
  private func picture(_ item: HoldItem) -> some View {
    let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    let url = item.tab?.url ?? ""
    return choice(item) {
      BayColor.fill
        .overlay {
          if let snapshot = item.tab?.snapshot {
            FileImage(uri: snapshot, points: Self.width / 2) { image in
              GeometryReader { proxy in
                image.resizable().scaledToFill().frame(width: proxy.size.width, height: Self.tile, alignment: .top).clipped()
              }
            } placeholder: { _ in SiteIcon(url: url, size: IconSize.control) }
          } else {
            SiteIcon(url: url, size: IconSize.control)
          }
        }
        .frame(height: Self.tile)
        .clipShape(shape)
        .overlay { if menu.hovered == item.id { shape.strokeBorder(BayColor.accent, lineWidth: 3) } }
    }
    .accessibilityLabel(Text(verbatim: item.label))
  }

  private func step(_ item: HoldItem) -> some View {
    choice(item) {
      HStack(spacing: Space.xs) {
        BayIconView(item.icon, size: IconSize.small, color: BayColor.foreground)
        BayText(item.label, variant: .caption).lineLimit(2).minimumScaleFactor(0.8)
      }
      .padding(.horizontal, Space.xs)
      .frame(maxWidth: .infinity, minHeight: BarSize.target)
      .background(
        menu.hovered == item.id ? BayColor.accent.opacity(0.32) : BayColor.fill,
        in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
    }
  }

  /// What every choice is: tapped, and found by the finger that slides.
  private func choice<Face: View>(_ item: HoldItem, @ViewBuilder face: () -> Face) -> some View {
    Button { menu.pick(item) } label: { face().contentShape(Rectangle()) }
      .buttonStyle(.pressFeedback)
      .accessibilityIdentifier(item.id)
      .background(GeometryReader { proxy in
        Color.clear
          .onAppear { menu.rows[item.id] = proxy.frame(in: .global) }
          .onChange(of: proxy.frame(in: .global)) { menu.rows[item.id] = $0 }
      })
  }
}
