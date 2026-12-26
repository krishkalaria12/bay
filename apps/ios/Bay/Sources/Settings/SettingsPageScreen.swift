import BayCore
import BayDesign
import SwiftUI

/// A page as the core wrote it: a line on what it holds, its cards of rows, and what it draws itself.
struct SettingsPageScreen: View {
  /// Its strings and preferences, so a change there redraws the rows.
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var settings: SettingsModel
  let page: SettingsPage

  /// How long a row a search found stays lit, and what the page takes to slide in.
  private static let lightTime: UInt64 = 1_400_000_000
  private static let slideTime: UInt64 = 350_000_000

  var body: some View {
    let view = settingsPage(page: page, ctx: settings.context)
    ScrollViewReader { reader in
      ScrollView {
        VStack(alignment: .leading, spacing: Space.section) {
          if let blurb = view.blurb {
            BayText(blurb, variant: .subhead, tone: .muted)
          }
          ForEach(view.sections, id: \.id) { SettingsSectionView(settings: settings, section: $0) }
          if view.drawn { DrawnBody(settings: settings, page: page) }
        }
        .padding(.horizontal, Space.gutter)
        .padding(.top, Space.xs)
        .padding(.bottom, Space.xxl)
        .frame(maxWidth: BarSize.maxWidth)
        .frame(maxWidth: .infinity)
      }
      .modifier(KeyboardFollows())
      .task(id: settings.lit) {
        guard let lit = settings.lit, view.sections.contains(where: { $0.rows.contains { $0.id == lit } }) else { return }
        try? await Task.sleep(nanoseconds: Self.slideTime)
        withAnimation(Motion.settle.animation) { reader.scrollTo(lit, anchor: .center) }
        try? await Task.sleep(nanoseconds: Self.lightTime)
        if settings.lit == lit { settings.lit = nil }
      }
    }
    .background(BayColor.background.ignoresSafeArea())
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("settings-screen-\(page)")
  }
}

/// A section: its title, the card of rows, and the words under it.
private struct SettingsSectionView: View {
  @ObservedObject var settings: SettingsModel
  let section: SettingsSection

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      if let title = section.title {
        BayText(title, variant: .footnote, weight: .semibold, tone: .muted)
          .padding(.horizontal, Space.lg)
          .accessibilityAddTraits(.isHeader)
      }
      if !section.rows.isEmpty {
        SettingsCard {
          ForEach(Array(section.rows.enumerated()), id: \.element.id) { index, row in
            if index > 0 { RowDivider() }
            SettingsRowView(row: row, lit: settings.lit == row.id, choose: settings.perform) { settings.tap(row) }.id(row.id)
          }
        }
      }
      if let footer = section.footer {
        BayText(footer, variant: .footnote, tone: .muted).padding(.horizontal, Space.lg)
          .accessibilityIdentifier(section.footerTestId ?? "")
      }
    }
  }
}

/// One row as the core wrote it, on its page and among what a search finds. What stands at its end says what a tap does:
/// a chevron opens a page, two small arrows a sheet of choices, a switch turns, and with none of them it acts.
struct SettingsRowView: View {
  let row: SettingsRow
  /// The choice inside it that a search found, as its second line.
  var found: String?
  /// It stands among what a search found.
  var searched = false
  var lit = false
  /// Follows one of the row's own choices, where they are drawn in the row.
  let choose: (SettingsAction) -> Void
  let tap: () -> Void

  var body: some View {
    Group {
      if case .choices(let options, _, .theme, _) = row.kind {
        ThemeChoices(row: row, options: options, titled: searched, choose: choose)
      } else if case .info = row.kind {
        // Nothing to press.
        line.allowsHitTesting(false).accessibilityRemoveTraits(.isButton)
      } else {
        line
      }
    }
    .background(BayColor.accent.opacity(lit ? 0.14 : 0).animation(Motion.tint, value: lit))
  }

  private var line: some View {
    ActionRow(
      row.label, testID: row.testId, icon: BayIcon(name: row.icon), detail: found ?? row.detail, detailLines: nil, value: row.value, chevron: chevron, choice: choice,
      toggle: toggle, destructive: row.danger, disabled: row.disabled && row.status != .busy, progress: progress,
      leading: row.icon == "mark" ? AnyView(BayMark(size: IconSize.control)) : nil, action: tap)
  }

  private var chevron: Bool { if case .page = row.kind { return true } else { return false } }
  private var choice: Bool { if case .choices = row.kind { return true } else { return false } }
  private var toggle: Bool? { if case .toggle(let on, _, _) = row.kind { return on } else { return nil } }

  private var progress: RowProgress? {
    switch row.status {
    case .busy: return .busy
    case .done: return .done
    case .failed: return .failed
    case nil: return nil
    }
  }
}
