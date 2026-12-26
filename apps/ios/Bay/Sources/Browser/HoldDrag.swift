import SwiftUI
import UIKit

/// Where a finger that held is now, in the window, and how far it has come since.
struct HeldFinger {
  let location: CGPoint
  let translation: CGSize
}

extension View {
  /// Hold a row or a card of a list, then carry it. SwiftUI's own hold and drag keeps the list from scrolling under a
  /// finger that starts on it, so this one listens beside the list's scrolling: whichever comes first has the finger.
  /// `onChanged` hears nil as the hold begins. A hold that is taken away ends `isActive` without `onEnded`.
  func holdDrag(
    after seconds: Double, isActive: Binding<Bool>, enabled: Bool = true, onChanged: @escaping (HeldFinger?) -> Void,
    onEnded: @escaping () -> Void = {}
  ) -> some View {
    background(HoldDrag(seconds: seconds, isActive: isActive, enabled: enabled, onChanged: onChanged, onEnded: onEnded).accessibilityHidden(true))
  }
}

private struct HoldDrag: UIViewRepresentable {
  let seconds: Double
  @Binding var isActive: Bool
  let enabled: Bool
  let onChanged: (HeldFinger?) -> Void
  let onEnded: () -> Void

  func makeUIView(context: Context) -> Place { Place(hold: self) }

  func updateUIView(_ place: Place, context: Context) { place.hold = self }

  /// Stands where the row does. The list has the recognizer, as touches on what SwiftUI draws never come here.
  final class Place: UIView, UIGestureRecognizerDelegate {
    var hold: HoldDrag { didSet { press.isEnabled = hold.enabled } }
    private lazy var press = UILongPressGestureRecognizer(target: self, action: #selector(pressed))
    private var start = CGPoint.zero

    init(hold: HoldDrag) {
      self.hold = hold
      super.init(frame: .zero)
      isUserInteractionEnabled = false
      press.minimumPressDuration = hold.seconds
      press.isEnabled = hold.enabled
      press.delegate = self
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
      super.didMoveToWindow()
      press.view?.removeGestureRecognizer(press)
      guard window != nil else { return }
      sequence(first: self as UIView, next: \.superview).first { $0 is UIScrollView }?.addGestureRecognizer(press)
    }

    func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
      bounds.contains(touch.location(in: self))
    }

    /// The row's own tap goes on beside it, or it would keep the hold from ever beginning. The scrolling doesn't, of the
    /// list or of the sheet it's in.
    func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
      !(other is UIPanGestureRecognizer)
    }

    @objc private func pressed() {
      let point = press.location(in: nil)
      switch press.state {
      case .began:
        start = point
        hold.isActive = true
        hold.onChanged(nil)
      case .changed:
        hold.onChanged(HeldFinger(location: point, translation: CGSize(width: point.x - start.x, height: point.y - start.y)))
      case .ended:
        hold.onEnded()
        hold.isActive = false
      default:
        hold.isActive = false
      }
    }
  }
}
