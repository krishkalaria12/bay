#if DEBUG
import BayCore
import BayDesign
import SwiftUI

/// Every shared part on one screen, in both themes at once and at the usual or the largest text, to look over after a
/// change to one of them.
struct DesignGallery: View {
  @EnvironmentObject private var strings: Strings
  @Environment(\.dismiss) private var dismiss
  @State private var largest = false
  @State private var sheet: GallerySheet?

  var body: some View {
    VStack(spacing: 0) {
      HStack {
        PillButton("Done") { dismiss() }.accessibilityIdentifier("gallery-done")
        Spacer()
        PillButton(largest ? "Usual text" : "Largest text") { largest.toggle() }.accessibilityIdentifier("gallery-text")
      }
      .padding(Space.md)
      ScrollView {
        VStack(spacing: 0) {
          ForEach([ColorScheme.light, .dark], id: \.self) { scheme in
            GalleryParts(open: { sheet = $0 })
              .padding(Space.gutter)
              .background(BayColor.background)
              .environment(\.colorScheme, scheme)
          }
        }
      }
      .dynamicTypeSize(largest ? .accessibility5 : .large)
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("design-gallery")
    .baySheet(isPresented: Binding(get: { sheet != nil }, set: { if !$0 { sheet = nil } })) {
      GalleryLevels(first: sheet ?? .short) { sheet = nil }
    }
  }
}

private enum GallerySheet { case short, long }

/// The parts themselves, once for each theme.
private struct GalleryParts: View {
  @EnvironmentObject private var strings: Strings
  let open: (GallerySheet) -> Void
  @State private var on = true
  @State private var zoom = 110
  @State private var choice = "two"

  var body: some View {
    VStack(alignment: .leading, spacing: Space.md) {
      RowGroup("Rows") {
        ActionRow("Opens a page", testID: "gallery-page", icon: .settings, detail: "With a line under it", value: "Value", chevron: true) { open(.long) }
        RowDivider()
        ActionRow("Offers choices", testID: "gallery-choices", icon: .font, tint: RowTint.display, value: "Original", choice: true) { open(.short) }
        RowDivider()
        ActionRow("Turns on and off", testID: "gallery-switch", icon: .shield, badge: "Beta", toggle: on) { on.toggle() }
        RowDivider()
        ActionRow("The other way", testID: "gallery-switch-off", toggle: !on) { on.toggle() }
        RowDivider()
        ActionRow("Takes something away", testID: "gallery-danger", icon: .delete, destructive: true) { Haptics.reject() }
        RowDivider()
        ActionRow("Not now", testID: "gallery-disabled", icon: .lock, disabled: true) {}
        RowDivider()
        ControlRow(strings.t("site.zoom"), icon: .textSize) {
          ZoomControl(
            percent: zoom, usual: 100, text: strings.percent(zoom), words: strings.zoomWords(usual: 100),
            ids: ("gallery-zoom-smaller", "gallery-zoom-value", "gallery-zoom-larger")) { zoom = $0 }
        }
      }
      SectionLabel("Choices")
      ChoiceList(["one", "two", "three"].map { Choice(id: $0, label: $0.capitalized, testID: "gallery-choice-\($0)") }, selected: choice) { choice = $0 }
      SectionLabel("Buttons")
      HStack(spacing: Space.sm) {
        PillButton("Pill") {}
        PillButton("Compact", compact: true) {}
        SheetIconButton(.more, label: "More") {}
        SheetIconButton(.back, label: "Back", tone: .default) {}
      }
      SheetButton("Keep it") {}
      SheetButton("Clear everything", tone: .danger) {}
      SectionLabel("Text")
      ForEach(TextVariant.allCases, id: \.self) { BayText("\($0)", variant: $0) }
      BayText("Muted", tone: .muted)
      BayText("Accent", tone: .accent)
      BayText("Danger", tone: .danger)
      SectionLabel("Shadows")
      HStack(spacing: Space.xl) {
        card("Floating").elevation(.floating)
        card("Lifted").elevation(.lifted)
      }
      SectionLabel("Private")
      VStack(alignment: .leading, spacing: Space.sm) {
        BayText("Ink", color: PrivateColor.ink)
        BayText("Muted", color: PrivateColor.muted)
      }
      .padding(Space.lg)
      .frame(maxWidth: .infinity, alignment: .leading)
      .background(PrivateColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
      .padding(Space.md)
      .background(PrivateColor.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
      SectionLabel("Icons")
      LazyVGrid(columns: [GridItem(.adaptive(minimum: 44))], spacing: Space.sm) {
        ForEach(BayIcon.allCases, id: \.self) { BayIconView($0) }
      }
    }
  }

  private func card(_ name: String) -> some View {
    BayText(name, variant: .footnote).frame(maxWidth: .infinity, minHeight: 72)
      .background(BayColor.surface, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
  }
}

/// A sheet with levels: a short page and one longer than the screen, each a step from the other.
private struct GalleryLevels: View {
  @EnvironmentObject private var strings: Strings
  let first: GallerySheet
  let close: () -> Void
  @State private var depth = 0
  @State private var choice = "0"

  var body: some View {
    SheetLevels(depth, depth: depth) {
      let title = "Level \(depth + 1)"
      let long = (depth % 2 == 0) == (first == .long)
      PanelSheet(title: title, testID: "gallery-sheet", words: strings.sheetWords(title), onClose: close, onBack: depth == 0 ? nil : { depth -= 1 }) {
        VStack(spacing: Space.md) {
          RowGroup { ActionRow("One level in", testID: "gallery-in", icon: .forward, chevron: true) { depth += 1 } }
          ChoiceList(
            (0..<(long ? 30 : 3)).map { Choice(id: "\($0)", label: "Choice \($0 + 1)", testID: "gallery-sheet-choice-\($0)") }, selected: choice
          ) { choice = $0 }
        }
      }
    }
  }
}
#endif
