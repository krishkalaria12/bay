import BayDesign
import UIKit

/// The keyboard coming, going or changing height: how much of the screen's foot it takes, and the movement it does it
/// with. A view that stands on it by the safe area has its text field and held rows arrive apart from the rest, since
/// the system moves those itself.
struct KeyboardRise {
  /// From the screen's bottom edge; 0 with none, or one floating over the page.
  let height: CGFloat
  let spring: BaySpring

  /// The keyboard moves on a spring without a bounce, whose response is this much of the time UIKit says it takes.
  private static let response = 0.696

  @MainActor
  init?(_ note: Notification) {
    guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
          let window = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap(\.windows).first(where: \.isKeyWindow)
    else { return nil }
    let frame = window.convert(end, from: window.screen.coordinateSpace)
    height = Self.height(of: frame, in: window.bounds)
    let duration = note.userInfo?[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double ?? 0
    spring = BaySpring(response: max(0.01, duration * Self.response), dampingRatio: 1)
  }

  /// A keyboard narrower than the window floats, and one below it is on its way out.
  static func height(of keyboard: CGRect, in window: CGRect) -> CGFloat {
    guard keyboard.width >= window.width else { return 0 }
    return max(0, window.maxY - keyboard.minY)
  }
}
