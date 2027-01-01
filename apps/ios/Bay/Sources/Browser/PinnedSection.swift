import BayCore
import BayDesign
import SwiftUI

/// Keep the space's folder order (including empty folders) and the pin order within each folder.
struct PinnedRows {
  let loose: [PinnedSite]
  let folders: [(index: Int, folder: BrowserFolder, rows: [PinnedSite])]

  init(_ rows: [PinnedSite], folders: [BrowserFolder]) {
    // For a handful of folders, filtering costs less than hashing every pin's folder ID.
    if folders.count <= 10 {
      loose = rows.filter { $0.folderId == nil }
      self.folders = folders.enumerated().map { index, folder in
        (index, folder, rows.filter { $0.folderId == folder.id })
      }
    } else {
      let grouped = Dictionary(grouping: rows, by: \.folderId)
      loose = grouped[nil] ?? []
      self.folders = folders.enumerated().map { index, folder in
        (index, folder, grouped[folder.id] ?? [])
      }
    }
  }
}

/// What the space keeps above its tabs: the tiles of its Essentials, and its pinned rows and folders with the drags
/// that order them.
extension TabSwitcher {
  private func pinTitle(_ pin: PinnedSite) -> String {
    let title = app.pinBadges[pin.id]?.title ?? pin.title
    return title.isEmpty ? displayUrl(url: pin.url) : title
  }

  private func badgeAction(_ pin: PinnedSite) -> String {
    strings.t(app.pinBadges[pin.id]?.hidden == true ? "pin.showUnread" : "pin.hideUnread")
  }

  private func toggleBadge(_ pin: PinnedSite) {
    browser.changeSiteSetting(for: pin) { $0.hideUnread.toggle() }
  }

  func essentialTiles(_ pins: [PinnedSite], width: CGFloat) -> some View {
    return LazyVGrid(columns: Array(repeating: GridItem(.fixed(width), spacing: Self.gap), count: Self.essentialColumns), spacing: Self.gap) {
      ForEach(Array(pins.enumerated()), id: \.element.id) { index, pin in
        let active = app.pinTabs[pin.id] == app.activeTabId
        let badge = app.pinBadges[pin.id]
        let name = pinTitle(pin)
        SiteIcon(url: pin.url, size: 30)
          .frame(width: width, height: 64)
          .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
          .overlay(
            RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).stroke(active ? BayColor.accent : .clear, lineWidth: 2))
          .contentShape(Rectangle())
          .overlay(alignment: .topTrailing) { PinUnread(badge: badge).padding(5) }
          .onTapGesture {
            if pinActions == nil { browser.openPin(pin) }
          }
          .simultaneousGesture(LongPressGesture().onEnded { _ in
            Haptics.tick()
            pinActions = pin
          })
          .accessibilityElement()
          .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
          .accessibilityLabel(Text(verbatim: badge?.spoken(name, strings) ?? name))
          .accessibilityHint(Text(verbatim: strings.t("pin.holdHint")))
          .accessibilityAction(.default) { browser.openPin(pin) }
          .accessibilityAction(named: Text(verbatim: strings.t("pin.unpin"))) { unpin(pin) }
          .accessibilityAction(named: Text(verbatim: badgeAction(pin))) { toggleBadge(pin) }
          .modifier(PinHomeAction(browser: browser, pin: pin))
          .accessibilityIdentifier("tab-essential-\(index)")
      }
    }
  }

  /// The pinned rows, loose ones first and then the folders, under "Pinned" with a + for a new folder. Holding a row
  /// lifts it to drag into a folder, out of one (onto "Pinned"), or beside another; let go where it was, its actions
  /// are offered. Holding a folder previews it.
  func pinnedRows(_ rows: [PinnedSite]) -> some View {
    let activeID = app.activeTabId
    let folders = app.folders
    let pins = PinnedRows(rows, folders: folders)
    let visible =
      pins.loose.map(\.id)
      + pins.folders.flatMap { _, folder, inside in
        isOpen(folder.id, inside, activeID) ? inside.map(\.id) : []
      }
    return VStack(alignment: .leading, spacing: 2) {
      HStack(spacing: Space.sm) {
        BayText(strings.t(cardDrag.source == nil ? "tabs.pinned" : "tabGroup.drop"), variant: .footnote, weight: .medium, tone: .overWallpaper)
        Spacer(minLength: 0)
        Button {
          naming = .new
        } label: {
          BayIconView(.add, size: IconSize.inline, color: BayColor.muted).frame(width: 44, height: 32).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("tabs.newFolder")))
        .accessibilityIdentifier("tab-pinned-new-folder")
      }
      .padding(.leading, Space.sm)
      .background(dropWash(pinTarget == "top" || cardDrag.target == .top))
      .tabTarget(.top)
      .overlay(alignment: .bottom) { insertionLine(cardDrag.target == .top) }
      .background(frame("top"))
      ForEach(pins.loose, id: \.id) { row in pinRow(row, indent: false, visible: visible) }
      ForEach(pins.folders, id: \.folder.id) { index, folder, inside in
        let open = isOpen(folder.id, inside, activeID)
        if naming == .rename(folder.id) {
          FolderNameField(name: folder.name, placeholder: strings.t("tabs.folderName")) { name in
            naming = nil
            if let name, name != folder.name { browser.renameFolder(folder.id, name) }
          }
        } else {
          folderRow(at: index, in: folders, count: inside.count, open: open)
            .id("folder-" + folder.id)
            .background(GeometryReader { proxy in
              Color.clear.preference(key: FolderFrames.self, value: [folder.id: proxy.frame(in: .named("switcher-viewport"))])
            })
        }
        if open {
          ForEach(inside, id: \.id) { row in pinRow(row, indent: true, visible: visible) }
        }
      }
      if naming == .new {
        FolderNameField(name: "", placeholder: strings.t("tabs.folderName")) { name in
          naming = nil
          if let name { browser.newFolder(name) }
        }
      }
    }
  }

  /// A folder being dragged shows closed, so only its row moves.
  private func isOpen(_ id: String, _ inside: [PinnedSite], _ activeID: String) -> Bool {
    draggingFolder != id && (browser.pinFolderToggles[id] ?? inside.contains { app.pinTabs[$0.id] == activeID })
  }

  /// A pinned folder: a row that opens to show the pinned rows in it, as the desktop's Pinned folders do.
  private func folderRow(at index: Int, in folders: [BrowserFolder], count: Int, open: Bool)
    -> some View
  {
    let folder = folders[index]
    let lifted = draggingFolder == folder.id
    return HStack(spacing: Space.md) {
      BayIconView(.folder, size: IconSize.small)
      BayText(folder.name, variant: .callout).lineLimit(1)
      Spacer(minLength: 0)
      BayText(count == 0 ? "" : "\(count)", variant: .footnote, tone: .overWallpaper)
      BayIconView(.chevron, size: IconSize.inline, color: BayColor.muted).rotationEffect(.degrees(open ? 90 : 0))
    }
    .padding(.horizontal, Space.sm)
    .frame(minHeight: 40)
    .background(dropWash(pinTarget == "folder:\(folder.id)" || folderTarget == folder.id || cardDrag.target == .folder(folder.id)))
    .tabTarget(.folder(folder.id))
    // Solid while it's carried, so the row it passes over doesn't show through.
    .background(lifted ? BayColor.surface : .clear, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
    .scaleEffect(lifted ? 1.03 : 1)
    .elevation(.lifted, shown: lifted)
    .contentShape(Rectangle())
    .background(frame("folder:\(folder.id)"))
    .offset(y: lifted ? folderLift : 0)
    .zIndex(lifted ? 1 : 0)
    .onTapGesture {
      guard heldRow != folder.id, draggingFolder == nil else { return }
      withAnimation(.easeOut(duration: Motion.tap)) { browser.pinFolderToggles[folder.id] = !open }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(.isButton)
    .accessibilityLabel(Text(verbatim: folder.name))
    .accessibilityValue(Text(verbatim: open ? "expanded" : "collapsed"))
    .accessibilityAction(.default) { browser.pinFolderToggles[folder.id] = !open }
    .accessibilityAction(named: Text(verbatim: strings.t("folder.preview"))) { previewFolder(folder, open: open) }
    .accessibilityAction(named: Text(verbatim: strings.t("tabs.renameFolder"))) { naming = .rename(folder.id) }
    .accessibilityAction(named: Text(verbatim: strings.t("tabs.deleteFolder"))) { browser.deleteFolder(folder.id) }
    .modifier(FolderOrderActions(folders: folders, index: index, browser: browser))
    .accessibilityIdentifier("tab-folder-\(folder.id)")
    .holdDrag(after: 0.4, isActive: $holdingPin, onChanged: { carryFolder(folder, $0) }, onEnded: { dropFolder(folder, open: open) })
  }

  private func previewFolder(_ folder: BrowserFolder, open: Bool) {
    browser.pinFolderToggles[folder.id] = open
    if let frame = folderFrames.rects[folder.id] {
      previewAnchor = min(1, max(0, frame.minY / max(1, viewportHeight - frame.height)))
    }
    folderActions = folder
  }

  /// Holding a folder: moved, it lifts and follows the finger and lands before or after the folder it's let go on;
  /// let go where it was, its preview opens.
  private func carryFolder(_ folder: BrowserFolder, _ finger: HeldFinger?) {
    heldRow = folder.id
    guard let finger else {
      Haptics.tick()
      return
    }
    if draggingFolder == nil, abs(finger.translation.height) > 8 {
      draggingFolder = folder.id
    }
    guard draggingFolder == folder.id else { return }
    folderLift = finger.translation.height
    let over = pinFrames.rects.first { key, frame in
      key.hasPrefix("folder:") && key != "folder:\(folder.id)" && frame.minY <= finger.location.y && finger.location.y < frame.maxY
    }.map { String($0.key.dropFirst("folder:".count)) }
    if over != folderTarget {
      folderTarget = over
      if over != nil { Haptics.selection() }
    }
  }

  private func dropFolder(_ folder: BrowserFolder, open: Bool) {
    guard draggingFolder == folder.id else {
      previewFolder(folder, open: open)
      return
    }
    if let target = folderTarget {
      Haptics.commit()
      let from = app.folders.firstIndex { $0.id == folder.id } ?? 0
      let to = app.folders.firstIndex { $0.id == target } ?? 0
      browser.moveFolder(folder.id, beside: target, after: from < to)
    }
    withAnimation(Motion.settle.animation) {
      folderLift = 0
      draggingFolder = nil
      folderTarget = nil
    }
  }

  private func pinRow(_ row: PinnedSite, indent: Bool, visible: [String]) -> some View {
    let active = app.pinTabs[row.id] == app.activeTabId
    let badge = app.pinBadges[row.id]
    let name = pinTitle(row)
    let lifted = draggingPin == row.id
    return HStack(spacing: Space.md) {
      SiteIcon(url: row.url, size: 20)
      BayText(name, variant: .callout, weight: active ? .semibold : .regular)
        .lineLimit(1)
      Spacer(minLength: 0)
      PinUnread(badge: badge)
    }
    .padding(.leading, indent ? Space.xl + Space.sm : Space.sm)
    .padding(.trailing, Space.sm)
    .frame(minHeight: 40)
    .background(
      pinTarget == "pin:\(row.id)" ? BayColor.accent.opacity(0.25) : lifted ? BayColor.surface : active ? BayColor.fill : .clear,
      in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    )
    .scaleEffect(lifted ? 1.03 : 1)
    .elevation(.lifted, shown: lifted)
    .contentShape(Rectangle())
    .background(frame("pin:\(row.id)"))
    .tabTarget(.pin(row.id))
    .overlay(alignment: cardDrag.after ? .bottom : .top) {
      insertionLine(cardDrag.target == .pin(row.id)).padding(.leading, indent ? Space.xl : 0)
    }
    .offset(y: lifted ? pinLift : 0)
    .zIndex(lifted ? 1 : 0)
    .onTapGesture {
      guard heldRow != row.id, draggingPin == nil, pinActions == nil else { return }
      browser.openPin(row)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
    .accessibilityLabel(Text(verbatim: badge?.spoken(name, strings) ?? name))
    .accessibilityHint(Text(verbatim: strings.t("pin.holdHint")))
    .accessibilityAction(.default) { browser.openPin(row) }
    .accessibilityAction(named: Text(verbatim: strings.t("pin.unpin"))) { unpin(row) }
    .accessibilityAction(named: Text(verbatim: badgeAction(row))) { toggleBadge(row) }
    .modifier(PinHomeAction(browser: browser, pin: row))
    .accessibilityIdentifier("tab-pinned-\(row.id)")
    .holdDrag(after: 0.4, isActive: $holdingPin, onChanged: { carryPin(row, $0) }, onEnded: { dropPin(row, visible: visible) })
  }

  private func carryPin(_ row: PinnedSite, _ finger: HeldFinger?) {
    heldRow = row.id
    guard let finger else {
      Haptics.tick()
      return
    }
    if draggingPin == nil, abs(finger.translation.height) > 8 {
      draggingPin = row.id
    }
    guard draggingPin == row.id else { return }
    pinLift = finger.translation.height
    let card = browser.cardFrames.values.contains { $0.contains(finger.location) }
    let over = card ? "unpin" : pinFrames.rects.first { $0.key != "pin:\(row.id)" && $0.value.contains(finger.location) }?.key
    if over != pinTarget {
      pinTarget = over
      if over != nil { Haptics.selection() }
    }
  }

  private func dropPin(_ row: PinnedSite, visible: [String]) {
    guard draggingPin == row.id else {
      pinActions = row
      return
    }
    if let pinTarget {
      Haptics.commit()
      drop(row, on: pinTarget, visible: visible)
    }
    finishPinDrag()
  }

  func finishPinDrag() {
    withAnimation(reduceMotion ? nil : Motion.settle.animation) {
      pinLift = 0
      draggingPin = nil
      pinTarget = nil
    }
  }

  /// A dragged pinned row let go over `target`: onto "Pinned" it comes out of its folder, onto a folder it goes in,
  /// onto another row it goes beside it, in that row's folder (after it when dragged down to it).
  private func drop(_ row: PinnedSite, on target: String, visible: [String]) {
    if target == "unpin" {
      browser.unpin(row)
    } else if target == "top" {
      browser.movePin(row, kind: .row, folderId: nil)
    } else if target.hasPrefix("folder:") {
      let id = String(target.dropFirst("folder:".count))
      browser.movePin(row, kind: .row, folderId: id)
      browser.pinFolderToggles[id] = true
    } else if target.hasPrefix("pin:") {
      let id = String(target.dropFirst("pin:".count))
      guard let beside = app.pins.first(where: { $0.id == id }) else { return }
      let after = (visible.firstIndex(of: row.id) ?? 0) < (visible.firstIndex(of: id) ?? 0)
      browser.movePin(row, kind: .row, folderId: beside.folderId, beside: id, after: after)
    }
  }

  /// The wash on what a dragged row would land on.
  func dropWash(_ on: Bool) -> some View {
    RoundedRectangle(cornerRadius: Radius.control, style: .continuous).fill(BayColor.accent.opacity(on ? 0.25 : 0))
  }

  /// Reports where a pinned row, folder or the heading sits, for a dragged row to find what it's over.
  func frame(_ key: String) -> some View {
    GeometryReader { proxy in Color.clear.preference(key: PinFrames.self, value: [key: proxy.frame(in: .global)]) }
  }

  @ViewBuilder func insertionLine(_ visible: Bool) -> some View {
    if visible {
      Capsule().fill(BayColor.accent).frame(height: 3)
        .allowsHitTesting(false)
        .accessibilityIdentifier("tab-pin-drop")
    }
  }

  private func unpin(_ site: PinnedSite) {
    browser.unpin(site)
  }

  var pinMenu: some View {
    Color.clear
      .confirmationDialog(
        pinActions.map(pinTitle) ?? "",
        isPresented: Binding(get: { pinActions != nil }, set: { if !$0 { pinActions = nil } }), titleVisibility: .visible,
        presenting: pinActions
      ) { pin in
        if browser.canReturnHome(pin) {
          Button(strings.t("tabGroup.home")) { browser.returnPin = pin }
            .accessibilityIdentifier("pin-home-\(pin.id)")
        }
        if pin.kind == .essential {
          Button(strings.t("pin.makeRow")) { browser.movePin(pin, kind: .row, folderId: nil) }
        } else {
          if let folder = app.folders.first(where: { $0.id == pin.folderId }) {
            Button(strings.t("pin.takeOut", ["folder": folder.name])) { browser.movePin(pin, kind: .row, folderId: nil) }
          }
          ForEach(app.folders.filter { $0.id != pin.folderId }, id: \.id) { folder in
            Button(strings.t("pin.moveTo", ["folder": folder.name])) {
              browser.movePin(pin, kind: .row, folderId: folder.id)
              browser.pinFolderToggles[folder.id] = true
            }
          }
        }
        Button(badgeAction(pin)) { toggleBadge(pin) }
        Button(strings.t("pin.unpin"), role: .destructive) { unpin(pin) }
        Button(strings.t("tabs.cancel"), role: .cancel) {}
      }
  }
}

struct PinHomeConfirmation: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  func body(content: Content) -> some View {
    let shown = Binding(
      get: { browser.returnPin != nil },
      set: { if !$0, browser.returnPin != nil { browser.returnPin = nil } })
    return content.alert(strings.t("tabGroup.home"), isPresented: shown, presenting: browser.returnPin) { pin in
      Button(strings.t("tabs.cancel"), role: .cancel) {}
      Button(strings.t("tabGroup.home")) {
        // Finish dismissing the confirmation before navigation takes the switcher offscreen.
        DispatchQueue.main.async { browser.returnHome(pin) }
      }.accessibilityIdentifier("pin-home-confirm")
    } message: { pin in
      Text(verbatim: strings.t("tabGroup.homeConfirm", ["address": pin.url]))
    }
  }
}

struct PinHomeAction: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let pin: PinnedSite

  @ViewBuilder func body(content: Content) -> some View {
    if browser.canReturnHome(pin) {
      content.accessibilityAction(named: Text(verbatim: strings.t("tabGroup.home"))) { browser.returnPin = pin }
    } else {
      content
    }
  }
}

/// VoiceOver can't drag a folder, so each one offers moving up or down past its neighbour.
private struct FolderOrderActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let folders: [BrowserFolder]
  let index: Int
  @ObservedObject var browser: BrowserModel

  func body(content: Content) -> some View {
    let id = folders[index].id
    let up = index > 0 ? folders[index - 1].id : nil
    let down = index < folders.count - 1 ? folders[index + 1].id : nil
    return content
      .accessibilityAction(named: Text(verbatim: strings.t("tabs.folderUp"))) {
        if let up { browser.moveFolder(id, beside: up, after: false) }
      }
      .accessibilityAction(named: Text(verbatim: strings.t("tabs.folderDown"))) {
        if let down { browser.moveFolder(id, beside: down, after: true) }
      }
  }
}

/// What the Pinned section's name field is for.
enum FolderNaming: Equatable {
  case new
  case rename(String)
}

/// Where each pinned row, folder and the heading sit in the Pinned section.
struct PinFrames: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue()) { $1 }
  }
}

/// A folder's name typed where the folder sits: Done or tapping away keeps it; left empty, nothing changes. Answers
/// nil for nothing typed.
struct FolderNameField: View {
  let name: String
  let placeholder: String
  let onDone: (String?) -> Void
  @State private var text = ""
  @State private var done = false
  @FocusState private var focused: Bool

  var body: some View {
    HStack(spacing: Space.md) {
      BayIconView(.folder, size: IconSize.small, color: BayColor.muted)
      TextField(placeholder, text: $text)
        .focused($focused)
        .submitLabel(.done)
        .onSubmit(finish)
        .accessibilityIdentifier("tab-folder-name")
    }
    .padding(.horizontal, Space.sm)
    .frame(minHeight: 40)
    .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
    .onAppear {
      text = name
      DispatchQueue.main.async { focused = true }
    }
    .onChange(of: focused) { if !$0 { finish() } }
  }

  private func finish() {
    guard !done else { return }
    done = true
    let trimmed = text.trimmingCharacters(in: .whitespaces)
    onDone(trimmed.isEmpty ? nil : trimmed)
  }
}

struct FolderFrames: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue(), uniquingKeysWith: { _, new in new })
  }
}
