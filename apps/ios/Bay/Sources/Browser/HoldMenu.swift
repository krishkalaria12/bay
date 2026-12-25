import BayDesign
import SwiftUI

/// One line of a held button's menu.
struct HoldItem: Identifiable {
  let id: String
  let label: String
  let icon: BayIcon
  let pick: () -> Void
}

/// Where a held button's menu stands: over the button's start, or against the bar's end.
enum HoldSide { case start, end }

/// The menu a held button of the bar opens above it. The finger that held can slide to a line and let go there, in one
/// movement; let go anywhere else, the menu stays to be tapped.
@MainActor
final class HoldMenu: ObservableObject {
  @Published private(set) var items: [HoldItem] = []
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

  func open(_ items: [HoldItem], side: HoldSide, over anchor: CGRect) {
    guard !items.isEmpty else { return }
    self.items = items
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
    if let item = items.first(where: { $0.id == hovered }) { pick(item) }
  }

  func pick(_ item: HoldItem) {
    close()
    item.pick()
  }

  /// How far beside a line a sliding finger still means it.
  private nonisolated static let beside: CGFloat = 24

  nonisolated static func row(in rows: [String: CGRect], at point: CGPoint) -> String? {
    rows.first { $0.value.insetBy(dx: -beside, dy: 0).contains(point) }?.key
  }
}

/// Opens the menu when the button it's on is held, and follows the finger over it until it lifts.
private struct HoldMenuGesture: ViewModifier {
  let menu: HoldMenu
  let side: HoldSide
  let items: () -> [HoldItem]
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
            if !menu.isOpen { menu.open(items(), side: side, over: frame) }
            guard menu.isOpen, let drag, hypot(drag.translation.width, drag.translation.height) > Self.slop else { return }
            menu.slide(to: drag.location)
          }
          .onEnded { _ in menu.lift() },
        // At the largest text sizes a hold shows the button enlarged instead. Each line has another way to it.
        including: typeSize.isAccessibilitySize ? .subviews : .all)
  }
}

extension View {
  func holdMenu(_ menu: HoldMenu, side: HoldSide, items: @escaping () -> [HoldItem]) -> some View {
    modifier(HoldMenuGesture(menu: menu, side: side, items: items))
  }

  /// A held menu's lines as a screen reader's actions, since it can't hold and slide. iOS 15 has no list of actions.
  @ViewBuilder func holdActions(_ items: @escaping () -> [HoldItem]) -> some View {
    if #available(iOS 16, *) {
      accessibilityActions {
        ForEach(items()) { item in Button(item.label, action: item.pick) }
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
  private static let corner: CGFloat = 22
  /// How small the menu starts, growing out of the bar.
  private static let small: CGFloat = 0.92

  var body: some View {
    GeometryReader { proxy in
      let screen = proxy.frame(in: .global)
      if menu.isOpen {
        BayColor.backdrop
          .contentShape(Rectangle())
          .onTapGesture(perform: menu.close)
          .accessibilityElement()
          .accessibilityAddTraits(.isButton)
          .accessibilityLabel(Text(verbatim: strings.t("tabSheet.close")))
          .accessibilityIdentifier("hold-menu-close")
          .transition(.opacity)
        card
          .frame(width: Self.width)
          .padding(.leading, x(in: screen))
          .frame(width: screen.width, height: max(0, menu.anchor.minY - screen.minY - Space.md), alignment: .bottomLeading)
          .transition(reduced ? .opacity : .scale(scale: Self.small, anchor: menu.side == .start ? .bottomLeading : .bottomTrailing).combined(with: .opacity))
      }
    }
    .ignoresSafeArea()
    .animation(reduced ? Motion.fade : menu.isOpen ? Motion.snap.animation : .easeOut(duration: Motion.exitDuration), value: menu.isOpen)
  }

  /// The menu's left edge: over the button's own, or ending where the bar ends, and always on screen.
  private func x(in screen: CGRect) -> CGFloat {
    let left = menu.side == .start ? menu.anchor.minX : menu.anchor.maxX - Self.width
    return max(Space.sm, min(screen.width - Space.sm - Self.width, left - screen.minX))
  }

  private var card: some View {
    let shape = RoundedRectangle(cornerRadius: Self.corner, style: .continuous)
    return VStack(spacing: 0) {
      ForEach(menu.items) { item in
        Button { menu.pick(item) } label: {
          HStack(spacing: Space.md) {
            BayIconView(item.icon, size: IconSize.control, color: BayColor.muted)
            BayText(item.label).lineLimit(2)
            Spacer(minLength: 0)
          }
          .padding(.horizontal, Space.lg)
          .padding(.vertical, Space.sm)
          .frame(minHeight: Self.row)
          .background(menu.hovered == item.id ? BayColor.fill : .clear)
          .contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityIdentifier(item.id)
        .background(GeometryReader { proxy in
          Color.clear
            .onAppear { menu.rows[item.id] = proxy.frame(in: .global) }
            .onChange(of: proxy.frame(in: .global)) { menu.rows[item.id] = $0 }
        })
      }
    }
    .clipShape(shape)
    .baySurface(radius: Self.corner)
    .elevation(.lifted)
    .accessibilityElement(children: .contain)
    .accessibilityAddTraits(.isModal)
    .accessibilityIdentifier("hold-menu")
  }
}
