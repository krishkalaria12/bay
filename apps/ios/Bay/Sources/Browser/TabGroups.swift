import BayCore
import BayDesign
import SwiftUI

struct TabGroupDraft {
  let ids: [String]
  var group: TabGroup?
}

struct TabMove {
  let ids: [String]
  let destination: BrowserSpace
}

extension BrowserTab {
  /// Whether it can be grouped, pinned and moved: Private's tabs belong to no space, and an empty tab has nothing to keep.
  var organizable: Bool { !self.private && !url.isEmpty }
  /// Whether its card can be picked. Private's can, to be closed together; nothing else is done with them.
  var pickable: Bool { self.private || organizable }
}

extension BrowserModel {
  func pinForTab(_ tab: BrowserTab) -> PinnedSite? {
    guard !tab.private else { return nil }
    return app.pins.first { app.pinTabs[$0.id] == tab.id }
  }

  func canReturnHome(_ pin: PinnedSite) -> Bool {
    guard let id = app.pinTabs[pin.id] else { return false }
    return app.tabs.contains { $0.id == id && !$0.private && $0.url != pin.url }
  }

  /// Keep activation and navigation separate so a tap can never overwrite an unfinished form.
  func returnHome(_ pin: PinnedSite) {
    guard app.pins.contains(where: { $0.id == pin.id && $0.url == pin.url }),
          canReturnHome(pin), let id = app.pinTabs[pin.id] else { return }
    // Set the destination before activation can mount a sleeping page.
    navigate(id, pin.url)
    activate(id)
    app.telemetry.browserAction(action: .pinHome, nowMs: AppModel.now())
  }

  var selectableTabs: [BrowserTab] { switcherTabs.filter(\.pickable) }

  /// Always order a batch from the live grid, never by tap order or array offsets.
  func selectedIDs(_ chosen: Set<String>) -> [String] {
    selectableTabs.compactMap { chosen.contains($0.id) ? $0.id : nil }
  }

  func toggleSelection(_ ids: [String]) {
    guard var next = tabSelection else { return }
    if next.isSuperset(of: ids) { next.subtract(ids) } else { next.formUnion(ids) }
    tabSelection = next
  }

  func group(for id: String) -> TabGroup? {
    app.tabGroups.first { $0.tabIds.contains(id) }
  }

  /// Opening a stack to inspect a change must leave that change's Undo available.
  func toggleGroup(_ group: TabGroup) {
    app.dispatch(.groupTabs(ids: group.tabIds, groupId: group.id, title: group.title,
                            color: group.color, collapsed: !group.collapsed))
  }

  func saveGroup(_ draft: TabGroupDraft, title: String, color: SpaceColor, collapsed: Bool) {
    groupDraft = nil
    let ids = selectedIDs(Set(draft.ids))
    guard !ids.isEmpty, ids.count == draft.ids.count else { return }
    if let group = draft.group, !app.tabGroups.contains(where: { $0.id == group.id }) { return }
    let action = Action.groupTabs(ids: ids, groupId: draft.group?.id ?? UUID().uuidString,
                                  title: title, color: color, collapsed: collapsed)
    if editTabs(action, strings.t("tabGroup.updated")) {
      tabSelection = nil
      app.telemetry.browserAction(action: .tabGroupEdit, nowMs: AppModel.now())
    }
  }

  func ungroup(_ ids: [String]) {
    if editTabs(.ungroupTabs(ids: ids), strings.t("tabGroup.removed")) {
      tabSelection = nil
      app.telemetry.browserAction(action: .tabGroupEdit, nowMs: AppModel.now())
    }
  }

  func pinCards(_ ids: [String], folder: String? = nil, beside: String? = nil, after: Bool = false, dropped: Bool = false) {
    let picked = Set(ids)
    let selected = selectableTabs.filter { picked.contains($0.id) }
    guard !selected.isEmpty, selected.count == ids.count else { return }
    let count = Set(selected.map(\.url)).count
    let text = count == 1 ? strings.t("toast.pinned") : strings.t("tabGroup.pinned", ["count": "\(count)"])
    let action = Action.pinTabs(ids: ids, pinIds: ids.map { _ in UUID().uuidString }, kind: .row,
                                folderId: folder, beside: beside, after: after)
    guard editTabs(action, text) else { return }
    if let folder { pinFolderToggles[folder] = true }
    tabSelection = nil
    app.telemetry.browserAction(action: dropped ? .pinDrop : .tabBatchEdit, nowMs: AppModel.now())
  }

  func shareCards(_ ids: [String]) {
    let urls = app.store.shareTabUrls(ids: ids).compactMap { URL(string: cleanUrl(url: $0)) }
    guard !urls.isEmpty else { return }
    let sheet = UIActivityViewController(activityItems: urls, applicationActivities: nil)
    if let popover = sheet.popoverPresentationController,
       let window = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap(\.windows).first(where: \.isKeyWindow) {
      popover.sourceView = window
      popover.sourceRect = CGRect(x: window.bounds.midX, y: window.bounds.maxY - window.safeAreaInsets.bottom, width: 1, height: 1)
    }
    present(sheet)
  }

  func archiveCards(_ ids: [String]) {
    let live = selectedIDs(Set(ids))
    guard !live.isEmpty else { return }
    tabSelection = nil
    closeCards(live, archive: true, text: live.count == 1 ? strings.t("toast.oneTabArchived")
      : strings.t("toast.tabsArchived", ["count": "\(live.count)"]))
    app.telemetry.browserAction(action: .tabBatchEdit, nowMs: AppModel.now())
  }

  func confirmMove(_ move: TabMove) {
    guard app.spaces.contains(where: { $0.id == move.destination.id && $0.id != app.activeSpaceId }) else { return }
    if panel == .pin { panel = nil }
    if move.ids.count == 1, let tab = app.tabs.first(where: { $0.id == move.ids.first }) {
      commitMoveTab(tab, to: move.destination.id)
    } else {
      let ids = selectedIDs(Set(move.ids))
      guard ids.count == move.ids.count,
            editTabs(.moveTabs(ids: ids, spaceId: move.destination.id),
                     strings.t("tabs.movedTo", ["space": spaceName(move.destination, strings)])) else { return }
      refreshMounted()
      app.telemetry.browserAction(action: .tabBatchEdit, nowMs: AppModel.now())
    }
    tabSelection = nil
  }
}

struct TabMoveConfirmation: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  var inPanel = false

  func body(content: Content) -> some View {
    let shown = Binding(
      get: { browser.tabMove != nil && (browser.panel == .pin) == inPanel },
      set: { if !$0, browser.tabMove != nil { browser.tabMove = nil } })
    return content.alert(strings.t("tabGroup.move"), isPresented: shown, presenting: browser.tabMove) { move in
      Button(strings.t("tabs.cancel"), role: .cancel) {}
      Button(strings.t("tabGroup.move")) {
        // Let the warning dismiss before changing the active Space and replacing its grid.
        DispatchQueue.main.async { browser.confirmMove(move) }
      }.accessibilityIdentifier("tab-move-confirm")
    } message: { move in
      let name = spaceName(move.destination, strings)
      Text(verbatim: move.ids.count > 1
        ? strings.t("tabGroup.moveConfirm", ["space": name])
        : strings.t("spaces.moveWarning", ["name": name]))
    }
  }
}

struct TabGroupEditor: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let draft: TabGroupDraft
  @State private var name: String
  @State private var color: SpaceColor

  init(browser: BrowserModel, draft: TabGroupDraft) {
    self.browser = browser
    self.draft = draft
    _name = State(initialValue: draft.group?.title ?? "")
    _color = State(initialValue: draft.group?.color ?? browser.app.spaces.first(where: { $0.id == browser.app.activeSpaceId })?.color ?? .blue)
  }

  var body: some View {
    let title = strings.t(draft.group == nil ? "tabGroup.create" : "tabGroup.edit")
    let fallback = strings.t("tabGroup.default", ["index": "\(browser.app.tabGroups.count + 1)"])
    PanelSheet(title: title, testID: "tab-group-editor", words: strings.sheetWords(title), onClose: { browser.groupDraft = nil }) {
      HStack(spacing: Space.md) {
        Image(systemName: "square.stack.fill").foregroundColor(spaceColor(color))
        TextField(fallback, text: $name)
          .submitLabel(.done)
          .onSubmit { save(fallback) }
          .accessibilityLabel(Text(verbatim: strings.t("tabGroup.name")))
          .accessibilityIdentifier("tab-group-name")
      }
      .padding(.horizontal, Space.lg).frame(minHeight: 48)
      .background(BayColor.fill, in: Capsule())
      SectionLabel(strings.t("space.edit.color"))
      HStack(spacing: Space.xs) {
        ForEach(spaceColors(), id: \.self) { choice in
          Button { color = choice } label: {
            Circle().fill(spaceColor(choice)).frame(width: 28, height: 28)
              .overlay { if color == choice { BayIconView(.check, size: IconSize.inline, color: Paint.onColor) } }
              .frame(maxWidth: .infinity, minHeight: 44)
          }
          .buttonStyle(.pressFeedback)
          .accessibilityAddTraits(color == choice ? .isSelected : [])
          .accessibilityLabel(Text(verbatim: strings.t("space.color.\(choice)")))
          .accessibilityIdentifier("tab-group-color-\(choice)")
        }
      }
      HStack {
        PillButton(strings.t("tabs.cancel")) { browser.groupDraft = nil }.accessibilityIdentifier("tab-group-cancel")
        Spacer()
        Button { save(fallback) } label: {
          BayText(strings.t("save.done"), weight: .semibold, color: BayColor.accentForeground)
            .padding(.horizontal, Space.xl).frame(minHeight: 44)
            .background(BayColor.accentFill, in: Capsule())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityIdentifier("tab-group-save")
      }
      .padding(.top, Space.lg)
    }
  }

  private func save(_ fallback: String) {
    let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
    browser.saveGroup(draft, title: trimmed.isEmpty ? fallback : String(trimmed.prefix(40)),
                      color: color, collapsed: draft.group?.collapsed ?? true)
  }
}

/// The same commands are available for a stack and a selection of individual cards.
private struct TabActions: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let ids: [String]
  var group: TabGroup?

  var body: some View {
    if ids.count == 2, browser.widePairs, browser.canPair(ids[0], ids[1]) {
      Button { browser.pairTabs(ids[0], ids[1]) } label: {
        Label(strings.t("tabPair.create"), systemImage: "rectangle.split.2x1")
      }.accessibilityIdentifier("tab-pair-create")
    }
    if let group {
      Button { browser.groupDraft = TabGroupDraft(ids: ids, group: group) } label: {
        Label(strings.t("tabGroup.edit"), systemImage: "pencil")
      }.accessibilityIdentifier("tab-group-edit")
      Button { browser.ungroup(ids) } label: {
        Label(strings.t("tabGroup.ungroup"), systemImage: "square.split.2x1")
      }.accessibilityIdentifier("tab-group-ungroup")
    } else {
      if app.tabGroups.isEmpty {
        createButton.accessibilityIdentifier("tab-selection-group")
      } else {
        Menu {
          createButton.accessibilityIdentifier("tab-group-new")
          ForEach(app.tabGroups.filter { !Set($0.tabIds).isSuperset(of: ids) }, id: \.id) { stack in
            Button(strings.t("tabGroup.addTo", ["name": stack.title])) {
              browser.saveGroup(TabGroupDraft(ids: ids, group: stack), title: stack.title, color: stack.color, collapsed: stack.collapsed)
            }.accessibilityIdentifier("tab-group-add-\(stack.id)")
          }
          if ids.contains(where: { browser.group(for: $0) != nil }) {
            Button(strings.t("tabGroup.remove")) { browser.ungroup(ids) }.accessibilityIdentifier("tab-group-remove")
          }
        } label: {
          Label(strings.t("tabGroup.group"), systemImage: "square.stack")
        }.accessibilityIdentifier("tab-selection-group")
      }
    }
    if app.spaces.count > 1 {
      Menu {
        ForEach(app.spaces.filter { $0.id != app.activeSpaceId }, id: \.id) { space in
          Button(spaceName(space, strings)) { browser.tabMove = TabMove(ids: ids, destination: space) }
            .accessibilityIdentifier("tab-move-\(space.id)")
        }
      } label: {
        Label(strings.t("tabGroup.move"), systemImage: "arrow.right.square")
      }.accessibilityIdentifier("tab-selection-move")
    }
    Menu {
      let loose = app.pins.filter { $0.kind == .row && $0.folderId == nil }
      Button(strings.t("tabGroup.last")) { browser.pinCards(ids) }
        .accessibilityIdentifier("tab-pin-last")
      if let first = loose.first {
        Button(strings.t("tabGroup.first")) { browser.pinCards(ids, beside: first.id) }
          .accessibilityIdentifier("tab-pin-first")
      }
      ForEach(loose.dropFirst(), id: \.id) { pin in
        Button(strings.t("tabGroup.before", ["name": pin.title.isEmpty ? displayUrl(url: pin.url) : pin.title])) {
          browser.pinCards(ids, beside: pin.id)
        }.accessibilityIdentifier("tab-pin-before-\(pin.id)")
      }
      ForEach(app.folders, id: \.id) { folder in
        Menu(folder.name) {
          Button(strings.t("tabGroup.last")) { browser.pinCards(ids, folder: folder.id) }
            .accessibilityIdentifier("tab-pin-folder-\(folder.id)")
          ForEach(app.pins.filter { $0.folderId == folder.id }, id: \.id) { pin in
            Button(strings.t("tabGroup.before", ["name": pin.title.isEmpty ? displayUrl(url: pin.url) : pin.title])) {
              browser.pinCards(ids, folder: folder.id, beside: pin.id)
            }.accessibilityIdentifier("tab-pin-before-\(pin.id)")
          }
        }
      }
    } label: {
      Label(strings.t("pin.pinAs"), systemImage: "pin")
    }.accessibilityIdentifier("tab-selection-pin")
    Button { browser.shareCards(ids) } label: {
      Label(strings.t("pageMenu.share"), systemImage: "square.and.arrow.up")
    }.accessibilityIdentifier("tab-selection-share")
    Button(role: .destructive) { browser.archiveCards(ids) } label: {
      Label(strings.t("tabGroup.archive"), systemImage: "archivebox")
    }.accessibilityIdentifier("tab-selection-archive")
  }

  private var createButton: some View {
    Button { browser.groupDraft = TabGroupDraft(ids: ids) } label: {
      Label(strings.t("tabGroup.create"), systemImage: "square.stack")
    }.disabled(ids.count < 2)
  }
}

struct TabSelectionBar: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel

  var body: some View {
    let ids = browser.selectedIDs(browser.tabSelection ?? [])
    let all = browser.selectableTabs.map(\.id)
    HStack(spacing: Space.sm) {
      Button { browser.tabSelection = nil } label: {
        BayIconView(.close, size: IconSize.small).frame(width: 44, height: 44)
      }
      .accessibilityLabel(Text(verbatim: strings.t("tabs.cancel")))
      .accessibilityIdentifier("tab-select-cancel")
      Button { browser.tabSelection = ids.count == all.count ? [] : Set(all) } label: {
        VStack(alignment: .leading, spacing: 0) {
          BayText(strings.t("tabGroup.selected", ["count": "\(ids.count)"]), variant: .subhead, weight: .semibold)
          BayText(strings.t(ids.count == all.count ? "tabGroup.none" : "tabGroup.all"), variant: .caption, tone: .muted)
        }.lineLimit(1)
      }
      .accessibilityIdentifier("tab-selection-all")
      Spacer(minLength: 0)
      Group {
        // Private's cards can only be closed.
        if browser.inPrivate {
          Button { browser.closePrivateCards(ids) } label: { action("tabSheet.close", icon: .close) }
            .accessibilityIdentifier("tab-selection-close")
        } else {
          Menu { TabActions(browser: browser, ids: ids) } label: { action("tabGroup.menu", icon: .more) }
            .accessibilityIdentifier("tab-select-actions")
        }
      }
      .disabled(ids.isEmpty)
      .opacity(ids.isEmpty ? 0.45 : 1)
    }
    .padding(Space.xs)
    .bayCapsule()
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("tab-selection")
    .accessibilityAction(.escape) { browser.tabSelection = nil }
  }

  private func action(_ words: String, icon: BayIcon) -> some View {
    HStack(spacing: Space.xs) {
      BayText(strings.t(words), variant: .subhead, weight: .medium, color: BayColor.accentForeground)
      BayIconView(icon, size: IconSize.inline, color: BayColor.accentForeground)
    }
    .padding(.horizontal, Space.md)
    .frame(minHeight: BarSize.target)
    .background(BayColor.accentFill, in: Capsule())
  }
}

struct TabGroupStack: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let group: TabGroup
  let width: CGFloat
  let height: CGFloat
  let targeted: Bool

  var body: some View {
    let color = spaceColor(group.color)
    let members = Set(group.tabIds)
    let selected = browser.tabSelection?.isSuperset(of: members) ?? members.contains(app.activeTabId)
    let count = strings.t(group.tabIds.count == 1 ? "tabs.one" : "tabs.count", ["count": "\(group.tabIds.count)"])
    let label = strings.t(group.collapsed ? "tabGroup.expand" : "tabGroup.collapse", ["name": group.title])
    VStack(alignment: .leading, spacing: Space.xs) {
      ZStack(alignment: .topTrailing) {
        Button {
          if browser.tabSelection != nil {
            browser.toggleSelection(group.tabIds)
          } else {
            browser.toggleGroup(group)
          }
        } label: {
          VStack(alignment: .leading, spacing: Space.sm) {
            HStack {
              Image(systemName: "square.stack.fill").foregroundColor(color)
              Spacer()
            }
            .frame(minHeight: 28)
            mosaic
            BayText(group.title, variant: .callout, weight: .semibold).lineLimit(1)
          }
          .padding(Space.md)
          .frame(width: width, height: height)
          .background(color.opacity(targeted ? 0.3 : 0.12))
          .background(BayColor.surface)
          .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
          .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous)
            .stroke(targeted || selected ? BayColor.accent : color, lineWidth: targeted || selected ? 3 : 1))
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: browser.tabSelection == nil ? label : group.title))
        .accessibilityValue(Text(verbatim: count))
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("tab-group-\(group.id)")
        if browser.tabSelection == nil {
          Menu {
            TabActions(browser: browser, ids: group.tabIds, group: group)
          } label: {
            BayIconView(.more, size: IconSize.small).frame(width: 44, height: 44)
          }
          .accessibilityLabel(Text(verbatim: strings.t("tabGroup.actions", ["name": group.title])))
          .accessibilityIdentifier("tab-group-menu-\(group.id)")
        } else {
          Image(systemName: selected ? "checkmark.circle.fill" : "circle").foregroundColor(BayColor.accent)
            .frame(width: 44, height: 44).allowsHitTesting(false)
        }
      }
      HStack(spacing: Space.xs) {
        BayIconView(.chevron, size: 12, color: color).rotationEffect(.degrees(group.collapsed ? 0 : 90))
        BayText(count, variant: .caption, tone: .muted)
      }.accessibilityHidden(true)
    }
    .background(GeometryReader { proxy in
      let frame = proxy.frame(in: .global)
      Color.clear.preference(key: TabTargetFrames.self, value: [.group(group.id): frame])
        .onAppear { browser.stackFrames[group.id] = frame }
        .onChange(of: frame) { browser.stackFrames[group.id] = $0 }
        .onDisappear { browser.stackFrames[group.id] = nil }
    })
  }

  private var mosaic: some View {
    let keys = Set(group.tabIds.prefix(4))
    let members = app.tabs.filter { keys.contains($0.id) }
    return GeometryReader { proxy in
      let w = (proxy.size.width - Space.xs) / 2
      let h = max(1, (proxy.size.height - Space.xs) / 2)
      LazyVGrid(columns: [GridItem(.fixed(w), spacing: Space.xs), GridItem(.fixed(w))], spacing: Space.xs) {
        ForEach(members, id: \.id) { tab in
          Group {
            if let uri = tab.snapshot {
              FileImage(uri: uri, points: max(w, h)) { image in
                image.resizable().scaledToFill().frame(width: w, height: h, alignment: .top).clipped()
              } placeholder: { _ in SiteIcon(url: tab.url, size: 18) }
            } else {
              SiteIcon(url: tab.url, size: 18)
            }
          }
          .frame(width: w, height: h)
          .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control))
          .clipShape(RoundedRectangle(cornerRadius: Radius.control))
        }
      }
    }
    .accessibilityHidden(true)
  }
}
