import BayCore
import BayDesign
import SwiftUI

extension Strings {
  /// The words a sheet's chrome needs, for a sheet titled `title`.
  func sheetWords(_ title: String) -> SheetWords {
    SheetWords(close: t("sheet.close", ["title": title]), back: t("sheet.back"), selected: t("sheet.selected"))
  }

  /// The zoom control's words where it changes one site's zoom; the percentage goes back to Bay's own.
  func zoomWords(usual: Int) -> ZoomWords {
    ZoomWords(smaller: t("site.zoom.out"), larger: t("site.zoom.in"), reset: t("site.zoom.reset", ["size": "\(usual)"]))
  }
}

/// Everything about a space in one sheet, as the desktop's space settings: its name, its colour, its emoji (from the
/// desktop's set, which it syncs as), its place in the bar, and deleting it with what it kept.
struct SpaceEditPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let space: BrowserSpace
  @State private var name: String
  @State private var confirmingDelete = false

  init(browser: BrowserModel, space: BrowserSpace) {
    self.browser = browser
    self.space = space
    _name = State(initialValue: space.name)
  }

  var body: some View {
    let shownName = spaceName(space, strings)
    let title = strings.t("space.edit.title", ["name": shownName])
    let index = app.spaces.firstIndex { $0.id == space.id } ?? 0
    let personal = space.id == "personal"
    PanelSheet(title: title, testID: "space-edit", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      SpaceLook(
        name: $name, color: space.color, icon: space.icon, onNamed: saveName, onColor: { browser.setSpaceColor(space.id, $0) },
        onIcon: { browser.setSpaceIcon(space.id, $0) })

      VStack(spacing: Space.lg) {
        RowGroup(strings.t("space.edit.order")) {
          ActionRow(strings.t("space.edit.moveLeft"), testID: "space-edit-move-left", icon: .back, disabled: index <= 0) {
            browser.moveSpace(space.id, by: -1)
          }
          RowDivider()
          ActionRow(strings.t("space.edit.moveRight"), testID: "space-edit-move-right", icon: .forward, disabled: index >= app.spaces.count - 1) {
            browser.moveSpace(space.id, by: 1)
          }
        }
        if !browser.inPrivate { SpaceTransfer(spaceID: space.id) }
        if let toast = browser.toast, toast.editor == .spaceEdit {
          ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id)
        }
        RowGroup {
          ActionRow(
            strings.t("space.edit.delete", ["name": shownName]), testID: "space-edit-delete", icon: .delete,
            detail: personal ? strings.t("space.edit.delete.personal") : strings.t("space.edit.delete.detail"), destructive: true,
            disabled: personal || app.spaces.count < 2
          ) { confirmingDelete = true }
        }
      }
      .padding(.top, Space.sm)
    }
    .alert(strings.t("space.edit.delete.title", ["name": shownName]), isPresented: $confirmingDelete) {
      Button(strings.t("space.edit.delete.cancel"), role: .cancel) {}
      Button(strings.t("space.edit.delete.action"), role: .destructive) { browser.deleteSpace(space.id) }
    } message: {
      Text(verbatim: strings.t("space.edit.delete.message"))
    }
  }

  private func saveName() {
    let trimmed = name.trimmingCharacters(in: .whitespaces)
    if !trimmed.isEmpty, trimmed != space.name { browser.renameSpace(space.id, trimmed) } else { name = space.name }
  }
}

/// A first-run tip: a card above the bar, with a ring round the control it means. It stays until "Got it", until the
/// control is used, or for a while.
struct TipCard: View {
  @EnvironmentObject private var strings: Strings
  let title: String
  let body_: String
  let onDone: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: Space.xs) {
      BayText(title, variant: .headline).accessibilityAddTraits(.isHeader)
      BayText(body_, variant: .subhead, tone: .muted)
      HStack {
        Spacer()
        Button(action: onDone) {
          BayText(strings.t("tip.gotIt"), variant: .subhead, weight: .semibold, color: BayColor.accentForeground)
            .padding(.horizontal, Space.lg)
            .padding(.vertical, Space.sm)
            .background(BayColor.accentFill, in: Capsule())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityIdentifier("tip-done")
      }
      .padding(.top, Space.sm)
    }
    .padding(Space.lg)
    .baySurface(radius: Radius.card)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("tip-capsule")
    .onAppear { UIAccessibility.post(notification: .announcement, argument: "\(title). \(body_)") }
  }
}

/// A new space, with a name, a colour and an icon ready that no other space has. The keyboard waits for a tap on the name.
struct SpaceNewPanel: View {
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  @State private var space: BrowserSpace

  init(browser: BrowserModel) {
    self.browser = browser
    _space = State(initialValue: browser.suggestSpace())
  }

  var body: some View {
    let title = strings.t("tabsMenu.newSpace")
    let name = space.name.trimmingCharacters(in: .whitespaces)
    PanelSheet(title: title, testID: "space-new", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      SpaceLook(
        name: $space.name, color: space.color, icon: space.icon, onNamed: {}, onColor: { space.color = $0 }, onIcon: { space.icon = $0 })
      Button {
        var made = space
        made.name = name
        browser.createSpace(made)
      } label: {
        BayText(strings.t("spaces.create"), weight: .semibold, color: BayColor.accentForeground)
          .frame(maxWidth: .infinity, minHeight: BarSize.height)
          .background(BayColor.accentFill, in: Capsule())
          .contentShape(Capsule())
      }
      .buttonStyle(.pressFeedback)
      .disabled(name.isEmpty)
      .opacity(name.isEmpty ? 0.4 : 1)
      .padding(.top, Space.lg)
      .accessibilityIdentifier("space-new-create")
    }
  }
}

/// What tells a space from the others: its name, its colour and its emoji.
private struct SpaceLook: View {
  @EnvironmentObject private var strings: Strings
  @Environment(\.dynamicTypeSize) private var sizeCategory
  @Binding var name: String
  let color: SpaceColor
  let icon: String?
  let onNamed: () -> Void
  let onColor: (SpaceColor) -> Void
  let onIcon: (String) -> Void

  private static let emoji = spaceEmoji()
  private static let colors = spaceColors()
  /// The longest name a space has.
  private static let nameLength = 40

  var body: some View {
    SectionLabel(strings.t("space.edit.name"))
    TextField(strings.t("space.edit.name"), text: $name)
      .font(TextVariant.body.font(sizeCategory: sizeCategory))
      .submitLabel(.done)
      .onSubmit(onNamed)
      .onChange(of: name) { if $0.count > Self.nameLength { name = String($0.prefix(Self.nameLength)) } }
      .padding(.horizontal, Space.lg)
      .padding(.vertical, 10)
      .background(BayColor.fill, in: Capsule())
      .accessibilityIdentifier("space-edit-name")

    SectionLabel(strings.t("space.edit.color"))
    HStack(spacing: 0) {
      ForEach(Self.colors, id: \.self) { choice in
        let chosen = choice == color
        Button { onColor(choice) } label: {
          Circle().fill(spaceColor(choice)).frame(width: 28, height: 28)
            .frame(width: 40, height: 40)
            .overlay(Circle().stroke(chosen ? spaceColor(choice) : .clear, lineWidth: 2))
            .frame(maxWidth: .infinity, minHeight: BarSize.target)
            .contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("space.color.\(choice)")))
        .accessibilityAddTraits(chosen ? .isSelected : [])
        .accessibilityIdentifier("space-edit-color-\(choice)")
      }
    }

    SectionLabel(strings.t("space.edit.icon"))
    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: Space.xs), count: 7), spacing: Space.xs) {
      ForEach(Array(Self.emoji.enumerated()), id: \.offset) { at, emoji in
        let chosen = emoji == icon
        Button { onIcon(emoji) } label: {
          Text(verbatim: emoji).font(.system(size: 24))
            .frame(maxWidth: .infinity)
            .aspectRatio(1, contentMode: .fit)
            .background(chosen ? BayColor.accent.opacity(0.2) : BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: emoji))
        .accessibilityAddTraits(chosen ? .isSelected : [])
        .accessibilityIdentifier("space-icon-\(at)")
      }
    }
  }
}
