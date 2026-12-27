import AppIntents
import UIKit

/// Only the app owns the intent. Its input never travels through a URL, shared file or defaults.
@available(iOS 16.0, *)
struct LookupTextIntent: AppIntent {
  static let title: LocalizedStringResource = "Look up text"
  static let openAppWhenRun = true
  static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

  @Parameter(title: "Phrase") var phrase: String?

  @MainActor func perform() async throws -> some IntentResult {
    LookupInbox.shared.arrive(phrase)
    return .result()
  }
}

/// A nil parameter is a real invocation. Consume it before calling out, even if the receiver changes.
@MainActor
final class LookupInbox {
  static let shared = LookupInbox()
  private var pending: String?
  var waiting: Bool { pending != nil }
  var receiver: ((String) -> Void)? { didSet { deliver() } }

  func arrive(_ phrase: String?) {
    pending = phrase ?? ""
    deliver()
  }

  private func deliver() {
    guard let receiver, let text = pending else { return }
    pending = nil
    receiver(text)
  }
}

enum LookupDelivery: Equatable {
  case preservePrivate, blocked, draft(String)

  static func decide(_ phrase: String, privateShowing: Bool, protectedData: Bool) -> Self {
    guard !privateShowing else { return .preservePrivate }
    guard protectedData else { return .blocked }
    return .draft(phrase.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "" : phrase)
  }
}

extension BrowserModel {
  func presentLookup(_ text: String) -> Bool {
    switch LookupDelivery.decide(text, privateShowing: protectingPrivateInput,
                                 protectedData: UIApplication.shared.isProtectedDataAvailable) {
    case .preservePrivate:
      return false
    case .blocked:
      app.telemetry.featureOutcome("lookup_intent_result", "blocked")
      return false
    case .draft(let phrase):
      panel = nil
      drawerOpen = false
      link = nil
      searchDraft = nil
      search(inNewTab: true, draft: phrase, fromShortcut: true)
      app.telemetry.featureOutcome("lookup_intent_result", phrase.isEmpty ? "empty" : "presented")
      return true
    }
  }
}
