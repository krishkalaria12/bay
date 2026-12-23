import BayCore
import BayDesign
import SwiftUI

/// A space's colour: its glyph, its dot in the bar and the wash at the top of its page.
func spaceColor(_ color: SpaceColor) -> Color {
  switch color {
  case .gray: return Color(RGBA(0x9C, 0xA3, 0xAF))
  case .blue: return Color(RGBA(0x3B, 0x82, 0xF6))
  case .green: return Color(RGBA(0x22, 0xC5, 0x5E))
  case .orange: return Color(RGBA(0xF9, 0x73, 0x16))
  case .red: return Color(RGBA(0xEF, 0x44, 0x44))
  case .violet: return Color(RGBA(0x8B, 0x5C, 0xF6))
  }
}

/// A space's name as the user sees it: the first space shows in the current language while it keeps its first name.
@MainActor func spaceName(_ space: BrowserSpace, _ strings: Strings) -> String {
  space.id == "personal" && space.name == "Personal" ? strings.t("space.personal") : space.name
}

/// A space's mark: its emoji, or its first letter on its colour in a rounded square.
struct SpaceGlyph: View {
  let space: BrowserSpace
  let name: String
  let size: CGFloat

  var body: some View {
    Group {
      if let icon = space.icon {
        Text(verbatim: icon).font(.system(size: size * 0.82)).frame(width: size, height: size)
      } else {
        Text(verbatim: String(name.trimmingCharacters(in: .whitespaces).first ?? "•").uppercased())
          .font(.system(size: size * 0.5, weight: .bold))
          .foregroundColor(.white)
          .frame(width: size, height: size)
          .background(spaceColor(space.color), in: RoundedRectangle(cornerRadius: size * 0.3, style: .continuous))
      }
    }
    .accessibilityHidden(true)
  }
}

/// A scroll view clamps its offset immediately when a grid loses a row. Release that
/// row's height over the same animation as the cards moving into their new slots.
private struct TabGridHeight: AnimatableModifier {
  let rows: CGFloat
  let pitch: CGFloat
  nonisolated var animatableData: CGFloat

  init(rows: Int, cardHeight: CGFloat) {
    self.rows = CGFloat(rows)
    pitch = cardHeight + Space.xs + TextVariant.caption.lineHeight + Space.lg
    animatableData = CGFloat(rows)
  }

  func body(content: Content) -> some View {
    content.padding(.bottom, max(0, animatableData - rows) * pitch)
  }
}

/// Drive the fade from the grid's interpolated value. A separate layer animation
/// on a reused lazy cell can briefly restore the old alpha as it completes.
private struct RestoredCardOpacity: AnimatableModifier {
  nonisolated var animatableData: Double

  func body(content: Content) -> some View {
    content.opacity(animatableData)
  }
}

/// The tab view as a space's page: its name over a wash of its colour, the pinned sites, its folders, and its tabs as
/// a grid of cards. A sideways swipe moves to the next space, the page following the finger with the next space drawn
/// beside it and the colours blending; past the first or last space it stretches. The bar below switches spaces too.
struct TabSwitcher: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  @StateObject private var cardDrag = TabDrop()
  @State private var shift: CGFloat = 0
  @State private var revealedCards: [String: UUID]?
  @State private var viewportHeight: CGFloat = 0
  @State private var previewAnchor: CGFloat = 0
  @State private var folderFrames: [String: CGRect] = [:]
  /// A folder name being typed: a new folder, or one being renamed where it sits.
  @State private var naming: FolderNaming?
  /// A pin or a folder held without moving, whose actions are offered.
  @State private var pinActions: PinnedSite?
  @State private var folderActions: BrowserFolder?
  /// The pinned row being dragged, how far it has come, and what it would land on ("top", "folder:<id>", "pin:<id>").
  @GestureState private var holdingPin = false
  /// Keep a recognized hold through finger-up, including the turn SwiftUI resets its gesture state.
  @State private var heldRow: String?
  @State private var draggingPin: String?
  @State private var pinLift: CGFloat = 0
  @State private var pinTarget: String?
  @State private var pinFrames: [String: CGRect] = [:]
  /// The folder being dragged among the others, how far it has come, and the folder it would land beside.
  @State private var draggingFolder: String?
  @State private var folderLift: CGFloat = 0
  @State private var folderTarget: String?

  private enum GridAnchor { case bottom }
  private static let columns = 2
  private static let essentialColumns = 3
  private static let gap: CGFloat = 10
  /// A card is a little taller than wide, like a phone's page shrunk down.
  private static let cardRatio: CGFloat = 1.32

  var body: some View {
    let spaces = app.spaces
    let index = spaces.firstIndex { $0.id == app.activeSpaceId }
    let space = index.map { spaces[$0] } ?? spaces.first
    let color = spaceColor(space?.color ?? .gray)
    let tabs = browser.switcherTabs
    let essentials = app.pins.filter { $0.kind == .essential }
    let rows = app.pins.filter { $0.kind == .row }
    let hasPinned = !rows.isEmpty || !app.folders.isEmpty || naming != nil
    // The space the swipe is pulling in, and how far it has come.
    let coming = neighbour(index, toward: shift)
    let progress = coming == nil ? 0 : min(1, abs(shift) / Self.pageWidth)
    ZStack(alignment: .top) {
      wash(color).opacity(1 - progress)
      if let coming { wash(spaceColor(coming.color)).opacity(progress) }
      GeometryReader { geometry in
        let inner = geometry.size.width - 2 * Space.gutter
        let cardWidth = floor((inner - Self.gap * CGFloat(Self.columns - 1)) / CGFloat(Self.columns))
        let cardHeight = (cardWidth * Self.cardRatio).rounded()
        let essentialWidth = floor((inner - Self.gap * CGFloat(Self.essentialColumns - 1)) / CGFloat(Self.essentialColumns))
        ScrollViewReader { reader in
        ScrollView(showsIndicators: false) {
          VStack(alignment: .leading, spacing: Space.lg) {
            if let space { header(space).disabled(browser.tabSelection != nil) }
            if !essentials.isEmpty { essentialTiles(essentials, width: essentialWidth).disabled(browser.tabSelection != nil) }
            if hasPinned { pinnedRows(rows).disabled(browser.tabSelection != nil) }
            if browser.tabSelection == nil, browser.activeTab?.private == false {
              FeedFolders(browser: browser, space: app.activeSpaceId).id(app.activeSpaceId)
            }
            if !tabs.isEmpty || (essentials.isEmpty && rows.isEmpty) || draggingPin != nil {
              if !hasPinned, cardDrag.source != nil {
                BayText(strings.t("tabGroup.drop"), variant: .footnote, weight: .medium)
                  .frame(maxWidth: .infinity, minHeight: 44)
                  .background(dropWash(cardDrag.target == .top))
                  .overlay(alignment: .bottom) { insertionLine(cardDrag.target == .top) }
                  .tabTarget(.top)
              } else if draggingPin != nil {
                BayText(strings.t("tabGroup.unpin"), variant: .footnote, weight: .medium)
                  .frame(maxWidth: .infinity, minHeight: 44)
                  .background(dropWash(pinTarget == "unpin"))
                  .background(frame("unpin"))
              } else {
                countRow(tabs.count)
              }
            }
            tabGrid(tabs, width: cardWidth, height: cardHeight)
          }
          .background(TabScrollHost(drag: cardDrag))
          .padding(.horizontal, Space.gutter)
          .padding(.top, Space.sm)
          .padding(.bottom, 52 + Space.xxl)
          // A permanent target outside the lazy grid includes the clearance for the bottom controls.
          Color.clear.frame(height: 1).id(GridAnchor.bottom)
        }
        .coordinateSpace(name: "switcher-viewport")
        .onAppear { viewportHeight = geometry.size.height }
        .onChange(of: geometry.size.height) { viewportHeight = $0 }
        .onPreferenceChange(PinFrames.self) { pinFrames = $0 }
        .overlay { PairDropEdges(drag: cardDrag, browser: browser) }
        .onPreferenceChange(TabTargetFrames.self) { cardDrag.frames = $0 }
        .onPreferenceChange(FolderFrames.self) { folderFrames = $0 }
        // Opened from a page, on that page's card, so the page has its card to shrink into.
        .onAppear {
          revealedCards = browser.restoredCards
          if let saved = browser.pinPreviewReturn, saved.space == app.activeSpaceId {
            browser.pinPreviewReturn = nil
            reader.scrollTo("folder-" + saved.folder, anchor: UnitPoint(x: 0.5, y: saved.anchor))
          } else if browser.opening != nil {
            reader.scrollTo(gridAnchor(app.activeTabId), anchor: .center)
          }
        }
        // A middle insertion leaves the current viewport alone. When the last row returns, reveal
        // its entire height, including the bottom controls, after the grid has committed its layout.
        .onChange(of: browser.restoredCards) { restored in
          guard let last = browser.switcherTabs.last?.id, let key = restored[last] else {
            revealedCards = restored
            return
          }
          DispatchQueue.main.async {
            guard browser.restoredCards[last] == key else { return }
            guard browser.switcherTabs.last?.id == last else {
              revealedCards = restored
              return
            }
            withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.28)) {
              reader.scrollTo(GridAnchor.bottom, anchor: .bottom)
            }
            // The card can fade in once its preview has cleared the edge. Keep
            // this independent of the grid animation and ignore superseded Undo.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.22) {
              guard browser.restoredCards[last] == key else { return }
              withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { revealedCards = restored }
            }
          }
        }
        }
        .offset(x: shift)
        if shift != 0, let index {
          if index > 0 {
            SpacePreview(space: spaces[index - 1], cardWidth: cardWidth, cardHeight: cardHeight, gap: Self.gap, columns: Self.columns)
              .offset(x: shift - geometry.size.width)
          }
          if index < spaces.count - 1 {
            SpacePreview(space: spaces[index + 1], cardWidth: cardWidth, cardHeight: cardHeight, gap: Self.gap, columns: Self.columns)
              .offset(x: shift + geometry.size.width)
          }
        }
      }
    }
    // Beside the list's scrolling: as a plain gesture it only heard the drag once the list let go, at its end.
    .simultaneousGesture(spaceSwipe)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("tab-switcher")
    .background(pinMenu)
    .modifier(TabMoveConfirmation(browser: browser))
    .onChange(of: app.activeSpaceId) { _ in resetSwitcher() }
    .onChange(of: holdingPin) { holding in
      if !holding {
        DispatchQueue.main.async {
          heldRow = nil
          if draggingPin != nil { finishPinDrag() }
        }
      }
    }
    .onChange(of: browser.switcherTabs.map(\.id)) { ids in
      if let selection = browser.tabSelection, !selection.isSubset(of: ids) {
        browser.tabSelection = selection.intersection(ids)
      }
    }
    .onDisappear {
      if browser.overlay != .tabs { resetSwitcher() }
    }
    .modifier(PinHomeConfirmation(browser: browser))
    .baySheet(isPresented: Binding(get: { browser.groupDraft != nil }, set: { if !$0 { browser.groupDraft = nil } })) {
      if let draft = browser.groupDraft {
        TabGroupEditor(browser: browser, draft: draft).environmentObject(strings)
      }
    }
    .baySheet(isPresented: Binding(get: { folderActions != nil }, set: { if !$0 { folderActions = nil } }), maxFraction: 0.58) {
      if let folder = folderActions {
        FolderPreviewSheet(browser: browser, folderId: folder.id, title: folder.name, bookmarks: false, close: { folderActions = nil }) { item in
          browser.pinPreviewReturn = (folder.spaceId, folder.id, previewAnchor)
          browser.openPreviewItem(item)
        } actions: {
          Button(strings.t("tabs.renameFolder")) {
            folderActions = nil
            DispatchQueue.main.async { naming = .rename(folder.id) }
          }
          Button(strings.t("tabs.deleteFolder"), role: .destructive) {
            folderActions = nil
            browser.deleteFolder(folder.id)
          }
        }
        .environmentObject(app)
        .environmentObject(strings)
      }
    }
  }

  private func resetSwitcher() {
    if cardDrag.source != nil { cardDrag.cancel() }
    browser.cardDragged(to: nil)
    if browser.tabSelection != nil { browser.tabSelection = nil }
    if browser.tabMove != nil { browser.tabMove = nil }
    if browser.groupDraft != nil { browser.groupDraft = nil }
    if browser.returnPin != nil { browser.returnPin = nil }
    heldRow = nil
    draggingPin = nil
    pinTarget = nil
    pinLift = 0
  }

  private func gridAnchor(_ id: String) -> String {
    if let group = browser.group(for: id), group.collapsed { return "stack-" + group.id }
    if let pair = browser.activePair, pair.contains(id), browser.tabSelection == nil,
       [pair.leftId, pair.rightId].allSatisfy({ member in
         browser.group(for: member) == nil && browser.switcherTabs.contains { $0.id == member }
       }) { return "pair-" + pair.leftId }
    return browser.restoredCards[id]?.uuidString ?? id
  }

  private func tabGrid(_ tabs: [BrowserTab], width: CGFloat, height: CGFloat) -> some View {
    let items = TabGridItem.items(tabs, groups: app.tabGroups, pairs: browser.tabSelection == nil ? app.tabPairs : [])
    return LazyVGrid(
      columns: Array(repeating: GridItem(.fixed(width), spacing: Self.gap), count: Self.columns),
      alignment: .leading, spacing: Space.lg
    ) {
      ForEach(items) { item in
        if let pair = item.pair {
          PairCard(browser: browser, pair: pair, width: width, height: height).id(item.id)
        } else if let tab = item.tab {
          let restored = browser.restoredCards[tab.id]
          let revealLast = !reduceMotion && tab.id == tabs.last?.id && restored != nil
          let waiting = revealLast && revealedCards != nil && revealedCards?[tab.id] != restored
          TabCard(tab: tab, index: item.index, count: tabs.count, width: width, height: height,
                  active: tab.id == app.activeTabId, browser: browser,
                  groupColor: item.group.map { spaceColor($0.color) }, cardDrag: cardDrag)
            .id(browser.restoredCards[tab.id]?.uuidString ?? tab.id)
            .transition(revealLast ? .asymmetric(insertion: .identity, removal: .opacity) : .opacity)
            .modifier(RestoredCardOpacity(animatableData: waiting ? 0 : 1))
            .allowsHitTesting(!waiting)
        } else if let group = item.group {
          TabGroupStack(browser: browser, group: group, width: width, height: height, targeted: cardDrag.target == .group(group.id))
            .id(item.id)
            .transition(.opacity)
        }
      }
    }
    .modifier(TabGridHeight(rows: (items.count + Self.columns - 1) / Self.columns, cardHeight: height))
    .animation(reduceMotion ? nil : .easeInOut(duration: 0.28), value: items.map(\.id))
  }

  private var pinMenu: some View {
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

  /// The tab view's width, which a swipe across it moves a whole space by.
  private static var pageWidth: CGFloat { UIScreen.main.bounds.width }

  /// A space's wash of colour at the top of its page.
  private func wash(_ color: Color) -> some View {
    LinearGradient(
      stops: [.init(color: color.opacity(0.34), location: 0), .init(color: color.opacity(0.08), location: 0.55), .init(color: color.opacity(0), location: 1)],
      startPoint: .top, endPoint: .bottom
    )
    .ignoresSafeArea()
    .allowsHitTesting(false)
  }

  /// The space beside the one at `index` on the side a swipe of `shift` pulls in: the next one for a swipe left.
  private func neighbour(_ index: Int?, toward shift: CGFloat) -> BrowserSpace? {
    guard let index, shift != 0 else { return nil }
    let next = index + (shift < 0 ? 1 : -1)
    return app.spaces.indices.contains(next) ? app.spaces[next] : nil
  }

  /// A sideways swipe follows the finger to the next space or the one before, and goes there once it's far or quick
  /// enough; with no space that way the page stretches and springs back.
  private var spaceSwipe: some Gesture {
    DragGesture(minimumDistance: 24, coordinateSpace: .global)
      .onChanged { value in
        guard browser.tabSelection == nil, draggingPin == nil, draggingFolder == nil, cardDrag.source == nil else { return }
        let dx = value.translation.width
        // Started on a card, a sideways swipe is the card's: it closes the tab (TabCard).
        guard abs(dx) > abs(value.translation.height), !startsOnCard(value) else { return }
        let index = app.spaces.firstIndex { $0.id == app.activeSpaceId }
        shift = neighbour(index, toward: dx) == nil ? stretch(dx) : dx
      }
      .onEnded { value in
        let dx = value.translation.width
        let width = Self.pageWidth
        let index = app.spaces.firstIndex { $0.id == app.activeSpaceId }
        let far = abs(dx) > width * 0.3 || abs(value.predictedEndTranslation.width) > width * 0.6
        guard shift != 0, browser.tabSelection == nil, draggingPin == nil, draggingFolder == nil, cardDrag.source == nil,
              abs(dx) > abs(value.translation.height), !startsOnCard(value), far, let next = neighbour(index, toward: dx) else {
          withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) { shift = 0 }
          return
        }
        Haptics.tick()
        withAnimation(.easeOut(duration: 0.2)) { shift = dx < 0 ? -width : width }
        // Once the next space covers the screen it becomes the one showing, in place.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) {
          var still = Transaction()
          still.disablesAnimations = true
          withTransaction(still) {
            browser.selectSpace(next.id)
            shift = 0
          }
        }
      }
  }

  private func startsOnCard(_ value: DragGesture.Value) -> Bool {
    browser.cardFrames.values.contains { $0.contains(value.startLocation) }
      || browser.stackFrames.values.contains { $0.contains(value.startLocation) }
  }

  /// How far a page moves when pulled past the last space: less the further it goes, as a scroll view's edge does.
  private func stretch(_ dx: CGFloat) -> CGFloat {
    let width = Self.pageWidth
    let pulled = (1 - 1 / (abs(dx) * 0.55 / width + 1)) * width
    return dx < 0 ? -pulled : pulled
  }

  private func header(_ space: BrowserSpace) -> some View {
    let name = spaceName(space, strings)
    return HStack(spacing: Space.sm) {
      Button {
        browser.panel = .spaceEdit
      } label: {
        HStack(spacing: Space.sm) {
          SpaceGlyph(space: space, name: name, size: 30)
          BayText(name, variant: .title).lineLimit(1)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("tab-switcher-space")
          Spacer(minLength: 0)
        }
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: strings.t("space.edit.title", ["name": name])))
      .accessibilityIdentifier("tab-switcher-icon")
      Button { browser.showSpaceOverview() } label: {
        Image(systemName: "square.grid.2x2").foregroundColor(BayColor.muted)
          .frame(width: 40, height: 40).background(BayColor.fill, in: Circle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: strings.t("spaces.overview")))
      .accessibilityIdentifier("space-overview-open")
      if !browser.recentChoices.isEmpty || app.store.canJumpTab(forward: false) || app.store.canJumpTab(forward: true) {
        recentMenu
      }
      if browser.activeTab?.private != true { readingMenu }
      Button(action: onSettings) {
        BayIconView(.settings, size: IconSize.small, color: BayColor.muted)
          .frame(width: 40, height: 40)
          .background(BayColor.fill, in: Circle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: strings.t("bar.settings")))
      .accessibilityIdentifier("tab-switcher-settings")
    }
    .frame(minHeight: 44)
  }

  private var recentMenu: some View {
    Menu {
      ForEach([false, true], id: \.self) { forward in
        Button { browser.jumpTab(forward: forward) } label: {
          Label(strings.t(forward ? "tabs.trailForward" : "tabs.trailBack"), systemImage: forward ? "arrow.right" : "arrow.left")
        }
        .disabled(!app.store.canJumpTab(forward: forward))
        .accessibilityIdentifier(forward ? "tab-trail-forward" : "tab-trail-back")
      }
      Section(header: Text(verbatim: strings.t("tabs.recent"))) {
        ForEach(browser.recentChoices.prefix(12), id: \.id) { tab in
          Button { browser.pickRecent(tab.id) } label: {
            Text(verbatim: tab.title.isEmpty ? displayUrl(url: tab.url) : tab.title)
            if !tab.title.isEmpty { Text(verbatim: hostOf(url: tab.url)) }
          }
          .accessibilityIdentifier("recent-tab-\(tab.id)")
        }
      }
    } label: {
      BayIconView(.history, size: IconSize.small, color: BayColor.muted)
        .frame(width: 40, height: 40)
        .background(BayColor.fill, in: Circle())
    }
    .accessibilityLabel(Text(verbatim: strings.t("tabs.recent")))
    .accessibilityIdentifier("recent-tabs")
  }

  private var readingMenu: some View {
    Menu {
      let unfinished = app.tabs.filter { browser.readingPercent($0, unfinishedOnly: true) > 0 }
      if !unfinished.isEmpty {
        Section(header: Text(verbatim: strings.t("reading.continue"))) {
          ForEach(unfinished.sorted { $0.lastVisit > $1.lastVisit }.prefix(3), id: \.id) { tab in
            Button { browser.continueReading(tab) } label: {
              Text(verbatim: tab.title.isEmpty ? displayUrl(url: tab.url) : tab.title)
              Text(verbatim: strings.t("reading.percent", ["percent": "\(browser.readingPercent(tab))"]))
            }
            .accessibilityIdentifier("reading-continue-\(tab.id)")
          }
        }
      }
      Toggle(isOn: Binding(get: { app.reading.enabled() }, set: { browser.setReadingEnabled($0) })) {
        Text(verbatim: strings.t("reading.progress"))
      }
      .accessibilityIdentifier("reading-progress")
    } label: {
      BayIconView(.reader, size: IconSize.small, color: BayColor.muted)
        .frame(width: 40, height: 40)
        .background(BayColor.fill, in: Circle())
    }
    .accessibilityLabel(Text(verbatim: strings.t("reading.options")))
    .accessibilityIdentifier("reading-options")
  }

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

  private func essentialTiles(_ pins: [PinnedSite], width: CGFloat) -> some View {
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
  private func pinnedRows(_ rows: [PinnedSite]) -> some View {
    let activeID = app.activeTabId
    let loose = rows.filter { $0.folderId == nil }
    let folders = app.folders.map { folder in (folder, rows.filter { $0.folderId == folder.id }) }
    let visible = loose.map(\.id) + folders.flatMap { folder, inside in isOpen(folder.id, inside, activeID) ? inside.map(\.id) : [] }
    return VStack(alignment: .leading, spacing: 2) {
      HStack(spacing: Space.sm) {
        BayText(strings.t(cardDrag.source == nil ? "tabs.pinned" : "tabGroup.drop"), variant: .footnote, weight: .medium, tone: .overWallpaper)
        Spacer(minLength: 0)
        Button {
          Haptics.press()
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
      ForEach(loose, id: \.id) { row in pinRow(row, indent: false, visible: visible) }
      ForEach(folders, id: \.0.id) { folder, inside in
        if naming == .rename(folder.id) {
          FolderNameField(name: folder.name, placeholder: strings.t("tabs.folderName")) { name in
            naming = nil
            if let name, name != folder.name { browser.renameFolder(folder.id, name) }
          }
        } else {
          folderRow(folder, count: inside.count, open: isOpen(folder.id, inside, activeID))
            .id("folder-" + folder.id)
            .background(GeometryReader { proxy in
              Color.clear.preference(key: FolderFrames.self, value: [folder.id: proxy.frame(in: .named("switcher-viewport"))])
            })
        }
        if isOpen(folder.id, inside, activeID) {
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
  private func folderRow(_ folder: BrowserFolder, count: Int, open: Bool) -> some View {
    let lifted = draggingFolder == folder.id
    let index = app.folders.firstIndex { $0.id == folder.id } ?? 0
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
    .shadow(color: .black.opacity(lifted ? 0.2 : 0), radius: 10, y: 5)
    .contentShape(Rectangle())
    .background(frame("folder:\(folder.id)"))
    .offset(y: lifted ? folderLift : 0)
    .zIndex(lifted ? 1 : 0)
    .onTapGesture {
      guard heldRow != folder.id, draggingFolder == nil else { return }
      withAnimation(.easeOut(duration: Motion.tap)) { browser.pinFolderToggles[folder.id] = !open }
    }
    .simultaneousGesture(folderHold(folder, open: open))
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(.isButton)
    .accessibilityLabel(Text(verbatim: folder.name))
    .accessibilityValue(Text(verbatim: open ? "expanded" : "collapsed"))
    .accessibilityAction(.default) { browser.pinFolderToggles[folder.id] = !open }
    .accessibilityAction(named: Text(verbatim: strings.t("folder.preview"))) { previewFolder(folder, open: open) }
    .accessibilityAction(named: Text(verbatim: strings.t("tabs.renameFolder"))) { naming = .rename(folder.id) }
    .accessibilityAction(named: Text(verbatim: strings.t("tabs.deleteFolder"))) { browser.deleteFolder(folder.id) }
    .modifier(FolderOrderActions(folders: app.folders, index: index, browser: browser))
    .accessibilityIdentifier("tab-folder-\(folder.id)")
  }

  private func previewFolder(_ folder: BrowserFolder, open: Bool) {
    browser.pinFolderToggles[folder.id] = open
    if let frame = folderFrames[folder.id] {
      previewAnchor = min(1, max(0, frame.minY / max(1, viewportHeight - frame.height)))
    }
    folderActions = folder
  }

  /// Holding a folder: moved, it lifts and follows the finger and lands before or after the folder it's let go on;
  /// let go where it was, its preview opens.
  private func folderHold(_ folder: BrowserFolder, open: Bool) -> some Gesture {
    LongPressGesture(minimumDuration: 0.4)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($holdingPin) { value, state, _ in
        if case .second(true, _) = value { state = true }
      }
      .onChanged { value in
        guard case .second(true, let drag) = value else { return }
        heldRow = folder.id
        guard let drag else {
          Haptics.press()
          return
        }
        if draggingFolder == nil, abs(drag.translation.height) > 8 {
          draggingFolder = folder.id
          Haptics.tick()
        }
        guard draggingFolder == folder.id else { return }
        folderLift = drag.translation.height
        let over = pinFrames.first { key, frame in
          key.hasPrefix("folder:") && key != "folder:\(folder.id)" && frame.minY <= drag.location.y && drag.location.y < frame.maxY
        }.map { String($0.key.dropFirst("folder:".count)) }
        if over != folderTarget {
          folderTarget = over
          if over != nil { UISelectionFeedbackGenerator().selectionChanged() }
        }
      }
      .onEnded { value in
        guard case .second(true, _) = value else { return }
        guard draggingFolder == folder.id else {
          previewFolder(folder, open: open)
          return
        }
        if let target = folderTarget {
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
    .shadow(color: .black.opacity(lifted ? 0.2 : 0), radius: 10, y: 5)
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
    .simultaneousGesture(pinHold(row, visible: visible))
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
    .accessibilityLabel(Text(verbatim: badge?.spoken(name, strings) ?? name))
    .accessibilityHint(Text(verbatim: strings.t("pin.holdHint")))
    .accessibilityAction(.default) { browser.openPin(row) }
    .accessibilityAction(named: Text(verbatim: strings.t("pin.unpin"))) { unpin(row) }
    .accessibilityAction(named: Text(verbatim: badgeAction(row))) { toggleBadge(row) }
    .modifier(PinHomeAction(browser: browser, pin: row))
    .accessibilityIdentifier("tab-pinned-\(row.id)")
  }

  private func pinHold(_ row: PinnedSite, visible: [String]) -> some Gesture {
    LongPressGesture(minimumDuration: 0.4)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($holdingPin) { value, state, _ in
        if case .second(true, _) = value { state = true }
      }
      .onChanged { value in
        guard case .second(true, let drag) = value else { return }
        heldRow = row.id
        guard let drag else {
          Haptics.press()
          return
        }
        if draggingPin == nil, abs(drag.translation.height) > 8 {
          draggingPin = row.id
          Haptics.tick()
        }
        guard draggingPin == row.id else { return }
        pinLift = drag.translation.height
        let card = browser.cardFrames.values.contains { $0.contains(drag.location) }
        let over = card ? "unpin" : pinFrames.first { $0.key != "pin:\(row.id)" && $0.value.contains(drag.location) }?.key
        if over != pinTarget {
          pinTarget = over
          if over != nil { UISelectionFeedbackGenerator().selectionChanged() }
        }
      }
      .onEnded { value in
        guard case .second(true, _) = value else { return }
        guard draggingPin == row.id else {
          pinActions = row
          return
        }
        if let pinTarget { drop(row, on: pinTarget, visible: visible) }
        finishPinDrag()
      }
  }

  private func finishPinDrag() {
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
  private func dropWash(_ on: Bool) -> some View {
    RoundedRectangle(cornerRadius: Radius.control, style: .continuous).fill(BayColor.accent.opacity(on ? 0.25 : 0))
  }

  /// Reports where a pinned row, folder or the heading sits, for a dragged row to find what it's over.
  private func frame(_ key: String) -> some View {
    GeometryReader { proxy in Color.clear.preference(key: PinFrames.self, value: [key: proxy.frame(in: .global)]) }
  }

  @ViewBuilder private func insertionLine(_ visible: Bool) -> some View {
    if visible {
      Capsule().fill(BayColor.accent).frame(height: 3)
        .allowsHitTesting(false)
        .accessibilityIdentifier("tab-pin-drop")
    }
  }

  private func countRow(_ count: Int) -> some View {
    HStack(spacing: Space.md) {
      BayText(count == 1 ? strings.t("tabs.one") : strings.t("tabs.count", ["count": "\(count)"]), variant: .footnote, weight: .medium, tone: .overWallpaper)
        .accessibilityIdentifier("tab-switcher-count")
      Rectangle().fill(BayColor.foreground.opacity(0.1)).frame(height: 1 / UIScreen.main.scale)
      if browser.tabSelection != nil && app.tabs.contains(where: { $0.private }) {
        BayText(strings.t("tabGroup.private"), variant: .footnote, tone: .muted)
      }
      if !browser.selectableTabs.isEmpty && browser.tabSelection == nil {
        Button {
          browser.tabSelection = []
        } label: {
          BayText(strings.t("tabGroup.select"), variant: .footnote, weight: .semibold)
            .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityIdentifier("tab-select")
      }
      if count > 1 && browser.tabSelection == nil {
        Button {
          Haptics.tick()
          browser.archiveAll()
        } label: {
          BayText(strings.t("tabs.clear"), variant: .footnote, weight: .medium, tone: .overWallpaper)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("tabs.archiveAllCount", ["count": "\(count)"])))
        .accessibilityIdentifier("tab-switcher-archive-all")
      }
    }
  }

  private func unpin(_ site: PinnedSite) {
    Haptics.tick()
    browser.unpin(site)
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
private enum FolderNaming: Equatable {
  case new
  case rename(String)
}

/// Where each pinned row, folder and the heading sit in the Pinned section.
private struct PinFrames: PreferenceKey {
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

/// A tab's card: its picture (or icon, or the wallpaper for a new tab), a close button, and its site below. Swiped left
/// it goes to the archive; swiped right it closes for good, as the close button does.
private struct TabCard: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var dismissing = false
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.colorScheme) private var scheme
  let tab: BrowserTab
  let index: Int
  let count: Int
  let width: CGFloat
  let height: CGFloat
  let active: Bool
  @ObservedObject var browser: BrowserModel
  let groupColor: Color?
  @ObservedObject var cardDrag: TabDrop
  @GestureState private var carrying = false

  private var selectable: Bool { !tab.private && !tab.url.isEmpty }
  private var selecting: Bool { browser.tabSelection != nil }
  private var marked: Bool { browser.tabSelection?.contains(tab.id) ?? active }

  /// How far the card has been swiped sideways, following the finger.
  @State private var slide: CGFloat = 0
  /// A sideways swipe is under way: its lift, which lands on the card that moved with the finger, isn't a tap.
  @State private var swiping = false
  @State private var held = false
  /// Keep the lifted card under the finger even as edge scrolling moves its slot.
  @State private var carried: CGSize?
  @State private var liftOrigin: CGPoint = .zero
  /// Where the card sits on screen, so the page can grow out of it.
  @State private var frame: CGRect = .zero

  private var offset: CGSize {
    guard let carried else { return CGSize(width: slide, height: 0) }
    return CGSize(width: carried.width + liftOrigin.x - frame.minX, height: carried.height + liftOrigin.y - frame.minY)
  }

  private var carryingOverTarget: Bool {
    carried != nil && (cardDrag.target != nil || browser.cardDropSpace != nil)
  }

  var body: some View {
    let title = tab.title.isEmpty ? (tab.url.isEmpty ? strings.t("tabs.newTab") : displayUrl(url: tab.url)) : tab.title
    let percent = browser.readingPercent(tab)
    let position = strings.t(tab.private ? "tabs.privatePosition" : "tabs.position", ["index": "\(index + 1)", "count": "\(count)"])
    let site = tab.url.isEmpty ? title : String(displayUrl(url: tab.url).replacingOccurrences(of: "www.", with: "", options: .anchored).split(separator: "/").first ?? "")
    VStack(alignment: .leading, spacing: Space.xs) {
      ZStack(alignment: .topTrailing) {
        Button {
          // Held, the card opened the pin sheet instead; swiped, it closed or came back.
          if held {
            held = false
          } else if !swiping && !dismissing {
            if selecting {
              if selectable { browser.toggleSelection([tab.id]) }
            } else {
              browser.pick(tab, frame: frame)
            }
          }
        } label: {
          picture
            .frame(width: width, height: height)
            .overlay(alignment: .bottomLeading) {
              if percent > 0 {
                Capsule().fill(BayColor.accent)
                  .frame(width: (width - 2 * Space.md) * CGFloat(percent) / 100, height: 3)
                  .background(Color.black.opacity(0.12), in: Capsule())
                  .padding(Space.md)
                  .allowsHitTesting(false)
              }
            }
            .background(tab.private ? Color(RGBA(0x17, 0x17, 0x17)) : (scheme == .dark ? Color(RGBA(0x17, 0x17, 0x17)) : .white))
            .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
            .overlay(
              RoundedRectangle(cornerRadius: Radius.tile, style: .continuous)
                .stroke(marked ? BayColor.accent : groupColor ?? BayColor.hairline, lineWidth: marked ? 2.5 : groupColor == nil ? 1 / UIScreen.main.scale : 2))
            .overlay {
              if cardDrag.target == .card(tab.id) {
                RoundedRectangle(cornerRadius: Radius.tile).fill(BayColor.accent.opacity(0.26))
                  .overlay(Image(systemName: "square.stack.fill").font(.title).foregroundColor(.white).shadow(radius: 4))
              }
            }
        }
        .buttonStyle(.plain)
        .simultaneousGesture(hold)
        // A hold whose lift never reached the card (the finger slid off) doesn't eat the next tap.
        .onChange(of: browser.panel) { if $0 == nil { held = false } }
        .scaleEffect(held && carried == nil ? 1.03 : 1)
        .shadow(color: .black.opacity(carried == nil ? 0.12 : 0.3), radius: carried == nil ? 10 : 18, y: carried == nil ? 4 : 10)
        .accessibilityLabel(Text(verbatim: selecting ? title : strings.t("tabs.openLabel", ["title": title])))
        .accessibilityValue(Text(verbatim: percent > 0 ? position + ", " + strings.t("reading.percent", ["percent": "\(percent)"]) : position))
        .accessibilityAddTraits(marked ? .isSelected : [])
        // VoiceOver can't swipe a card, so each one offers the archive (and, below, the other spaces).
        .modifier(TabSelectAction(tab: tab, title: title, browser: browser) { dismiss(archive: true) })
        .modifier(MoveToSpaceActions(tab: tab, browser: browser))
        .accessibilityIdentifier("tab-card-\(index)")
        #if BAY_LAB
        .background {
          if (12...14).contains(index) {
            MotionProbe(name: "card-\(index)") { [weak browser] in browser?.overlay = .none }
          }
        }
        #endif
        // While the page shrinks into this card, or grows out of it, the page is the card.
        .opacity(browser.opening?.id == tab.id || browser.zoom?.tab.id == tab.id ? 0 : 1)
        if selecting {
          if selectable {
            Image(systemName: marked ? "checkmark.circle.fill" : "circle")
              .font(.title2).foregroundColor(marked ? BayColor.accent : .white)
              .background(Color.black.opacity(0.42), in: Circle())
              .padding(Space.sm).allowsHitTesting(false).accessibilityHidden(true)
          }
        } else {
          Button { dismiss(archive: false) } label: {
            BayIconView(.close, size: 12, color: .white)
              .frame(width: 22, height: 22)
              .background(Color.black.opacity(0.45), in: Circle())
              // The badge stays small on the card; the finger gets the room round it.
              .frame(width: 34, height: 34)
              .contentShape(Rectangle())
          }
          .buttonStyle(.plain)
          .accessibilityLabel(Text(verbatim: strings.t("tabs.closeLabel", ["title": title])))
          .accessibilityIdentifier("tab-close-\(index)")
        }
        // The card says it's private already; the badge shows it.
        if tab.private {
          BayIconView(.private, size: 12, color: Color(RGBA(0xF4, 0xF4, 0xF5)))
            .frame(width: 22, height: 22)
            .background(Color(RGBA(0x17, 0x17, 0x17)), in: Circle())
            .padding(6)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .allowsHitTesting(false)
            .accessibilityIdentifier("tab-private-\(index)")
        }
      }
      HStack(spacing: 4) {
        if let groupColor { Circle().fill(groupColor).frame(width: 8, height: 8) }
        if !tab.url.isEmpty { SiteIcon(url: tab.url, size: 14) }
        BayText(site, variant: .caption, tone: .muted).lineLimit(1)
      }
      .accessibilityHidden(true)
    }
    .scaleEffect(carried == nil || reduceMotion ? 1 : (carryingOverTarget ? 0.6 : 0.86), anchor: .center)
    .scaleEffect(dismissing && slide == 0 && !reduceMotion ? 0.9 : 1)
    .offset(offset)
    .zIndex(carried != nil || slide != 0 ? 1 : 0)
    .opacity(dismissing ? 0 : selecting && !selectable ? 0.45 : carryingOverTarget ? 0.72 : 1)
    .disabled(selecting && !selectable)
    .onChange(of: carrying) { moving in
      if !moving {
        DispatchQueue.main.async {
          if cardDrag.source == tab.id || cardDrag.source == nil {
            cardDrag.cancel()
            browser.cardDragged(to: nil)
          }
          carried = nil
          if browser.panel == nil { held = false }
        }
      }
    }
    // Keep the slot stationary for the parent space gesture, even when the card moves past the finger's starting point.
    .background(GeometryReader { geometry in
      let slot = CGRect(origin: geometry.frame(in: .global).origin, size: CGSize(width: width, height: height))
      Color.clear
        .preference(key: TabTargetFrames.self, value: selectable ? [.card(tab.id): slot] : [:])
        .onAppear {
          frame = slot
          browser.cardFrames[tab.id] = slot
        }
        .onChange(of: slot) {
          frame = $0
          browser.cardFrames[tab.id] = $0
        }
        .onDisappear { browser.cardFrames[tab.id] = nil }
    })
    .allowsHitTesting(!dismissing)
    .accessibilityHidden(dismissing)
    // Swiped left, the card goes off that side and the tab goes to the archive; swiped right, it closes for good, as the
    // close button does. Short of far enough it comes back. Up and down scroll the tabs.
    .simultaneousGesture(
      DragGesture(minimumDistance: 16, coordinateSpace: .global)
        .onChanged { value in
          guard !selecting, !dismissing, !held, abs(value.translation.width) > abs(value.translation.height) else { return }
          swiping = true
          slide = value.translation.width
        }
        .onEnded { value in
          guard !selecting, !dismissing, !held, slide != 0 else { return }
          // After the lift's tap has gone by.
          DispatchQueue.main.async { swiping = false }
          let dx = value.translation.width
          let flung = value.predictedEndTranslation.width
          guard abs(dx) > abs(value.translation.height),
                abs(dx) > width * 0.4 || (abs(flung) > width && flung * dx > 0) else {
            withAnimation(reduceMotion ? nil : Motion.settle.animation) { slide = 0 }
            return
          }
          // Carry the release momentum out on the same side, even after a drag longer than the usual exit.
          let travel = max(width * 1.6, abs(dx) + width * 0.35)
          let momentum = max(0, (flung - dx) * (dx > 0 ? 1 : -1)) / width
          dismiss(archive: dx < 0, target: dx > 0 ? travel : -travel, duration: max(0.1, 0.18 - Double(momentum) * 0.04))
        })
  }

  @ViewBuilder private var picture: some View {
    if let snapshot = tab.snapshot {
      FileImage(uri: snapshot, points: max(width, height)) { image in
        image.resizable().scaledToFill().frame(width: width, height: height, alignment: .top).clipped()
      } placeholder: { failed in
        if failed, !tab.url.isEmpty { SiteIcon(url: tab.url, size: 32) } else { Color.clear }
      }
    } else if !tab.url.isEmpty {
      SiteIcon(url: tab.url, size: 32)
    } else {
      // A new tab shows the start page, so its card shows the wallpaper.
      ZStack(alignment: .bottom) {
        if !tab.private { WallpaperView(id: app.preferences.wallpaper) }
        BayIconView(.add, size: IconSize.small, color: BayColor.muted).padding(.bottom, Space.md)
      }
    }
  }

  private func dismiss(archive: Bool, target: CGFloat = 0, duration: Double = 0.14) {
    guard !dismissing else { return }
    Haptics.tick()
    let duration = reduceMotion ? 0.1 : duration
    withAnimation(.easeOut(duration: duration)) {
      dismissing = true
      if !reduceMotion { slide = target }
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + duration) {
      guard app.allTabs.contains(where: { $0.id == tab.id }) else { return }
      if archive { browser.archive(tab.id) } else { browser.discard(tab.id) }
    }
  }

  /// Holding the card: let go where it was for its sheet (pinning it, its space); moved, it follows the finger, and
  /// let go over a space in the bar below, the tab moves there.
  private var hold: some Gesture {
    LongPressGesture(minimumDuration: 0.45)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($carrying) { value, state, _ in
        if case .second(true, _) = value { state = true }
      }
      .onChanged { value in
        guard !selecting, case .second(true, let drag) = value else { return }
        if !held {
          held = true
          Haptics.tick()
        }
        guard let drag else { return }
        if carried == nil {
          guard hypot(drag.translation.width, drag.translation.height) >= 10 else { return }
          liftOrigin = frame.origin
        }
        carried = drag.translation
        browser.cardDragged(to: drag.location)
        cardDrag.track(tab, at: drag.location)
      }
      .onEnded { value in
        guard !selecting, case .second(true, _) = value else { return }
        let target = browser.cardDropSpace
        browser.cardDragged(to: nil)
        if carried == nil {
          browser.showPinMenu(tab)
          return
        }
        cardDrag.drop(tab, onto: target, browser: browser)
        withAnimation(reduceMotion ? nil : Motion.settle.animation) { carried = nil }
        // The lift's tap, if it reached the card, is the hold's.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { held = false }
      }
  }
}

private struct TabSelectAction: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let tab: BrowserTab
  let title: String
  @ObservedObject var browser: BrowserModel
  let archive: () -> Void

  @ViewBuilder func body(content: Content) -> some View {
    if browser.tabSelection != nil {
      content
    } else {
      let actions = content.accessibilityAction(
        named: Text(verbatim: strings.t("tabs.archiveLabel", ["title": title])), archive)
      if !tab.private && !tab.url.isEmpty {
        actions.accessibilityAction(named: Text(verbatim: strings.t("tabGroup.select"))) {
          browser.tabSelection = [tab.id]
        }
      } else {
        actions
      }
    }
  }
}

/// VoiceOver can't carry a card to a space, so each card offers the other spaces to move its tab to.
private struct MoveToSpaceActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let tab: BrowserTab
  @ObservedObject var browser: BrowserModel

  func body(content: Content) -> some View {
    app.spaces.filter { $0.id != tab.spaceId && browser.tabSelection == nil }.reduce(AnyView(content)) { view, space in
      AnyView(view.accessibilityAction(named: Text(verbatim: strings.t("tabs.moveToSpace", ["name": spaceName(space, strings)]))) {
        browser.moveTab(tab, to: space.id)
      })
    }
  }
}

/// A space beside the one showing while a swipe pulls it in: its name and its tabs' pictures, drawn only.
private struct SpacePreview: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.colorScheme) private var scheme
  let space: BrowserSpace
  let cardWidth: CGFloat
  let cardHeight: CGFloat
  let gap: CGFloat
  let columns: Int

  var body: some View {
    let name = spaceName(space, strings)
    // Private tabs stay out of sight, as they do in their own space's page until it shows.
    let tabs = app.allTabs.filter { $0.spaceId == space.id && !$0.private }.prefix(8)
    VStack(alignment: .leading, spacing: Space.lg) {
      HStack(spacing: Space.sm) {
        SpaceGlyph(space: space, name: name, size: 30)
        BayText(name, variant: .title).lineLimit(1)
        Spacer(minLength: 0)
      }
      .frame(minHeight: 44)
      LazyVGrid(columns: Array(repeating: GridItem(.fixed(cardWidth), spacing: gap), count: columns), alignment: .leading, spacing: Space.lg) {
        ForEach(Array(tabs), id: \.id) { tab in
          picture(tab)
            .frame(width: cardWidth, height: cardHeight)
            .background(scheme == .dark ? Color(RGBA(0x17, 0x17, 0x17)) : .white)
            .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).stroke(BayColor.hairline, lineWidth: 1 / UIScreen.main.scale))
            .shadow(color: .black.opacity(0.12), radius: 10, y: 4)
        }
      }
    }
    .padding(.horizontal, Space.gutter)
    .padding(.top, Space.sm)
    .frame(maxWidth: .infinity, alignment: .leading)
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }

  @ViewBuilder private func picture(_ tab: BrowserTab) -> some View {
    if let snapshot = tab.snapshot {
      FileImage(uri: snapshot, points: max(cardWidth, cardHeight)) { image in
        image.resizable().scaledToFill().frame(width: cardWidth, height: cardHeight, alignment: .top).clipped()
      } placeholder: { failed in
        if failed, !tab.url.isEmpty { SiteIcon(url: tab.url, size: 32) } else { Color.clear }
      }
    } else if !tab.url.isEmpty {
      SiteIcon(url: tab.url, size: 32)
    } else {
      WallpaperView(id: app.preferences.wallpaper)
    }
  }
}


private struct FolderFrames: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue(), uniquingKeysWith: { _, new in new })
  }
}
