import BayCore
import BayDesign
import SwiftUI
import UIKit

/// A screen of Settings.
enum SettingsPlace: Hashable {
  case index
  case page(SettingsPage)
}

/// The phone's own navigation over Settings' pages: large titles that shrink into the header, and a swipe from the edge
/// that goes back. SwiftUI's can't be driven by a path before iOS 16, so this drives UIKit's.
struct SettingsNavigation: UIViewControllerRepresentable {
  /// The screens, the first at the root, and what each is called.
  let places: [SettingsPlace]
  let titles: [String]
  /// The round button at the start of the header: on the root one that closes Settings, or none; ‹ on the rest.
  let onClose: (() -> Void)?
  let closeLabel: String
  let backLabel: String
  /// The swipe left only this many screens.
  let onPopped: (Int) -> Void
  let screen: (SettingsPlace) -> AnyView
  /// Read so that the titles are fitted again when the text size changes.
  @Environment(\.dynamicTypeSize) private var textSize

  func makeCoordinator() -> SettingsNavigator { SettingsNavigator() }

  func makeUIViewController(context: Context) -> UINavigationController {
    let nav = UINavigationController()
    nav.navigationBar.prefersLargeTitles = true
    if #unavailable(iOS 26) {
      let resting = UINavigationBarAppearance()
      resting.configureWithTransparentBackground()
      let scrolled = UINavigationBarAppearance()
      scrolled.configureWithDefaultBackground()
      nav.navigationBar.scrollEdgeAppearance = resting
      nav.navigationBar.standardAppearance = scrolled
    }
    nav.delegate = context.coordinator
    return nav
  }

  func updateUIViewController(_ nav: UINavigationController, context: Context) {
    let navigator = context.coordinator
    navigator.onPopped = onPopped
    navigator.show(places, in: nav) { place in
      let controller = UIHostingController(rootView: screen(place))
      controller.view.backgroundColor = UIColor(BayColor.background)
      return controller
    }
    for (index, controller) in nav.viewControllers.enumerated() where index < titles.count {
      controller.title = titles[index]
      controller.navigationItem.leftBarButtonItem = button(at: index, controller, nav)
      navigator.fitTitle(of: controller, in: nav)
    }
  }

  /// Bay's own ‹, in the language chosen in Bay: the system's follows the phone's.
  private func button(at index: Int, _ controller: UIViewController, _ nav: UINavigationController) -> UIBarButtonItem? {
    let root = index == 0
    // The system would put its own beside it.
    controller.navigationItem.hidesBackButton = true
    guard !root || onClose != nil else { return nil }
    let item = controller.navigationItem.leftBarButtonItem ?? UIBarButtonItem()
    let action = UIAction(image: UIImage(systemName: (root ? BayIcon.close : .back).symbol)) { [weak nav] _ in
      if root { onClose?() } else { nav?.popViewController(animated: true) }
    }
    item.primaryAction = action
    item.tintColor = UIColor(BayColor.foreground)
    item.accessibilityLabel = root ? closeLabel : backLabel
    item.accessibilityIdentifier = root ? "settings-screen-close" : "settings-screen-back"
    return item
  }
}

/// Keeps UIKit's stack and Settings' list of pages the same, whichever changed.
@MainActor
final class SettingsNavigator: NSObject, UINavigationControllerDelegate, UIGestureRecognizerDelegate {
  var onPopped: (Int) -> Void = { _ in }
  private var shown: [SettingsPlace] = []
  private weak var nav: UINavigationController?

  /// UIKit makes its swipes along with its view, and drops the one from the edge along with its own back button.
  private func take(_ nav: UINavigationController) {
    guard self.nav == nil else { return }
    self.nav = nav
    nav.interactivePopGestureRecognizer?.delegate = self
    nav.interactivePopGestureRecognizer?.isEnabled = true
    // Only from the edge: from anywhere it would take the wallpaper's wheel and slider with it.
    if #available(iOS 26, *) { nav.interactiveContentPopGestureRecognizer?.isEnabled = false }
  }

  func show(_ places: [SettingsPlace], in nav: UINavigationController, make: (SettingsPlace) -> UIViewController) {
    guard places != shown else { return }
    let kept = zip(places, shown).prefix { $0 == $1 }.count
    let controllers = nav.viewControllers.prefix(kept) + places.dropFirst(kept).map(make)
    for (index, controller) in controllers.enumerated() { controller.navigationItem.largeTitleDisplayMode = index == 0 ? .automatic : .always }
    // A new root is another page beside the index, not a step further in.
    let steps = kept > 0
    shown = places
    nav.setViewControllers(Array(controllers), animated: steps && nav.viewIfLoaded?.window != nil && !UIAccessibility.isReduceMotionEnabled)
  }

  /// A large title stays on one line and would lose its end: one too long for the screen is set smaller instead.
  func fitTitle(of controller: UIViewController, in nav: UINavigationController) {
    let room = nav.view.bounds.width - 2 * Space.xl
    guard room > 0, let title = controller.title else { return }
    let style = UIFontDescriptor.preferredFontDescriptor(withTextStyle: .largeTitle)
    let font = UIFont(descriptor: style.withSymbolicTraits(.traitBold) ?? style, size: 0)
    let width = (title as NSString).size(withAttributes: [.font: font]).width
    let resting = UINavigationBarAppearance()
    resting.configureWithTransparentBackground()
    resting.largeTitleTextAttributes = [.font: font.withSize(font.pointSize * min(1, room / width))]
    controller.navigationItem.scrollEdgeAppearance = resting
  }

  func navigationController(_ nav: UINavigationController, willShow controller: UIViewController, animated: Bool) {
    fitTitle(of: controller, in: nav)
  }

  func navigationController(_ nav: UINavigationController, didShow controller: UIViewController, animated: Bool) {
    take(nav)
    let count = nav.viewControllers.count
    guard count < shown.count else { return }
    shown = Array(shown.prefix(count))
    onPopped(count)
  }

  func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
    guard let nav else { return false }
    return nav.viewControllers.count > 1 && nav.transitionCoordinator == nil
  }
}
