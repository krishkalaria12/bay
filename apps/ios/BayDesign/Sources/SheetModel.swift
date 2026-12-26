import SwiftUI

/// Where a sheet can stand: as tall as what it holds, up to a share of the screen, then on a pull up to the top.
public struct SheetStops: Equatable, Sendable {
  public let low: CGFloat
  public let high: CGFloat

  /// `content` is everything the sheet holds, `screen` the whole height, `room` what the keyboard leaves of it.
  public init(content: CGFloat, screen: CGFloat, room: CGFloat, top: CGFloat, fraction: CGFloat) {
    let most = max(0, room - top)
    high = min(content, most)
    low = min(high, screen * fraction)
  }

  /// Where a finger that lets go at `height`, moving up at `velocity`, leaves it: 0 closes the sheet.
  public func rest(at height: CGFloat, velocity: CGFloat) -> CGFloat {
    let headed = height + velocity * Motion.foresight
    return [0, low, high].min { abs($0 - headed) < abs($1 - headed) } ?? low
  }

  /// The height a finger pulls to: past the top it gives a little and no more.
  public func held(_ height: CGFloat) -> CGFloat {
    height <= high ? height : high + (height - high) * 0.12
  }
}

/// One sheet's place on screen: what it holds, where it stands, and the finger or spring moving it.
@MainActor
final class SheetModel: ObservableObject {
  /// The sheet's gap from the screen's sides and foot.
  static let margin: CGFloat = 6
  /// As wide as the bar gets, so the two stand in line on a wide screen.
  static let maxWidth = BarSize.maxWidth + (BarSize.margin - margin) * 2
  /// Past its own foot, so nothing of it shows once closed.
  private static let gone: CGFloat = -margin * 2
  /// How near the screen's top a sheet pulled all the way up comes.
  private static let topGap: CGFloat = 8

  let height = SpringValue(SheetModel.gone)
  @Published private(set) var stops = SheetStops(content: 0, screen: 0, room: 0, top: 0, fraction: 1)
  /// With reduced motion the sheet fades where it stands.
  @Published private(set) var opacity: Double = 1
  /// Clear of the home indicator, or of the keyboard's edge while it's up.
  @Published private(set) var footPadding: CGFloat = BarSize.minBottom

  /// What VoiceOver calls the dimmed screen outside the sheet.
  @Published private(set) var closeLabel = ""

  var reduced = false
  var fraction: CGFloat = 0.62 { didSet { if fraction != oldValue { measure() } } }
  private(set) var closing = false
  private(set) var dragging = false
  /// Whether whoever opened it still wants it up, which they can change before the sheet hears of it.
  var isWanted: () -> Bool = { true }
  /// Asks them to let it go.
  var askToClose: () -> Void = {}
  var closed: () -> Void = {}

  private var content: CGFloat = 0
  private var page: UUID?
  private var screen: CGFloat = 0
  private var room: CGFloat = 0
  private var insets = UIEdgeInsets.zero
  private var opened = false
  private var expanded = false

  // MARK: Measuring

  /// The page showing says how tall it is; one sliding away no longer counts.
  func pageAppeared(_ id: UUID, height: CGFloat, closeLabel: String) {
    page = id
    self.closeLabel = closeLabel
    pageHeight(id, height)
  }

  func pageHeight(_ id: UUID, _ height: CGFloat) {
    guard id == page, height > 0, height != content else { return }
    content = height
    measure()
  }

  /// The window's height and safe areas.
  func layout(screen: CGFloat, insets: UIEdgeInsets) {
    guard screen != self.screen || insets != self.insets else { return }
    (self.screen, self.insets) = (screen, insets)
    if room == 0 { room = screen }
    place()
  }

  /// What the keyboard leaves of it.
  func layout(room: CGFloat) {
    guard room > 0, room != self.room else { return }
    self.room = room
    place()
  }

  private func place() {
    let covered = room < screen - insets.bottom
    footPadding = (covered ? BarSize.minBottom : max(insets.bottom + BarSize.bottom, BarSize.minBottom)) - Self.margin
    measure()
  }

  private func measure() {
    guard content > 0, screen > 0 else { return }
    let next = SheetStops(
      content: content, screen: screen, room: room - Self.margin, top: insets.top + Self.topGap, fraction: fraction)
    if next != stops { stops = next }
    guard !closing, !dragging else { return }
    if !opened { open() } else if height.target != rest { move(to: rest, Motion.snap) }
  }

  /// The panel's top edge on screen.
  var top: CGFloat { room - Self.margin - height.value }

  private var rest: CGFloat { expanded ? stops.high : stops.low }

  // MARK: Moving

  /// Up from the screen's foot, or back up when it was on its way out.
  func open() {
    let fresh = !opened
    opened = true
    closing = false
    expanded = false
    if reduced {
      height.set(stops.low)
      if fresh { opacity = 0 }
      withAnimation(Motion.fade) { opacity = 1 }
    } else {
      height.spring(to: stops.low, Motion.settle)
    }
  }

  func close(velocity: CGFloat? = nil) {
    guard !closing else { return }
    closing = true
    guard opened else { return closed() }
    if reduced {
      withAnimation(Motion.fade) { opacity = 0 }
      DispatchQueue.main.asyncAfter(deadline: .now() + Motion.fadeDuration) { [weak self] in
        if let self, self.closing { self.closed() }
      }
    } else {
      height.spring(to: Self.gone, Motion.open, velocity: velocity) { [weak self] in self?.closed() }
    }
  }

  /// A tap outside, a pull down or VoiceOver's escape: whoever opened the sheet may keep it for something else.
  func dismiss(velocity: CGFloat? = nil) {
    guard !closing else { return }
    close(velocity: velocity)
    askToClose()
    if isWanted() { open() }
  }

  func dragBegan() {
    dragging = true
    height.set(height.value)
  }

  func drag(to next: CGFloat) {
    height.set(stops.held(next))
  }

  /// `velocity` is upward.
  func dragEnded(velocity: CGFloat) {
    dragging = false
    let next = stops.rest(at: height.value, velocity: velocity)
    guard next > 0 else { return dismiss(velocity: velocity) }
    expanded = next == stops.high && stops.high > stops.low
    move(to: next, Motion.settle, velocity: velocity)
  }

  /// Fills the screen, or goes back to its first height.
  func toggleExpanded() {
    guard stops.high > stops.low else { return }
    expanded.toggle()
    move(to: rest, Motion.settle)
  }

  private func move(to next: CGFloat, _ spring: BaySpring, velocity: CGFloat? = nil) {
    if reduced { height.set(next) } else { height.spring(to: next, spring, velocity: velocity) }
  }
}

private struct SheetModelKey: EnvironmentKey {
  static let defaultValue: SheetModel? = nil
}

private struct SheetFootKey: EnvironmentKey {
  static let defaultValue = BarSize.minBottom
}

extension EnvironmentValues {
  /// The sheet a panel stands in, which it tells its height.
  var sheetModel: SheetModel? {
    get { self[SheetModelKey.self] }
    set { self[SheetModelKey.self] = newValue }
  }

  /// The room under a page's foot, clear of the home indicator.
  var sheetFootPadding: CGFloat {
    get { self[SheetFootKey.self] }
    set { self[SheetFootKey.self] = newValue }
  }
}
