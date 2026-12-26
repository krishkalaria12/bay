import BayDesign
import SwiftUI

/// Search on its way between the bar and the keyboard: three springs, each stepped with the screen. SwiftUI's own
/// animations leave the text field and the rows with held menus to UIKit, which moves them apart from the rest.
@MainActor
final class SearchMotion: ObservableObject {
  /// 0 as the bar's address pill, 1 as the field.
  let grown = SpringValue(0, nearEnough: 0.002)
  /// How far the keyboard has brought it up over the home indicator's room.
  let risen = SpringValue(0)
  /// How far a finger has pulled it down.
  let pulled = SpringValue(0)

  func grow(_ up: Bool, reduced: Bool) {
    let target: CGFloat = up ? 1 : 0
    // With reduced motion it only fades, where it will be.
    if reduced { grown.set(1) } else { grown.spring(to: target, up ? Motion.open : Motion.settle) }
    pulled.spring(to: 0, Motion.settle)
  }

  func stand(on keyboard: KeyboardRise, over safeBottom: CGFloat) {
    risen.spring(to: max(0, keyboard.height - safeBottom), keyboard.spring)
  }
}

/// Stands the sheet on the keyboard, less what a finger pulls it down.
struct SearchRise: ViewModifier {
  @ObservedObject var grown: SpringValue
  @ObservedObject var risen: SpringValue
  @ObservedObject var pulled: SpringValue
  /// How much lower the bar's pill sits than the field over no keyboard.
  let lower: CGFloat

  init(_ motion: SearchMotion, lower: CGFloat) {
    grown = motion.grown
    risen = motion.risen
    pulled = motion.pulled
    self.lower = lower
  }

  func body(content: Content) -> some View {
    content.offset(y: pulled.value - risen.value + lower * (1 - grown.value))
  }
}

/// Widens the field from the bar's pill, which has a button on one or both sides.
struct SearchWiden: ViewModifier {
  @ObservedObject var grown: SpringValue
  let trailingButton: Bool

  private static let besideButton = BarSize.margin + BarSize.button + BarSize.gap

  func body(content: Content) -> some View {
    content
      .padding(.leading, side(from: Self.besideButton))
      .padding(.trailing, side(from: trailingButton ? Self.besideButton : BarSize.margin))
  }

  private func side(from rest: CGFloat) -> CGFloat { rest + (Space.lg - rest) * grown.value }
}
