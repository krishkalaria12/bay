import BayDesign
import BayEngine
import UIKit

/// How much of the bar a scroll has taken away. It goes with the finger over the first stretch down, and once gone it
/// comes back after a much shorter one up: leaving takes a deliberate scroll, coming back only a small one.
struct BarScroll: Equatable {
  /// Points down until the bar is gone, and back up until it returns.
  static let hideTravel: CGFloat = 48
  static let showTravel: CGFloat = 14
  /// This near the page's top the bar is always there.
  static let top: CGFloat = 12

  /// 0 with the bar in place, 1 with it gone.
  private(set) var progress: CGFloat = 0
  /// How far up the page has come since it last went down, while the bar is gone.
  private var back: CGFloat = 0

  var gone: Bool { progress == 1 }

  mutating func move(_ delta: CGFloat, at offset: CGFloat) {
    guard delta != 0 else { return }
    guard gone else {
      progress = min(1, max(0, progress + delta / Self.hideTravel))
      return
    }
    back = delta < 0 ? back - delta : 0
    if back >= Self.showTravel || offset < Self.top { show() }
  }

  /// The page came to rest: a bar only partly gone comes back.
  mutating func rest() {
    if !gone { show() }
  }

  mutating func show() {
    progress = 0
    back = 0
  }
}

/// The bar's place while a page scrolls. The finger moves `away` directly, frame by frame, so only the views that draw
/// the bar follow it; `settled` changes once, when the bar has really gone or come back and the page is still.
@MainActor
final class BarMotion: ObservableObject {
  /// 0 with the bar in place, 1 with it gone.
  let away = SpringValue(0, nearEnough: 0.004)
  /// The bar is gone, and neither it nor the page moves. A page is told what the bar covers by this, and told in the
  /// middle of a scroll it would lay itself out again under the finger.
  @Published private(set) var settled = false
  /// Called as the bar comes back from being gone: the page moved under it meanwhile.
  var cameBack: (() -> Void)?

  private var scroll = BarScroll()
  /// A finger or its fling has the page.
  private var scrolling = false
  private var resting: Task<Void, Never>?

  /// The way out when a fling takes the whole stretch in a frame or two.
  private static let exit = BaySpring(response: Motion.exitDuration, dampingRatio: 1)
  /// A step longer than this isn't a finger's, so the bar moves there instead of jumping.
  private static let longStep: CGFloat = 0.3
  /// How long the page rests at its end before the bar comes back. A page that goes on loading isn't at its end by then.
  private static let endRest: UInt64 = 300_000_000
  private static let endSlack: CGFloat = 3

  func scrolled(_ step: PageScroll) {
    resting?.cancel()
    let was = scroll
    scroll.move(step.delta, at: step.offset)
    if step.resting {
      scrolling = false
      scroll.rest()
    } else if step.delta != 0 {
      scrolling = true
    }
    if scroll != was { follow(from: was) } else if step.resting { settle() }
    guard scroll.gone, step.offset >= step.travel - Self.endSlack else { return }
    resting = Task { [weak self] in
      try? await Task.sleep(nanoseconds: Self.endRest)
      guard !Task.isCancelled else { return }
      self?.show()
    }
  }

  /// Brings the bar back, whatever the page does.
  func show() {
    resting?.cancel()
    scrolling = false
    guard scroll != BarScroll() || away.target != 0 else { return }
    let was = scroll
    scroll.show()
    follow(from: was)
  }

  private func follow(from was: BarScroll) {
    let next = scroll.progress
    if was.gone, !scroll.gone { cameBack?() }
    if next == 0 {
      away.spring(to: 0, Motion.settle) { [weak self] in self?.settle() }
    } else if away.moving || abs(next - away.value) > Self.longStep {
      away.spring(to: next, Self.exit) { [weak self] in self?.settle() }
    } else {
      away.set(next)
      settle()
    }
  }

  private func settle() {
    guard !scrolling, !away.moving, settled != scroll.gone else { return }
    settled = scroll.gone
  }
}
