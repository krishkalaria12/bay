import BayCore
import BayDesign
import SafariServices
import SwiftUI

/// iOS has no public Wi-Fi sign-in intent. Open Apple's hotspot landing page in a
/// separate Safari sheet only on a tap. No failing URL, portal-provided link or Bay
/// web view is handed over. Closing the sheet loads the failed page again.
struct NetworkSignIn: View {
  @EnvironmentObject private var strings: Strings
  @State private var presented = false
  let opened: () -> Void
  let closed: () -> Void

  var body: some View {
    SheetButton(strings.t("pageError.portal.open")) {
      guard !presented else { return }
      presented = true
      opened()
    }
    .accessibilityIdentifier("page-error-sign-in")
    .sheet(isPresented: $presented, onDismiss: closed) { SignInSheet().ignoresSafeArea() }
  }
}

private struct SignInSheet: UIViewControllerRepresentable {
  func makeUIViewController(context: Context) -> SFSafariViewController {
    SFSafariViewController(url: URL(string: "http://captive.apple.com/hotspot-detect.html")!)
  }

  func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}
