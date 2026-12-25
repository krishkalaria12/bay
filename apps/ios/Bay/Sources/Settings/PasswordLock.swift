import LocalAuthentication
import UIKit

/// Asks for the phone's own lock (Face ID, Touch ID or the passcode) before a saved password is handed out. Once open it
/// stays open until Settings is opened again or Bay leaves the screen.
@MainActor
final class PasswordLock {
  private let strings: Strings
  private var open = false
  private var watch: NSObjectProtocol?

  init(strings: Strings) {
    self.strings = strings
    watch = NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.lock() }
    }
  }

  func lock() { open = false }

  func unlock(_ then: @escaping @MainActor @Sendable () -> Void) {
    if open { return then() }
    let context = LAContext()
    var problem: NSError?
    // A phone without a passcode has no lock to stand behind.
    if !context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem), problem?.code == LAError.passcodeNotSet.rawValue { return then() }
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: strings.t("settings.passwords.unlock")) { success, _ in
      Task { @MainActor [weak self] in
        guard success else { return }
        self?.open = true
        then()
      }
    }
  }
}
