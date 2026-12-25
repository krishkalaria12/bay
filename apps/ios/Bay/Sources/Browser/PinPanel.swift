import BayCore
import BayDesign
import SwiftUI

/// A tab's sheet, from holding its card, in the page menu's look: the tab's site and address on top; Share, Copy
/// link, Duplicate and Close as tiles; the space it's in (another chip moves it there); and how it's pinned, Off,
/// Essential or Pinned, with the space's folders under Pinned and a new one made there. Choices here keep the sheet
/// open, so the change shows; the tiles and moving the tab close it.
struct PinPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let tab: BrowserTab
  @State private var naming = false

  var body: some View {
    let title = tab.title.isEmpty ? displayUrl(url: tab.url) : tab.title
    let pin = browser.pinForTab(tab)
    PanelSheet(
      title: title, testID: "pin-menu", words: strings.sheetWords(title), onClose: close,
      header: AnyView(TabHeader(tab: tab, title: title))
    ) {
      HStack(spacing: Space.sm) {
        MenuTile(id: "tab-sheet-share", icon: .share, label: strings.t("pageMenu.share")) {
          close()
          browser.share(tab.url)
        }
        MenuTile(id: "tab-sheet-copy", icon: .link, label: strings.t("pageMenu.copyLink")) {
          close()
          browser.copy(tab.url)
        }
        MenuTile(id: "tab-sheet-duplicate", icon: .copy, label: strings.t("tabSheet.duplicate")) {
          close()
          browser.duplicate(tab)
        }
        MenuTile(id: "pin-menu-close-tab", icon: .close, label: strings.t("tabSheet.close"), accessibilityLabel: strings.t("pin.close")) {
          close()
          browser.archive(tab.id)
        }
      }
      if browser.overlay == .tabs && pin == nil {
        RowGroup {
          ActionRow(strings.t("tabGroup.select"), testID: "tab-select-card", icon: .check) {
            close()
            browser.tabSelection = [tab.id]
          }
          if browser.group(for: tab.id) != nil {
            RowDivider()
            ActionRow(strings.t("tabGroup.remove"), testID: "tab-group-remove", icon: .minus) {
              close()
              browser.ungroup([tab.id])
            }
          }
        }
        .padding(.top, Space.lg)
      }
      if !tab.url.isEmpty { lifecycle }
      if app.spaces.count > 1 {
        section(strings.t("pin.spaces")) {
          SpaceChips(spaces: app.spaces, chosen: tab.spaceId) { id in
            guard id != tab.spaceId else { return }
            browser.moveTab(tab, to: id)
          }
        }
      }
      section(strings.t("pin.pinAs")) {
        PinKindPicker(kind: pin?.kind) { kind in
          browser.setPin(tab, kind: kind, folderId: kind == .row ? pin?.folderId : nil)
        }
        if pin?.kind == .row {
          BayText(strings.t("pin.folder"), variant: .footnote, weight: .medium, tone: .muted).padding(.top, Space.sm)
          if naming {
            // A folder named here takes the tab straight in.
            FolderNameField(name: "", placeholder: strings.t("tabs.folderName")) { name in
              naming = false
              guard let name else { return }
              browser.setPin(tab, kind: .row, folderId: browser.newFolder(name))
            }
          } else {
            folderChips(chosen: pin?.folderId)
          }
        }
      }
      if let toast = browser.toast, toast.editor == .pin {
        ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id)
      }
      let tabs = browser.switcherTabs
      if tabs.count > 1, let index = tabs.firstIndex(where: { $0.id == tab.id }) {
        RowGroup(strings.t("pin.position")) {
          ActionRow(strings.t("pin.earlier"), testID: "tab-earlier", icon: .back, disabled: index == 0) {
            guard index > 0 else { return }
            close()
            browser.reorderTab(tab.id, beside: tabs[index - 1].id, after: false)
          }
          RowDivider()
          ActionRow(strings.t("pin.later"), testID: "tab-later", icon: .forward, disabled: index + 1 == tabs.count) {
            guard index + 1 < tabs.count else { return }
            close()
            browser.reorderTab(tab.id, beside: tabs[index + 1].id, after: true)
          }
        }
        .padding(.top, Space.lg)
      }
    }
    .modifier(TabMoveConfirmation(browser: browser, inPanel: true))
  }

  private var lifecycle: some View {
    let reason = browser.reason(for: tab)
    let kept = browser.keptAwake.contains(tab.id)
    let protected = ["draft", "transfer", "call", "pip", "media", "kept"].contains(reason)
    return VStack(alignment: .leading, spacing: Space.sm) {
      HStack {
        BayText(strings.t("tabLife.\(reason)"), variant: .footnote, weight: .medium, tone: .muted)
          .accessibilityIdentifier("tab-life-status")
        Spacer()
        if protected {
          BayText(strings.t("tabLife.protected"), variant: .footnote, tone: .muted)
        }
      }
      RowGroup {
        if reason == "sleeping" {
          ActionRow(strings.t("tabLife.wake"), testID: "tab-life-wake", icon: .play) { browser.wake(tab) }
          RowDivider()
        } else if reason == "warm" {
          ActionRow(strings.t("tabLife.sleep"), testID: "tab-life-sleep", icon: .dark) { browser.sleep(tab) }
          RowDivider()
        }
        ActionRow(strings.t(kept ? "tabLife.allowSleep" : "tabLife.keep"), testID: "tab-life-keep", icon: .shield) {
          browser.toggleKeepAwake(tab)
        }
      }
      if kept || protected {
        BayText(strings.t("tabLife.help"), variant: .footnote, tone: .muted).fixedSize(horizontal: false, vertical: true)
      }
    }
    .padding(.top, Space.lg)
  }

  private func close() {
    browser.panel = nil
  }

  /// A group with a small heading over it.
  private func section<Content: View>(_ heading: String, @ViewBuilder content: () -> Content) -> some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      BayText(heading, variant: .footnote, weight: .medium, tone: .muted)
      content()
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(.top, Space.lg)
  }

  /// None and the space's folders as chips, the one the pin is in filled, and a + for a new folder.
  private func folderChips(chosen: String?) -> some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: Space.sm) {
        chip(strings.t("pin.noFolder"), icon: nil, selected: chosen == nil, id: "pin-menu-folder-none") {
          browser.setPin(tab, kind: .row, folderId: nil)
        }
        ForEach(app.folders, id: \.id) { folder in
          chip(folder.name, icon: .folder, selected: chosen == folder.id, id: "pin-menu-folder-\(folder.id)") {
            browser.setPin(tab, kind: .row, folderId: folder.id)
          }
        }
        Button {
          naming = true
        } label: {
          BayIconView(.add, size: IconSize.small, color: BayColor.muted).frame(width: 36, height: 36).background(BayColor.fill, in: Circle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("tabs.newFolder")))
        .accessibilityIdentifier("pin-menu-new-folder")
      }
    }
  }

  private func chip(_ label: String, icon: BayIcon?, selected: Bool, id: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      HStack(spacing: Space.xs) {
        if let icon { BayIconView(icon, size: IconSize.inline, color: selected ? BayColor.accentForeground : BayColor.foreground) }
        BayText(label, variant: .subhead, weight: .medium, color: selected ? BayColor.accentForeground : BayColor.foreground).lineLimit(1)
      }
      .padding(.horizontal, Space.md)
      .frame(height: 36)
      .background(selected ? BayColor.accentFill : BayColor.fill, in: Capsule())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityAddTraits(selected ? .isSelected : [])
    .accessibilityIdentifier(id)
  }
}

/// The tab's site icon, title and address, where the page menu shows its address.
private struct TabHeader: View {
  let tab: BrowserTab
  let title: String

  var body: some View {
    HStack(spacing: Space.md) {
      SiteIcon(url: tab.url, size: 32)
      VStack(alignment: .leading, spacing: 2) {
        BayText(title, variant: .headline, weight: .semibold).lineLimit(1)
        BayText(displayUrl(url: tab.url), variant: .footnote, tone: .muted).lineLimit(1).truncationMode(.middle)
      }
    }
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.isHeader)
  }
}

/// Off, Essential or Pinned in one control, the way the tab is pinned now filled.
private struct PinKindPicker: View {
  @EnvironmentObject private var strings: Strings
  let kind: PinKind?
  let choose: (PinKind?) -> Void

  var body: some View {
    HStack(spacing: 2) {
      segment(strings.t("pin.off"), nil, id: "pin-menu-off")
      segment(strings.t("pin.essentialShort"), .essential, id: "pin-menu-essential")
      segment(strings.t("pin.pinned"), .row, id: "pin-menu-row")
    }
    .padding(3)
    .background(BayColor.fill, in: Capsule())
    .animation(Motion.settle.animation, value: kind)
  }

  private func segment(_ label: String, _ value: PinKind?, id: String) -> some View {
    let selected = kind == value
    return Button {
      choose(value)
    } label: {
      BayText(label, variant: .subhead, weight: selected ? .semibold : .medium).lineLimit(1)
        .frame(maxWidth: .infinity, minHeight: 36)
        .background(selected ? BayColor.surface : .clear, in: Capsule())
        .elevation(.floating, shown: selected)
        .contentShape(Capsule())
    }
    .buttonStyle(.plain)
    .accessibilityAddTraits(selected ? .isSelected : [])
    .accessibilityIdentifier(id)
  }
}

extension PinBadge {
  @MainActor func spoken(_ name: String, _ strings: Strings) -> String {
    guard let label else { return name }
    return label.isEmpty
      ? strings.t("pin.new", ["name": name])
      : strings.t("pin.count", ["name": name, "count": label])
  }
}

struct PinUnread: View {
  let badge: PinBadge?

  @ViewBuilder var body: some View {
    if let label = badge?.label {
      if label.isEmpty {
        Circle().fill(BayColor.accentFill).frame(width: 10, height: 10)
          .accessibilityHidden(true)
      } else {
        Text(verbatim: label)
          .font(.caption2.weight(.bold).monospacedDigit())
          .foregroundColor(BayColor.accentForeground)
          .padding(.horizontal, 5)
          .frame(minWidth: 19, minHeight: 19)
          .background(BayColor.accentFill, in: Capsule())
          .accessibilityHidden(true)
      }
    }
  }
}

/// A read-only view of the store. Only choosing a page is allowed to mount a tab.
struct FolderPreviewSheet<Actions: View>: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let folderId: String
  let title: String
  let bookmarks: Bool
  let close: () -> Void
  let select: (FolderPreviewItem) -> Void
  @ViewBuilder let actions: () -> Actions

  var body: some View {
    let items = app.store.folderPreview(spaceId: app.activeSpaceId, folderId: folderId, bookmarks: bookmarks)
    PanelSheet(
      title: title, testID: "folder-preview", words: strings.sheetWords(title), onClose: close,
      accessory: {
        Menu(content: actions) {
          BayIconView(.more, size: IconSize.small).frame(width: 36, height: 36).background(BayColor.fill, in: Circle())
        }
        .accessibilityLabel(Text(verbatim: strings.t("bar.more")))
        .accessibilityIdentifier("folder-preview-menu")
      }
    ) {
      if items.isEmpty {
        BayText(strings.t("folder.empty"), variant: .callout, tone: .muted)
          .frame(maxWidth: .infinity).padding(.vertical, Space.xl)
      }
      ForEach(Array(items.enumerated()), id: \.offset) { index, item in
        let name = item.title.isEmpty ? siteName(url: item.url) : item.title
        let path = item.location.isEmpty ? displayUrl(url: item.url) : item.location + " · " + siteName(url: item.url)
        Button {
          close()
          select(item)
        } label: {
          HStack(spacing: Space.md) {
            SiteIcon(url: item.url, size: 28)
            VStack(alignment: .leading, spacing: 2) {
              BayText(name, variant: .callout, weight: .medium).lineLimit(1)
              BayText(path, variant: .footnote, tone: .muted).lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 0)
            if item.tabId == app.activeTabId { BayIconView(.tick, size: IconSize.inline, color: BayColor.accent) }
          }
          .frame(minHeight: 56).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: "\(name), \(path)"))
        .accessibilityIdentifier("folder-preview-item-\(index)")
      }
    }
    .onAppear {
      if browser.activeTab?.private != true {
        app.telemetry.browserAction(action: .folderPreview, nowMs: AppModel.now())
      }
    }
  }
}
