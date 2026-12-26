import BayCore
import BayDesign
import SwiftUI

/// Ignores what comes right after a sheet opens: the second tap of a double tap on the row that opened it.
struct ConfirmGuard {
  static let delay: TimeInterval = 0.5
  private var opened: Date?

  mutating func open(at now: Date = Date()) {
    opened = now
  }

  func accepts(at now: Date = Date()) -> Bool {
    opened.map { now.timeIntervalSince($0) >= Self.delay } ?? false
  }
}

/// Asks before a Settings row does what can't be taken back: what will be lost, then the button that goes ahead with the
/// one that keeps things as they are under it, nearest the thumb.
struct ConfirmSheet: View {
  @EnvironmentObject private var strings: Strings
  let confirm: SettingsConfirm
  let onConfirm: () -> Void
  let onCancel: () -> Void
  @State private var guarding = ConfirmGuard()

  var body: some View {
    PanelSheet(
      title: confirm.title, testID: "\(confirm.id)-sheet", words: strings.sheetWords(confirm.title), onClose: onCancel,
      header: AnyView(heading)
    ) {
      BayText(confirm.detail, tone: .muted)
        .accessibilityIdentifier("\(confirm.id)-detail")
      VStack(spacing: Space.sm) {
        SheetButton(confirm.action, tone: .danger) {
          if guarding.accepts() { onConfirm() }
        }
        .accessibilityIdentifier("\(confirm.id)-confirm")
        SheetButton(confirm.cancel, action: onCancel)
          .accessibilityIdentifier("\(confirm.id)-cancel")
      }
      .padding(.top, Space.section)
    }
    .onAppear { guarding.open() }
  }

  /// The question on as many lines as it takes, where a sheet's own title has one.
  private var heading: some View {
    BayText(confirm.title, variant: .title)
      .fixedSize(horizontal: false, vertical: true)
      .padding(.top, Space.sm)
      .accessibilityAddTraits(.isHeader)
  }
}
