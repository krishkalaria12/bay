import BayCore
import BayDesign
import SwiftUI

/// The page lifted into its card, and a card growing back into its page: one movement both ways. A finger dragging the
/// bar up has the page itself, from its first frame; a tap on Tabs and the ways back run the same way on a spring. A
/// card of another tab grows as its picture, and its page takes over once it fills the screen.
@MainActor
final class TabLift: ObservableObject {
  enum Carried: Equatable {
    /// The page showing, on its way to or from its card.
    case page(BrowserTab)
    /// Another tab's picture, growing out of the card that was picked.
    case picture(BrowserTab)

    var tab: BrowserTab {
      switch self {
      case .page(let tab), .picture(let tab): return tab
      }
    }
  }

  /// 0 with the page over the screen, 1 with it in its card.
  let place = SpringValue(0, nearEnough: 0.002)
  /// What moves, while something does.
  @Published private(set) var carried: Carried?
  /// The tab view stands behind the page. It comes with the finger's second move, so laying out the cards never holds
  /// back the first one.
  @Published private(set) var revealed = false
  /// The screen, and the status bar's part of it, which a page's picture leaves out; set by the screen.
  var screen = CGSize(width: 1, height: 1)
  var safeTop: CGFloat = 0

  private unowned let browser: BrowserModel
  private var from: CGFloat = 0
  private var speed = FingerSpeed()
  private var held = false
  private var picture: Task<Void, Never>?
  private var landing: Task<Void, Never>?

  init(_ browser: BrowserModel) {
    self.browser = browser
  }

  /// How much of the screen's height the finger goes for the page to be all the way in its card.
  nonisolated static let travel: CGFloat = 0.34
  /// Letting go opens the tab view this far up, or on a flick after a shorter way; moving down faster than this cancels.
  nonisolated static let commit: CGFloat = 96
  nonisolated static let flick: CGFloat = 32
  nonisolated static let flickSpeed: CGFloat = 500
  nonisolated static let backSpeed: CGFloat = 250
  /// The longest the page waits over its card for the card's fresh picture.
  private static let pictureWait: UInt64 = 400_000_000

  /// Whether a finger let go `up` points above where it began, going up at `speed`, opens the tab view.
  nonisolated static func opens(up: CGFloat, speed: CGFloat) -> Bool {
    speed > -backSpeed && (up >= commit || (up > flick && speed > flickSpeed))
  }

  private var still: Bool { UIAccessibility.isReduceMotionEnabled }
  private var distance: CGFloat { screen.height * Self.travel }
  /// On its way to the tab view, or resting there.
  private var opening: Bool { place.target == 1 }

  /// Whether the card of this tab is the thing that moves, so its place in the grid stays empty.
  func holds(_ id: String) -> Bool {
    guard let carried, carried.tab.id == id else { return false }
    // A private page fades out over its card, which never has its picture.
    if case .page(let tab) = carried { return !tab.private }
    return true
  }

  /// The finger is `up` points above where it came down. A page still moving stops under it and goes on from there.
  func moved(up: CGFloat, at time: Date) {
    guard browser.overlay == .none, !still else { return }
    if !held {
      held = true
      speed = FingerSpeed()
      from = place.value * distance
      carryPage()
    } else if !revealed {
      revealed = true
    }
    speed.moved(to: up, at: time)
    place.set(min(1, max(0, (from + up) / distance)))
  }

  /// The finger left, or was taken away (`time` nil): on into the tab view, or back.
  func ended(up: CGFloat, at time: Date?) {
    guard held || still else { return }
    let velocity = time.map(speed.lifted) ?? 0
    held = false
    guard time != nil, Self.opens(up: from + up, speed: velocity) else { return drop(velocity) }
    Haptics.commit()
    browser.app.dispatch(.tipSeen(id: .bar))
    browser.count(.tabsLift)
    open(velocity)
  }

  /// Into the tab view: the page goes to its card from wherever it is.
  func open(_ velocity: CGFloat? = nil) {
    guard browser.overlay == .none else { return }
    guard !still else {
      browser.capture(browser.app.activeTabId)
      browser.overlay = .tabs
      return
    }
    carryPage()
    revealed = true
    browser.overlay = .tabs
    place.spring(to: 1, Motion.settle, velocity: velocity.map { $0 / distance }) { [weak self] in self?.land() }
  }

  /// Out of the tab view to the page of the tab showing, which grows from its card or turns round on its way there.
  func close() {
    guard browser.overlay == .tabs, let tab = browser.activeTab else { return }
    if !browser.hasPage || still {
      browser.overlay = .none
      return clear()
    }
    if !tab.url.isEmpty { browser.tabSwipe.cover(tab) }
    landing?.cancel()
    if carried == nil { place.set(1) }
    carried = .page(tab)
    revealed = true
    drop()
    browser.overlay = .none
  }

  /// A card picked in the tab view.
  func pick(_ tab: BrowserTab) {
    guard tab.id != browser.app.activeTabId else { return close() }
    guard !still else { return show(tab) }
    landing?.cancel()
    carried = .picture(tab)
    place.set(1)
    place.spring(to: 0, Motion.open) { [weak self] in self?.show(tab) }
  }

  /// A finger on a growing card sends it back.
  func turnBack() {
    guard case .picture = carried else { return }
    place.spring(to: 1, Motion.settle) { [weak self] in self?.clear() }
  }

  /// Nothing moves any more: the tab view was left some other way, or a page went somewhere.
  func clear() {
    landing?.cancel()
    held = false
    place.set(0)
    if carried != nil { carried = nil }
    if revealed { revealed = false }
  }

  /// The tab view closed without this: a pin, a new tab or a space's page took its place.
  func overlayChanged() {
    if browser.overlay == .none, opening || isPicture { clear() }
  }

  private var isPicture: Bool {
    if case .picture = carried { return true }
    return false
  }

  private func carryPage() {
    landing?.cancel()
    guard let tab = browser.activeTab else { return }
    if carried == nil { picture = browser.captureTask(tab.id) }
    if carried != .page(tab) { carried = .page(tab) }
  }

  private func drop(_ velocity: CGFloat = 0) {
    guard carried != nil else { return }
    place.spring(to: 0, Motion.open, velocity: velocity / distance) { [weak self] in self?.clear() }
  }

  /// In its card. The page stays over it until the card has its fresh picture, so the change can't be seen.
  private func land() {
    let picture = picture
    landing = Task { [weak self] in
      if let picture { await finished(picture, within: Self.pictureWait) }
      guard !Task.isCancelled else { return }
      self?.clear()
    }
  }

  private func show(_ tab: BrowserTab) {
    browser.activate(tab.id)
    if !tab.url.isEmpty { browser.tabSwipe.cover(tab) }
    clear()
  }
}

/// The page's rectangle on its way between the whole screen and its card.
struct LiftPlace {
  let place: CGFloat
  /// The card on screen; without one the page goes to the middle and fades on the second half of its way, so a card
  /// that is only just being laid out isn't missed.
  let card: CGRect?
  let screen: CGSize
  let safeTop: CGFloat
  /// The card never shows the page: a private one has only its icon.
  var fades = false

  private var target: CGRect {
    card ?? CGRect(x: screen.width / 4, y: screen.height / 4, width: screen.width / 2, height: screen.height / 2)
  }

  /// How large the page is drawn: as wide as its card at the end.
  var scale: CGFloat { mix(1, target.width / screen.width) }
  var opacity: Double { card == nil || fades ? Double(min(1, 2 - 2 * place)) : 1 }
  /// Where its visible part stands on screen.
  var frame: CGRect {
    CGRect(x: mix(0, target.minX), y: mix(0, target.minY), width: mix(screen.width, target.width), height: mix(screen.height, target.height))
  }
  /// The part of the page that shows, in the page's own points: a card leaves out the strip behind the status bar.
  var visible: CGRect {
    CGRect(x: 0, y: safeTop * place, width: screen.width, height: frame.height / scale)
  }
  var radius: CGFloat { Radius.tile * place / scale }

  private func mix(_ page: CGFloat, _ card: CGFloat) -> CGFloat { page + (card - page) * place }
}

/// Shows part of a view, with round corners; all of it when `part` is nil.
private struct PartShape: Shape {
  let part: CGRect?
  let radius: CGFloat

  func path(in rect: CGRect) -> Path {
    guard let part else { return Path(rect) }
    return Path(roundedRect: part, cornerRadius: radius, style: .continuous)
  }
}

/// Carries the page, drawn as it is, to its card and back.
private struct Lifted: ViewModifier {
  @ObservedObject var lift: TabLift
  @ObservedObject var place: SpringValue
  let browser: BrowserModel

  func body(content: Content) -> some View {
    let at = current
    content
      .clipShape(PartShape(part: at?.visible, radius: at?.radius ?? 0))
      .scaleEffect(at?.scale ?? 1, anchor: .topLeading)
      .offset(x: at?.frame.minX ?? 0, y: at.map { $0.frame.minY - $0.visible.minY * $0.scale } ?? 0)
      .opacity(at?.opacity ?? 1)
  }

  /// A quick finger carries the spring a little past the card; the page stops at it.
  private var current: LiftPlace? {
    guard case .page(let tab) = lift.carried else { return nil }
    return LiftPlace(
      place: min(1, place.value), card: browser.cardFrame(for: tab.id), screen: lift.screen, safeTop: lift.safeTop, fades: tab.private)
  }
}

extension View {
  func lifted(_ browser: BrowserModel) -> some View {
    modifier(Lifted(lift: browser.lift, place: browser.lift.place, browser: browser))
  }
}

/// A picked card's picture growing to the whole screen. A touch sends it back.
struct LiftedPicture: View {
  let browser: BrowserModel
  let tab: BrowserTab
  @ObservedObject var place: SpringValue
  @State private var picture: UIImage?

  init(browser: BrowserModel, tab: BrowserTab) {
    self.browser = browser
    self.tab = tab
    place = browser.lift.place
    _picture = State(initialValue: TabPicture.load(tab.snapshot))
  }

  var body: some View {
    let lift = browser.lift
    let at = LiftPlace(
      place: min(1, place.value), card: browser.cardFrame(for: tab.id),
      screen: CGSize(width: lift.screen.width, height: lift.screen.height - lift.safeTop), safeTop: 0)
    // The card is measured on the screen, the picture from under the status bar.
    let top = at.frame.minY + lift.safeTop * (1 - place.value)
    content(width: at.frame.width)
      .frame(width: at.frame.width, height: at.frame.height, alignment: .top)
      .clipShape(RoundedRectangle(cornerRadius: at.radius * at.scale, style: .continuous))
      .opacity(at.opacity)
      .offset(x: at.frame.minX, y: top)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .contentShape(Rectangle())
      .onTapGesture(perform: lift.turnBack)
      .ignoresSafeArea()
      .accessibilityHidden(true)
  }

  /// The picture across the whole width, its top at the top, as the page lies: cut off below, never zoomed to fill.
  @ViewBuilder private func content(width: CGFloat) -> some View {
    if let picture {
      Image(uiImage: picture).resizable().aspectRatio(contentMode: .fit).frame(width: width)
    } else if tab.url.isEmpty {
      SideBackground()
    } else {
      ZStack {
        pageColor
        SiteIcon(url: tab.url, size: 48)
      }
    }
  }

  private var pageColor: Color {
    if tab.private { return PrivateColor.fill }
    guard let color = browser.pageColors[tab.id], color.count >= 3 else { return BayColor.background }
    return Color(red: color[0] / 255, green: color[1] / 255, blue: color[2] / 255)
  }
}
