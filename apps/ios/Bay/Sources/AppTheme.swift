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
/// screens and web pages (`prefers-color-scheme`) all take their look from the window they are in. Private is dark in
/// every theme.
@MainActor
final class AppTheme {
  private var chosen: UIUserInterfaceStyle
  private var night = false
  private var watches: Set<AnyCancellable> = []

  init(_ theme: ThemeChoice, changes: some Publisher<ThemeChoice, Never>, night: some Publisher<Bool, Never>) {
    chosen = theme.interfaceStyle
    // A window is told before it first draws, so Bay never opens in the phone's theme and then changes.
    NotificationCenter.default.publisher(for: UIWindow.didBecomeVisibleNotification)
      .sink { [weak self] note in
        MainActor.assumeIsolated { (note.object as? UIWindow).map { self?.dress($0) } }
      }
      .store(in: &watches)
    changes.removeDuplicates()
      .sink { [weak self] theme in
        MainActor.assumeIsolated {
          self?.chosen = theme.interfaceStyle
          self?.dressAll()
        }
      }
      .store(in: &watches)
    night.removeDuplicates()
      .sink { [weak self] night in
        MainActor.assumeIsolated {
          self?.night = night
          self?.dressAll()
        }
      }
      .store(in: &watches)
  }

  private func dressAll() {
    UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).forEach(dress)
  }

  /// The keyboard's windows are the system's, which styles them after the field being typed in.
  private func dress(_ window: UIWindow) {
    guard type(of: window) == UIWindow.self else { return }
    window.overrideUserInterfaceStyle = night ? .dark : chosen
  }
}
