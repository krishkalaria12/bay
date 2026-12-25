import SwiftUI
import UIKit

/// A spring by how long one period takes and how damped it is; 1 is critically damped (no overshoot).
public struct BaySpring: Sendable {
  public let response: Double
  public let dampingRatio: Double

  public init(response: Double, dampingRatio: Double) {
    self.response = response
    self.dampingRatio = dampingRatio
  }

  public var animation: Animation {
    .spring(response: response, dampingFraction: dampingRatio, blendDuration: 0)
  }

  /// Where the spring stands `time` after being let go `distance` from its rest at `velocity`: the distance left, and
  /// how fast it still moves. Worked out rather than stepped, so a dropped frame doesn't change where it goes.
  public func state(distance: Double, velocity: Double, after time: Double) -> (distance: Double, velocity: Double) {
    let natural = 2 * Double.pi / response
    guard dampingRatio < 1 else {
      let drive = velocity + natural * distance
      let decay = exp(-natural * time)
      return ((distance + drive * time) * decay, (velocity - natural * drive * time) * decay)
    }
    let friction = dampingRatio * natural
    let swing = natural * (1 - dampingRatio * dampingRatio).squareRoot()
    let other = (velocity + friction * distance) / swing
    let decay = exp(-friction * time)
    let (cosine, sine) = (cos(swing * time), sin(swing * time))
    return (
      decay * (distance * cosine + other * sine),
      decay * ((swing * other - friction * distance) * cosine - (swing * distance + friction * other) * sine)
    )
  }
}

extension Motion {
  /// A tap: quick, and eased out. With reduced motion every animation is a short fade instead.
  public static func tapAnimation(reduced: Bool) -> Animation {
    reduced ? fade : .easeOut(duration: tap)
  }

  /// What a move becomes with reduced motion: a short fade.
  public static let fade = Animation.easeInOut(duration: fadeDuration)
  public static let fadeDuration: Double = 0.15

  /// How far ahead a finger's speed counts when it lets go: where it would be this many seconds later decides.
  public static let foresight: Double = 0.15
}

/// One moving value a finger and a spring share: a finger sets it, letting go hands the spring the finger's speed, and
/// a touch in the middle takes over from exactly where it is. SwiftUI's own animations keep that place to themselves.
@MainActor
public final class SpringValue: ObservableObject {
  @Published public private(set) var value: CGFloat
  /// Points a second, while the spring moves it.
  public private(set) var velocity: CGFloat = 0
  /// Where it's going, or where it rests.
  public private(set) var target: CGFloat

  private var spring = Motion.settle
  private var link: CADisplayLink?
  /// When its first frame was drawn, so what kept the app busy before that isn't jumped over.
  private var started: CFTimeInterval?
  private var from: (distance: Double, velocity: Double) = (0, 0)
  private var arrived: (() -> Void)?

  /// Closer than this, and slower than this many points a second, it's there.
  private let nearEnough: Double

  public init(_ value: CGFloat = 0, nearEnough: Double = 0.4) {
    self.value = value
    self.nearEnough = nearEnough
    target = value
  }

  public var moving: Bool { link != nil }

  /// Puts it there at once, under a finger or without motion; what an earlier move would have done on arrival is dropped.
  public func set(_ next: CGFloat) {
    stop()
    velocity = 0
    target = next
    if value != next { value = next }
  }

  /// Springs to `next` from where it is, at the finger's `velocity` or, without one, the speed it already has.
  public func spring(to next: CGFloat, _ spring: BaySpring, velocity: CGFloat? = nil, arrived: (() -> Void)? = nil) {
    let speed = velocity ?? self.velocity
    stop()
    self.spring = spring
    self.velocity = speed
    target = next
    from = (Double(value - next), Double(speed))
    guard abs(from.distance) > nearEnough || abs(from.velocity) > nearEnough * 20 else {
      set(next)
      arrived?()
      return
    }
    self.arrived = arrived
    started = nil
    let link = CADisplayLink(target: Ticker(self), selector: #selector(Ticker.tick))
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  fileprivate func step(from frame: CFTimeInterval, to next: CFTimeInterval) {
    let start = started ?? frame
    started = start
    let now = spring.state(distance: from.distance, velocity: from.velocity, after: max(0, next - start))
    guard abs(now.distance) > nearEnough || abs(now.velocity) > nearEnough * 20 else {
      let done = arrived
      set(target)
      done?()
      return
    }
    velocity = CGFloat(now.velocity)
    value = target + CGFloat(now.distance)
  }

  private func stop() {
    link?.invalidate()
    link = nil
    arrived = nil
  }
}

/// A display link holds on to its target, so the value it moves is held weakly in between.
@MainActor
private final class Ticker: NSObject {
  private weak var value: SpringValue?

  init(_ value: SpringValue) {
    self.value = value
  }

  @objc func tick(_ link: CADisplayLink) {
    guard let value else { return link.invalidate() }
    value.step(from: link.timestamp, to: link.targetTimestamp)
  }
}
