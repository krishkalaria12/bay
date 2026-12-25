import BayCore
import BayDesign
import Network
import SwiftUI

/// A page that failed to load: what happened in one sentence, and Try again in the lower third where the thumb is. One
/// that failed for want of a connection loads by itself once there is one again, or once its Wi-Fi was signed in to.
struct PageErrorView: View {
  @EnvironmentObject private var strings: Strings
  let failure: BrowserModel.PageFailure
  let retry: () -> Void
  /// The Wi-Fi's own sign-in page was opened.
  let signInOpened: () -> Void
  @StateObject private var connection = Connection()
  @State private var retries = ConnectionRetry()

  /// Clear of the bar, which stands over the page's foot.
  private static let bar = BarSize.height + BarSize.minBottom + Space.lg
  private static let buttonWidth: CGFloat = 280

  var body: some View {
    let notice = pageErrorNotice(message: failure.message, connected: connection.up ?? true)
    GeometryReader { area in
      let room = max(0, area.size.height - Self.bar)
      ScrollView {
        VStack(spacing: 0) {
          VStack(spacing: Space.md) {
            BayIconView(notice.offline ? .offline : .error, size: 40, color: BayColor.muted)
            BayText(strings.t(failure.portal ? "pageError.portal.sentence" : notice.message), variant: .headline)
              .multilineTextAlignment(.center)
              .accessibilityAddTraits(.isHeader)
              .accessibilityIdentifier("page-error-message")
          }
          .padding(Space.xl)
          // The buttons start the lower third, and the words are centred over them.
          .frame(minHeight: room * 2 / 3)
          VStack(spacing: Space.md) {
            if failure.portal { NetworkSignIn(opened: signInOpened, closed: retry) }
            SheetButton(strings.t("pageError.tryAgain"), action: retry).accessibilityIdentifier("page-error-retry")
          }
          .frame(maxWidth: Self.buttonWidth)
          .padding(.horizontal, Space.xl)
        }
        .frame(maxWidth: .infinity, minHeight: room, alignment: .top)
        .padding(.bottom, Self.bar)
      }
    }
    .background(BayColor.background)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("page-error")
    .onAppear { judge(connection.up) }
    .onChange(of: connection.up) { judge($0) }
  }

  private func judge(_ up: Bool?) {
    guard let up else { return }
    let offline = pageErrorNotice(message: failure.message, connected: up).offline
    if retries.loadsAgain(offline: offline, up: up, age: Date().timeIntervalSince(failure.at)) { retry() }
  }
}

/// Whether a failed page is tried again without being asked: only one that failed for want of a connection, once there
/// is one. It must have been gone since, or the failure be old, so that a page which fails the same way on a working
/// connection isn't loaded over and over.
struct ConnectionRetry {
  /// After this long a failure is one from while another tab showed: the connection may have come back since.
  static let stale: TimeInterval = 5
  private var wasOffline = false
  private var wasDown = false

  init() {}

  mutating func loadsAgain(offline: Bool, up: Bool, age: TimeInterval) -> Bool {
    wasOffline = wasOffline || offline
    wasDown = wasDown || !up
    return wasOffline && up && (wasDown || age > Self.stale)
  }
}

/// Whether the phone has a connection, watched only while the failed page is on screen.
@MainActor
private final class Connection: ObservableObject {
  /// Nothing until the phone has said, a moment after the watch starts: it calls every path down before that.
  @Published private(set) var up: Bool?
  private let monitor = NWPathMonitor()

  init() {
    monitor.pathUpdateHandler = { [weak self] path in
      let up = path.status == .satisfied
      MainActor.assumeIsolated {
        if let self, self.up != up { self.up = up }
      }
    }
    monitor.start(queue: .main)
  }

  deinit { monitor.cancel() }
}
