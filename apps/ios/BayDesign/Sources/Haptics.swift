import UIKit

/// Bay's haptics. A plain tap has none: the finger already knows it tapped. What it can't see gets one, such as how far
/// a swipe has to go, what a hold picked up, or what's under a finger that slides.
@MainActor
public enum Haptics {
  /// A swipe has gone far enough to count, or has come back from there; a hold has opened or picked something up.
  public static func tick() {
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
  }

  /// A swipe or a drop went through.
  public static func commit() {
    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
  }

  /// A finger slides onto the next choice; a switch turns.
  public static func selection() {
    UISelectionFeedbackGenerator().selectionChanged()
  }

  /// What was asked for can't be done.
  public static func reject() {
    UINotificationFeedbackGenerator().notificationOccurred(.error)
  }
}
