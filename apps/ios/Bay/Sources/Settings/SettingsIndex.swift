import BayCore
import BayDesign
import SwiftUI

/// Settings' first screen: a card for each kind of page, and at its foot, where the bar is elsewhere, the search. What a
/// search finds are the pages' own rows, which work where they are, under the path to their page.
struct SettingsIndex: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var settings: SettingsModel
  /// The page stands beside it, so its row is lit.
  let wide: Bool
  @State private var query = ""
  @FocusState private var searching: Bool

  private var needle: String { query.trimmingCharacters(in: .whitespaces) }

  var body: some View {
    let context = settings.context
    ScrollView {
      VStack(alignment: .leading, spacing: Space.section) {
        if needle.isEmpty {
          ForEach(Array(settingsIndex(ctx: context).enumerated()), id: \.offset) { card($1) }
        } else {
          results(context)
        }
      }
      .padding(.horizontal, Space.gutter)
      .padding(.top, Space.sm)
      .padding(.bottom, Space.lg)
      .frame(maxWidth: BarSize.maxWidth)
      .frame(maxWidth: .infinity)
    }
    .modifier(KeyboardFollows())
    .background(BayColor.background.ignoresSafeArea())
    .safeAreaInset(edge: .bottom, spacing: 0) { searchField }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("settings-index")
  }

  private func card(_ rows: [IndexRow]) -> some View {
    SettingsCard {
      ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
        if index > 0 { RowDivider() }
        let shown = wide && (settings.stack.first ?? SettingsScreen.first) == row.page
        ActionRow(
          row.title, testID: "settings-page-\(row.id)", value: row.value, chevron: true, leading: AnyView(SettingsTileView(tile: row.tile))
        ) {
          searching = false
          settings.stack = [row.page]
        }
        .background(shown ? BayColor.accent.opacity(0.14) : .clear)
        .accessibilityAddTraits(shown ? .isSelected : [])
      }
    }
  }

  @ViewBuilder private func results(_ context: SettingsContext) -> some View {
    let groups = settingsSearch(query: needle, ctx: context)
    if groups.isEmpty {
      BayText(strings.t("settings.search.empty"), tone: .muted).frame(maxWidth: .infinity).padding(.vertical, Space.xl)
        .accessibilityIdentifier("settings-search-empty")
    } else {
      ForEach(groups, id: \.id) { group in
        VStack(alignment: .leading, spacing: 0) {
          if group.pages.isEmpty {
            if !group.title.isEmpty { SectionLabel(group.title, inset: true) }
          } else {
            path(group)
          }
          SettingsCard {
            ForEach(Array(group.results.enumerated()), id: \.element.row.id) { index, found in
              if index > 0 { RowDivider() }
              SettingsRowView(row: found.row, found: found.option, searched: true) { action in
                settings.found()
                settings.perform(action)
              } tap: {
                searching = false
                settings.use(found, in: group.pages)
              }
            }
          }
        }
      }
      .accessibilityElement(children: .contain)
      .accessibilityIdentifier("settings-search-results")
    }
  }

  /// "Privacy › What’s sent": opens the page with the row found there lit.
  private func path(_ group: SettingsResultGroup) -> some View {
    Button {
      searching = false
      settings.show(group.pages, lighting: group.results.first?.row.id ?? "")
    } label: {
      BayText(group.title, variant: .footnote, weight: .semibold, tone: .accent)
        .multilineTextAlignment(.leading)
        .padding(.horizontal, Space.lg)
        .frame(minHeight: BarSize.target)
        .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityIdentifier("settings-path-\(group.id)")
  }

  private var searchField: some View {
    HStack(spacing: Space.sm) {
      BayIconView(.search, size: IconSize.small, color: BayColor.muted)
      TextField(strings.t("settings.search.placeholder"), text: $query)
        .fieldFont()
        .focused($searching)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.search)
        .accessibilityIdentifier("settings-search-field")
      if !query.isEmpty {
        Button { query = "" } label: {
          BayIconView(.close, size: IconSize.small, color: BayColor.muted).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("settings.search.clear")))
        .accessibilityIdentifier("settings-search-clear")
      }
    }
    .padding(.leading, Space.lg)
    .padding(.trailing, query.isEmpty ? Space.lg : 0)
    .frame(minHeight: BarSize.height)
    .contentShape(Capsule())
    .onTapGesture { searching = true }
    .bayCapsule()
    .elevation(.floating)
    .frame(maxWidth: BarSize.maxWidth)
    .padding(.horizontal, BarSize.margin)
    .padding(.top, Space.sm)
    .padding(.bottom, searching ? Space.sm : BarSize.bottom)
  }
}

/// A page's tile on the index: a white glyph on its colour, or Bay's own mark.
struct SettingsTileView: View {
  let tile: SettingsTile

  private static let size: CGFloat = 29

  var body: some View {
    if tile.icon == "mark" {
      BayMark(size: Self.size)
    } else {
      RowTile(BayIcon(name: tile.icon) ?? .settings, tint: tile.tint.map(hexColor) ?? BayColor.muted)
    }
  }
}

/// Bay's own icon at a row's size.
struct BayMark: View {
  let size: CGFloat

  var body: some View {
    // A loose file, which `Image(_:)` by name doesn't find.
    Image(uiImage: UIImage(named: "bay-mark") ?? UIImage()).resizable().frame(width: size, height: size)
      .clipShape(RoundedRectangle(cornerRadius: size * 0.27, style: .continuous))
      .accessibilityIgnoresInvertColors()
      .accessibilityHidden(true)
  }
}

/// A colour written as `#RRGGBB`.
func hexColor(_ hex: String) -> Color {
  let value = UInt32(hex.dropFirst(), radix: 16) ?? 0
  return Color(RGBA(Double((value >> 16) & 255), Double((value >> 8) & 255), Double(value & 255)))
}
