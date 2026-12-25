import BayCore
import BayDesign
import SwiftUI

/// Everything Settings asks in a sheet, one at a time; a question about what was picked slides in over it.
struct SettingsSheets: ViewModifier {
  @ObservedObject var settings: SettingsModel
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel

  func body(content: Content) -> some View {
    content.baySheet(
      isPresented: Binding(get: { settings.sheet != nil }, set: { if !$0 { settings.sheet = nil } }), onClosed: settings.sheetClosed
    ) {
      if let sheet = settings.sheet {
        SheetLevels(sheet.id, depth: sheet.asks ? 1 : 0) { page(sheet) }
          .environmentObject(strings)
          .environmentObject(app)
      }
    }
  }

  @ViewBuilder private func page(_ sheet: SettingsSheet) -> some View {
    let close = { settings.sheet = nil }
    switch sheet {
    case .choices(let row): ChoicesSheet(row: row, choose: settings.perform, close: close)
    case .actions(let row): ActionsSheet(row: row, tap: { settings.tap($0) }, close: close)
    case .confirm(let confirm, let action):
      ConfirmSheet(confirm: confirm, onConfirm: { settings.performAfterSheet(action) }, onCancel: close)
    case .preferences(let review): PreferenceReviewSheet(settings: settings, review: review, close: close)
    case .site(let site): SiteShortcutSheet(site: site, close: close)
    }
  }
}

extension SettingsSheet {
  fileprivate var asks: Bool { if case .confirm = self { return true } else { return false } }
}

/// The choices of a row, with what each is drawn as: a font in itself, the zoom over a page's text. A choice closes the
/// sheet; the zoom stays, to be tried.
private struct ChoicesSheet: View {
  @EnvironmentObject private var strings: Strings
  let row: SettingsRow
  let choose: (SettingsAction) -> Void
  let close: () -> Void

  var body: some View {
    PanelSheet(title: row.label, testID: "\(row.testId)-sheet", words: strings.sheetWords(row.label), onClose: close) {
      if case .choices(let options, let custom, let preview, let note) = row.kind {
        if preview == .zoom {
          ZoomChoice(options: options, choose: choose)
        } else {
          ChoiceList(options.map { choice($0, preview) }, selected: options.first(where: \.selected)?.id) { id in
            if let option = options.first(where: { $0.id == id }) { choose(option.action) }
            close()
          }
        }
        if let custom {
          CustomChoiceField(custom: custom) {
            choose($0)
            close()
          }
        }
        // The zoom's page says it already.
        if let note, preview != .zoom {
          BayText(note, variant: .footnote, tone: .muted).padding(.horizontal, Space.lg).padding(.top, Space.sm)
        }
      }
    }
  }

  private func choice(_ option: SettingsOption, _ preview: ChoicePreview) -> Choice {
    var font: Font?
    if preview == .font, let site = siteFonts().first(where: { "\($0)" == option.id }) { font = SiteFonts.font(site, size: TextVariant.body.size) }
    return Choice(id: option.id, label: option.label, detail: option.detail, testID: option.testId, font: font)
  }
}

/// The page zoom, a tenth at a time, over a page's text at that zoom.
private struct ZoomChoice: View {
  @EnvironmentObject private var strings: Strings
  let options: [SettingsOption]
  let choose: (SettingsAction) -> Void
  @State private var percent = 100

  var body: some View {
    let scale = CGFloat(percent) / 100
    VStack(spacing: Space.lg) {
      VStack(alignment: .leading, spacing: Space.xs) {
        Text(verbatim: "example.com").font(.system(size: 13 * scale)).foregroundColor(BayColor.muted)
        Text(verbatim: strings.t("settings.zoom.previewTitle")).font(.system(size: 20 * scale, weight: .semibold))
        Text(verbatim: strings.t("settings.zoom.previewBody")).font(.system(size: 16 * scale))
      }
      .foregroundColor(BayColor.foreground)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(Space.lg)
      .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
      ZoomControl(
        percent: percent, usual: 100, text: strings.percent(percent),
        words: ZoomWords(smaller: strings.t("settings.zoom.out"), larger: strings.t("settings.zoom.in"), reset: strings.t("settings.zoom.reset")),
        ids: ("text-size-smaller", "text-size-value", "text-size-larger")
      ) { next in
        percent = next
        if let option = options.first(where: { $0.id == "\(next)" }) { choose(option.action) }
      }
    }
    .onAppear { percent = options.first(where: \.selected).flatMap { Int($0.id) } ?? 100 }
  }
}

/// A choice typed in, under the ones on the list: a search engine's address.
private struct CustomChoiceField: View {
  let custom: CustomChoice
  let choose: (SettingsAction) -> Void
  @State private var typed = ""

  var body: some View {
    let action = customEngineAction(typed: typed)
    VStack(alignment: .leading, spacing: Space.sm) {
      SectionLabel(custom.label, inset: true)
      HStack(spacing: Space.sm) {
        TextField("https://example.com/search?q=%s", text: $typed)
          .fieldFont()
          .keyboardType(.URL)
          .textInputAutocapitalization(.never)
          .disableAutocorrection(true)
          .submitLabel(.done)
          .onSubmit { action.map(choose) }
          .accessibilityLabel(Text(verbatim: custom.label))
          .accessibilityIdentifier(custom.testId)
        if custom.selected { BayIconView(.tick, size: IconSize.row, color: BayColor.accent) }
      }
      .padding(.horizontal, Space.lg)
      .frame(minHeight: Row.height)
      .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
      BayText(custom.note, variant: .footnote, tone: .muted).padding(.horizontal, Space.lg)
      SheetButton(custom.action) { action.map(choose) }
        .disabled(action == nil)
        .opacity(action == nil ? 0.4 : 1)
        .accessibilityIdentifier("\(custom.testId)-use")
    }
    .onAppear { typed = custom.text }
  }
}

/// What can be done with a row: a saved sign-in to copy or delete, the ways to report a problem.
private struct ActionsSheet: View {
  @EnvironmentObject private var strings: Strings
  let row: SettingsRow
  let tap: (SheetAction) -> Void
  let close: () -> Void

  var body: some View {
    PanelSheet(title: row.label, testID: "\(row.testId)-sheet", words: strings.sheetWords(row.label), onClose: close) {
      if case .sheet(let actions) = row.kind {
        RowGroup {
          ForEach(Array(actions.enumerated()), id: \.element.id) { index, action in
            if index > 0 { RowDivider() }
            ActionRow(action.label, testID: action.testId, icon: BayIcon(name: action.icon), detail: action.detail, destructive: action.danger) { tap(action) }
          }
        }
      }
    }
  }
}
