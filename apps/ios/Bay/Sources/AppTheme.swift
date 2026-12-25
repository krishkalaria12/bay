import BayCore
import Combine
import UIKit

extension ThemeChoice {
  /// What a window takes on for this choice; "Match phone" hands the look back to the system.
  var interfaceStyle: UIUserInterfaceStyle {
    switch self {
    case .system: return .unspecified
    case .light: return .light
    case .dark: return .dark
    }
  }
}

/// Settings › Appearance › Theme, put on Bay's windows rather than on SwiftUI's views: sheets, the status bar, UIKit's own
/// screens and web pages (`prefers-color-scheme`) all take their look from the window they are in.
@MainActor
final class AppTheme {
  private var style: UIUserInterfaceStyle
  private var watches: Set<AnyCancellable> = []

  init(_ theme: ThemeChoice, changes: some Publisher<ThemeChoice, Never>) {
    style = theme.interfaceStyle
    // A window is told before it first draws, so Bay never opens in the phone's theme and then changes.
    NotificationCenter.default.publisher(for: UIWindow.didBecomeVisibleNotification)
      .sink { [weak self] note in
        MainActor.assumeIsolated { (note.object as? UIWindow).map { self?.dress($0) } }
      }
      .store(in: &watches)
    changes.removeDuplicates()
      .sink { [weak self] theme in MainActor.assumeIsolated { self?.show(theme.interfaceStyle) } }
      .store(in: &watches)
  }

  private func show(_ style: UIUserInterfaceStyle) {
    self.style = style
    UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).forEach(dress)
  }

  /// The keyboard's windows are the system's, which styles them after the field being typed in.
  private func dress(_ window: UIWindow) {
    guard type(of: window) == UIWindow.self else { return }
    window.overrideUserInterfaceStyle = style
  }
}
