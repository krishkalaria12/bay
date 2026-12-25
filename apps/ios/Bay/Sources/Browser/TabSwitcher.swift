import BayCore
import BayDesign
import SwiftUI

/// A scroll view clamps its offset immediately when a grid loses a row. Release that
/// row's height over the same animation as the cards moving into their new slots.
private struct TabGridHeight: AnimatableModifier {
  let rows: CGFloat
  let pitch: CGFloat
  nonisolated var animatableData: CGFloat

  init(rows: Int, pitch: CGFloat) {
    self.rows = CGFloat(rows)
    self.pitch = pitch
    animatableData = CGFloat(rows)
  }

  func body(content: Content) -> some View {
    content.padding(.bottom, max(0, animatableData - rows) * pitch)
  }
}

/// The tab view as a space's page: its name over a wash of its colour, the pinned sites, its folders, and its tabs as
/// a grid of cards. A sideways swipe moves to the next space, the page following the finger with the next space drawn
/// beside it and the colours blending; past the first or last space it stretches. The bar below switches spaces too.
struct TabSwitcher: View {
  @Environment(\.accessibilityReduceMotion) var reduceMotion
  @Environment(\.dynamicTypeSize) private var textSize
  @EnvironmentObject var strings: Strings
  @EnvironmentObject var app: AppModel
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  @StateObject var cardDrag = TabDrop()
  @State private var shift: CGFloat = 0
  @State private var cardNames = CardNames()
  @State private var pinnedHeight: CGFloat = 0
  @State private var feeds: [FeedFolder] = []
  @State private var addingFeed = false
  @State private var revealedCards: [String: UUID]?
  @State var viewportHeight: CGFloat = 0
  @State var previewAnchor: CGFloat = 0
  @State var folderFrames: [String: CGRect] = [:]
  /// A folder name being typed: a new folder, or one being renamed where it sits.
  @State var naming: FolderNaming?
  /// A pin or a folder held without moving, whose actions are offered.
  @State var pinActions: PinnedSite?
  @State var folderActions: BrowserFolder?
  /// The pinned row being dragged, how far it has come, and what it would land on ("top", "folder:<id>", "pin:<id>").
  @GestureState var holdingPin = false
  /// Keep a recognized hold through finger-up, including the turn SwiftUI resets its gesture state.
  @State var heldRow: String?
  @State var draggingPin: String?
  @State var pinLift: CGFloat = 0
  @State var pinTarget: String?
  @State var pinFrames: [String: CGRect] = [:]
  /// The folder being dragged among the others, how far it has come, and the folder it would land beside.
  @State var draggingFolder: String?
  @State var folderLift: CGFloat = 0
  @State var folderTarget: String?

  private enum GridAnchor { case bottom }
  static let essentialColumns = 3
  static let gap = TabGridLayout.gap
  /// What the bar takes at the foot of the list, with room between it and the last cards.
  static let foot = BarSize.height + BarSize.bottom + Space.lg

  var body: some View {
    let spaces = app.spaces
    let index = spaces.firstIndex { $0.id == app.activeSpaceId }
    let space = index.map { spaces[$0] } ?? spaces.first
    let color = spaceColor(space?.color ?? .gray)
    // The space the swipe is pulling in, and how far it has come.
    let coming = neighbour(index, toward: shift)
    let progress = coming == nil ? 0 : min(1, abs(shift) / Self.pageWidth)
    ZStack(alignment: .top) {
      wash(color).opacity(1 - progress)
      if let coming { wash(spaceColor(coming.color)).opacity(progress) }
      GeometryReader { geometry in
        VStack(spacing: 0) {
          Group {
            if let space { header(space) }
          }
          .frame(minHeight: TabViewHeader.height)
          .padding(.horizontal, Space.gutter)
          .padding(.vertical, Space.sm)
          cards(width: geometry.size.width - 2 * Space.gutter)
        }
        .onPreferenceChange(PinFrames.self) { pinFrames = $0 }
        .onPreferenceChange(TabTargetFrames.self) { cardDrag.frames = $0 }
        .offset(x: shift)
        if shift != 0, let index {
          if index > 0 {
            NeighbourSpace(space: spaces[index - 1]).offset(x: shift - geometry.size.width)
          }
          if index < spaces.count - 1 {
            NeighbourSpace(space: spaces[index + 1]).offset(x: shift + geometry.size.width)
          }
        }
      }
    }
    // Beside the list's scrolling: as a plain gesture it only heard the drag once the list let go, at its end.
    .simultaneousGesture(spaceSwipe)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("tab-switcher")
    .accessibilityAction(.escape) { browser.lift.close() }
    .background(pinMenu)
    .modifier(TabMoveConfirmation(browser: browser))
    .onChange(of: app.activeSpaceId) { _ in
      resetSwitcher()
      addingFeed = false
      reloadFeeds()
    }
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
      if !browser.tabsUp { resetSwitcher() }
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

  /// The header; while a tab is carried it is the place to pin it, and while a pin is, the place to unpin it.
  @ViewBuilder private func header(_ space: BrowserSpace) -> some View {
    if cardDrag.source != nil, !hasPinned {
      dropPlace("tabGroup.drop", over: cardDrag.target == .top)
        .overlay(alignment: .bottom) { insertionLine(cardDrag.target == .top) }
        .tabTarget(.top)
    } else if draggingPin != nil {
      dropPlace("tabGroup.unpin", over: pinTarget == "unpin").background(frame("unpin"))
    } else {
      TabViewHeader(browser: browser, space: space, onFeed: { addingFeed = true }, onSettings: onSettings)
        .disabled(browser.tabSelection != nil)
    }
  }

  private func dropPlace(_ words: String, over: Bool) -> some View {
    BayText(strings.t(words), variant: .footnote, weight: .medium)
      .frame(maxWidth: .infinity, minHeight: TabViewHeader.height)
      .background(dropWash(over))
      .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
  }

  private var hasPinned: Bool {
    !app.folders.isEmpty || naming != nil || app.pins.contains { $0.kind == .row }
  }

  /// The list: few tabs stand at its foot, by the bar, with the pinned ones right above them; more than fit scroll.
  private func cards(width: CGFloat) -> some View {
    let tabs = browser.switcherTabs
    let names = cardNames.of(tabs)
    let lines: CGFloat = names.values.contains { $0.site != nil } ? 2 : 1
    let layout = TabGridLayout(width: width, caption: TextVariant.caption.line(textSize) * lines)
    return GeometryReader { geometry in
      let height = geometry.size.height
      ScrollViewReader { reader in
        ScrollView(showsIndicators: false) {
          VStack(alignment: .leading, spacing: Space.lg) {
            pinned(width: width)
            if tabs.isEmpty {
              NoTabs()
            } else {
              tabGrid(tabs, names: names, layout: layout, room: height - Space.sm - Self.foot)
            }
          }
          .padding(.top, Space.sm)
          .padding(.bottom, Self.foot)
          .frame(width: width)
          .frame(minHeight: height, alignment: .bottom)
          .padding(.horizontal, Space.gutter)
          .background(TabScrollHost(drag: cardDrag))
          .background { Color.clear.contentShape(Rectangle()).onTapGesture(perform: leave) }
          // A permanent target outside the lazy grid includes the clearance for the bottom controls.
          .overlay(alignment: .bottom) { Color.clear.frame(height: 1).id(GridAnchor.bottom) }
        }
        .mask(topFade.ignoresSafeArea(edges: .bottom))
        .coordinateSpace(name: "switcher-viewport")
        .onAppear { viewportHeight = height }
        .onChange(of: height) { viewportHeight = $0 }
        .overlay { PairDropEdges(drag: cardDrag, browser: browser) }
        .onPreferenceChange(FolderFrames.self) { folderFrames = $0 }
        .onChange(of: app.activeSpaceId) { _ in
          // Once the space's own cards are laid out.
          DispatchQueue.main.async { reader.scrollTo(gridAnchor(app.activeTabId), anchor: .center) }
        }
        // Opened from a page, on that page's card, so the page has its card to shrink into.
        .onAppear {
          reloadFeeds()
          revealedCards = browser.restoredCards
          if let saved = browser.pinPreviewReturn, saved.space == app.activeSpaceId {
            browser.pinPreviewReturn = nil
            reader.scrollTo("folder-" + saved.folder, anchor: UnitPoint(x: 0.5, y: saved.anchor))
          } else {
            reader.scrollTo(gridAnchor(app.activeTabId), anchor: .center)
          }
        }
        .onChange(of: browser.restoredCards) { restored in reveal(restored, reader) }
      }
    }
  }

  /// Cards scrolled under the header go out softly.
  private var topFade: some View {
    VStack(spacing: 0) {
      LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: Space.sm)
      Color.black
    }
  }

  /// A middle insertion leaves the current viewport alone. When the last row returns, reveal
  /// its entire height, including the bottom controls, after the grid has committed its layout.
  private func reveal(_ restored: [String: UUID], _ reader: ScrollViewProxy) {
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

  /// What the space keeps above its tabs.
  @ViewBuilder private func pinned(width: CGFloat) -> some View {
    let essentials = app.pins.filter { $0.kind == .essential }
    let hasFeeds = browser.tabSelection == nil && browser.activeTab?.private == false && (!feeds.isEmpty || addingFeed)
    if !essentials.isEmpty || hasPinned || hasFeeds {
      VStack(alignment: .leading, spacing: Space.lg) {
        if !essentials.isEmpty {
          essentialTiles(essentials, width: floor((width - Self.gap * CGFloat(Self.essentialColumns - 1)) / CGFloat(Self.essentialColumns)))
        }
        if hasPinned { pinnedRows(app.pins.filter { $0.kind == .row }) }
        if hasFeeds {
          FeedFolders(browser: browser, space: app.activeSpaceId, folders: feeds, adding: $addingFeed, reload: reloadFeeds)
            .id(app.activeSpaceId)
        }
      }
      .disabled(browser.tabSelection != nil)
      .background(GeometryReader { proxy in
        Color.clear
          .onAppear { pinnedHeight = proxy.size.height + Space.lg }
          .onChange(of: proxy.size.height) { pinnedHeight = $0 + Space.lg }
          .onDisappear { pinnedHeight = 0 }
      })
    }
  }

  private func reloadFeeds() {
    feeds = app.store.feedFolders(space: app.activeSpaceId)
  }

  /// A tap beside the cards goes back to the page; with a name or an address being typed it only ends that.
  private func leave() {
    guard browser.tabSelection == nil else { return }
    if naming != nil || addingFeed {
      UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    } else {
      browser.lift.close()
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

  private func tabGrid(_ tabs: [BrowserTab], names: [String: CardTitle], layout: TabGridLayout, room: CGFloat) -> some View {
    let items = TabGridItem.items(tabs, groups: app.tabGroups, pairs: browser.tabSelection == nil ? app.tabPairs : [])
    let leading = layout.leading(cards: items.count, above: pinnedHeight, room: room)
    let (width, height) = (layout.card.width, layout.card.height)
    return LazyVGrid(columns: layout.items, alignment: .leading, spacing: Space.lg) {
      ForEach(0..<leading, id: \.self) { _ in Color.clear.frame(width: width, height: 1).accessibilityHidden(true) }
      ForEach(items) { item in
        if let pair = item.pair {
          PairCard(browser: browser, pair: pair, width: width, height: height).id(item.id)
        } else if let tab = item.tab {
          let restored = browser.restoredCards[tab.id]
          let revealLast = !reduceMotion && tab.id == tabs.last?.id && restored != nil
          let waiting = revealLast && revealedCards != nil && revealedCards?[tab.id] != restored
          TabCard(tab: tab, name: names[tab.id], index: item.index, count: tabs.count, layout: layout,
                  active: tab.id == app.activeTabId, browser: browser, lift: browser.lift,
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
    .modifier(TabGridHeight(rows: (leading + items.count + layout.columns - 1) / layout.columns, pitch: layout.cell + Space.lg))
    .animation(reduceMotion ? nil : .easeInOut(duration: 0.28), value: items.map(\.id))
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
        Haptics.commit()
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

}
