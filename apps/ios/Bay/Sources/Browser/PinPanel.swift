import BayCore
import BayDesign
import SwiftUI

/// A tab's sheet, from holding its card: how it's pinned (Off, Favorite or Pinned, with the space's folders under Pinned
/// and a new one made there), its group and pair, the space it's in, its link, closing it, and last whether it's
/// awake. The rest is behind the button at the top. Choices that change the tab here keep the sheet open, so the
/// change shows.
struct PinPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let tab: BrowserTab
  @State private var naming = false

  var body: some View {
    let title = pageTitle(title: tab.title, url: tab.url)
    let pin = browser.pinForTab(tab)
    PanelSheet(
      title: title, testID: "pin-menu", words: strings.sheetWords(title), onClose: close,
      header: AnyView(TabHeader(tab: tab, title: title)), accessory: { more }
    ) {
      pinning(pin)
      if browser.overlay == .tabs && pin == nil { joining }
      if app.spaces.count > 1 {
        section(strings.t("pin.spaces")) {
          SpaceChips(spaces: app.spaces, chosen: tab.spaceId) { id in
            guard id != tab.spaceId else { return }
            browser.moveTab(tab, to: id)
          }
        }
      }
      RowGroup {
        ActionRow(strings.t("pageMenu.copyLink"), testID: "tab-sheet-copy", icon: .link) {
          close()
          browser.copy(tab.url)
        }
        RowDivider()
        ActionRow(strings.t("pin.close"), testID: "pin-menu-close-tab", icon: .close) {
          close()
          browser.discard(tab.id)
        }
      }
      .padding(.top, Space.lg)
      if let toast = browser.toast, toast.editor == .pin {
        ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id).padding(.top, Space.lg)
      }
      awake
    }
    .modifier(TabMoveConfirmation(browser: browser, inPanel: true))
  }

  private func pinning(_ pin: PinnedSite?) -> some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      BayText(strings.t("pin.pinAs"), variant: .footnote, weight: .medium, tone: .muted)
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
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  /// The tab's group, and the pair it could make with the page showing. A new group is made from cards picked together.
  private var joining: some View {
    let own = browser.group(for: tab.id)
    return RowGroup {
      if let own {
        ActionRow(strings.t("tabGroup.remove"), testID: "tab-group-remove", icon: .minus, detail: own.title) {
          close()
          browser.ungroup([tab.id])
        }
      } else {
        ActionRow(strings.t("tabGroup.group"), testID: "tab-select-card", icon: .tabs) {
          close()
          browser.tabSelection = [tab.id]
        }
      }
      if browser.widePairs, browser.canPair(app.activeTabId, tab.id) {
        RowDivider()
        ActionRow(strings.t("tabPair.create"), testID: "tab-pair-create", icon: .desktop) {
          close()
          browser.pairTabs(app.activeTabId, tab.id)
        }
      }
    }
    .padding(.top, Space.lg)
  }

  /// What a tab is held for less often: sharing it, another one like it, its place, and whether it may sleep.
  private var more: some View {
    let tabs = browser.switcherTabs
    let index = tabs.firstIndex { $0.id == tab.id }
    let reason = browser.reason(for: tab)
    return Menu {
      Section {
        item("pageMenu.share", .share, id: "tab-sheet-share") {
          close()
          browser.share(tab.url)
        }
        item("tabSheet.duplicate", .copy, id: "tab-sheet-duplicate") {
          close()
          browser.duplicate(tab)
        }
      }
      if tabs.count > 1, let index {
        Section {
          item("pin.earlier", .back, id: "tab-earlier") {
            close()
            browser.reorderTab(tab.id, beside: tabs[index - 1].id, after: false)
          }
          .disabled(index == 0)
          item("pin.later", .forward, id: "tab-later") {
            close()
            browser.reorderTab(tab.id, beside: tabs[index + 1].id, after: true)
          }
          .disabled(index + 1 == tabs.count)
        }
      }
      Section {
        if reason == "sleeping" {
          item("tabLife.wake", .play, id: "tab-life-wake") { browser.wake(tab) }
        } else if reason == "warm" {
          item("tabLife.sleep", .dark, id: "tab-life-sleep") { browser.sleep(tab) }
        }
        item(browser.keptAwake.contains(tab.id) ? "tabLife.allowSleep" : "tabLife.keep", .shield, id: "tab-life-keep") {
          browser.toggleKeepAwake(tab)
        }
      }
    } label: {
      BayIconView(.more, size: IconSize.small).frame(width: 36, height: 36).background(BayColor.fill, in: Circle())
        .frame(width: 44, height: 44)
        .contentShape(Rectangle())
    }
    .accessibilityLabel(Text(verbatim: strings.t("bar.more")))
    .accessibilityIdentifier("tab-sheet-more")
  }

  private func item(_ words: String, _ icon: BayIcon, id: String, action: @escaping () -> Void) -> some View {
    Button(action: action) { Label(strings.t(words), systemImage: icon.symbol) }
      .accessibilityIdentifier(id)
  }

  /// Whether the tab is asleep, and what keeps it from it.
  private var awake: some View {
    let reason = browser.reason(for: tab)
    let protected = ["draft", "transfer", "call", "pip", "media", "kept"].contains(reason)
    return VStack(alignment: .leading, spacing: Space.xs) {
      BayText(strings.t("tabLife.\(reason)"), variant: .footnote, weight: .medium, tone: .muted)
        .accessibilityIdentifier("tab-life-status")
      if protected {
        BayText(strings.t("tabLife.help"), variant: .footnote, tone: .muted).fixedSize(horizontal: false, vertical: true)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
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
