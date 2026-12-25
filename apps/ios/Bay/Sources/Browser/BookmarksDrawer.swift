import BayCore
import BayDesign
import SwiftUI

/// The space's archived tabs by day, in the bookmarks drawer's Archive, filtered by the drawer's search: a tap brings
/// one back, its button or a swipe takes it off the list.
struct ArchiveList: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let query: String
  @State private var confirming = false

  var body: some View {
    let space = app.activeSpaceId
    let items = app.store.archive(spaceId: space)
    let needle = query.trimmingCharacters(in: .whitespaces).lowercased()
    let matches = needle.isEmpty ? items : items.filter { $0.tab.title.lowercased().contains(needle) || $0.tab.url.lowercased().contains(needle) }
    VStack(alignment: .leading, spacing: 0) {
      if items.isEmpty {
        EmptyNote(title: strings.t("archive.empty"), detail: strings.t("archive.emptyDetail"), testID: "archive-empty")
      } else {
        if matches.isEmpty {
          NoMatches(text: strings.t("archive.noMatches", ["query": needle]), testID: "archive-no-matches")
        }
        ForEach(dayGroups(matches, at: \.closedAt), id: \.id) { group in
          SectionLabel(strings.t("history.group.\(group.id)"))
          ForEach(group.entries, id: \.tab.id) { item in
            let rowTitle = pageTitle(title: item.tab.title, url: item.tab.url)
            SiteRow(
              url: item.tab.url, title: rowTitle, detail: "\(siteName(url: item.tab.url)) · \(clockTime(item.closedAt, strings.locale))",
              openLabel: strings.t("history.openLabel", ["title": rowTitle]), removeLabel: strings.t("archive.removeLabel", ["title": rowTitle]),
              testID: "archive-restore-\(item.tab.id)", removeTestID: "archive-remove-\(item.tab.id)",
              onOpen: {
                browser.closeDrawer()
                browser.restoreArchived(item.tab.id)
              },
              onRemove: { app.dispatch(.removeArchived(id: item.tab.id)) })
            .panelRow(item.tab.id)
          }
        }
        if needle.isEmpty {
          ClearFooter(
            confirming: $confirming, label: strings.t("archive.clear"), confirmLabel: strings.t("archive.clear"),
            detail: strings.t("archive.clear.detail"), keepLabel: strings.t("archive.keep"), testID: "archive-clear"
          ) { app.dispatch(.clearArchive(spaceId: space)) }
        }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("archive-screen")
  }
}

// MARK: Bookmarks

/// The bookmarks drawer: a dark panel the height of the screen sliding out over the page from the right, a sliver of
/// the page still showing at its left. On top, the space chips; below, the space's bookmarks, folders opening where
/// they sit; a + at its foot to save the page here. Its wash is the space's colour. A sideways swipe moves to the next
/// space (switching to it); a tap on the sliver, or VoiceOver's escape, puts it away. Pulling the list down shows a
/// search through every bookmark of the space. Holding a row offers renaming it in place, moving it to another folder
/// and removing it; holding and dragging it drops a link into a folder, or puts a row beside another.
struct BookmarksDrawer: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @State private var open: Set<String> = []
  @State private var shift: CGFloat = 0
  /// The search field, out once the list has been pulled down, and its words.
  @State private var searching = false
  @State private var query = ""
  @FocusState private var searchFocused: Bool
  /// The row being renamed where it sits.
  @State private var renaming: String?
  /// The row whose new folder is being picked.
  @State private var moving: BookmarkTreeRow?
  /// The row being dragged to a new place, how far it has come, and the row it would land on.
  @State private var dragging: String?
  @State private var lift: CGFloat = 0
  @State private var dropTarget: String?
  /// Where each row sits in the list, to know which one a dragged row is over.
  @State private var frames: [String: CGRect] = [:]
  /// The row held without moving, whose actions are offered.
  @State private var actionsFor: BookmarkTreeRow?
  @State private var preview: BookmarkTreeRow?
  /// The list is scrolled to its top, where pulling it down brings the search.
  @State private var atTop = true

  /// How much of the screen the panel covers; the rest is the page's sliver.
  private static let width: CGFloat = 0.86
  /// How far past its top the list is pulled before the search shows.
  private static let pullToSearch: CGFloat = 56

  var body: some View {
    let space = app.spaces.first { $0.id == app.activeSpaceId } ?? app.spaces.first
    let color = space.map { spaceColor($0.color) } ?? BayColor.muted
    let rows = app.store.bookmarkTreeRows(spaceId: app.activeSpaceId, open: Array(open))
    let needle = query.trimmingCharacters(in: .whitespaces)
    GeometryReader { geometry in
      // The screen behind is dimmed whole, status bar included, and the panel starts below the status bar, so the bar's
      // row is all the screen's rather than half screen, half panel (as the sheets leave it).
      HStack(spacing: 0) {
        Color.clear
          .contentShape(Rectangle())
          .onTapGesture(perform: browser.closeDrawer)
          .accessibilityLabel(Text(verbatim: strings.t("drawer.close")))
          .accessibilityAddTraits(.isButton)
          .accessibilityIdentifier("drawer-close")
        VStack(alignment: .leading, spacing: Space.md) {
          DrawerToggle(archive: browser.drawerArchive) { archive in
            browser.drawerArchive = archive
            query = ""
          }
          .padding(.horizontal, Space.lg)
          SpaceChips(spaces: app.spaces, chosen: app.activeSpaceId) { id in
            query = ""
            browser.switchSpace(id, announce: false)
          }
          .padding(.horizontal, Space.lg)
          ScrollView(showsIndicators: false) {
            VStack(alignment: .leading, spacing: 2) {
              // Where the list's top is, to know when it's pulled down past it.
              GeometryReader { proxy in
                Color.clear.preference(key: DrawerPull.self, value: proxy.frame(in: .named("drawer-list")).minY)
              }
              .frame(height: 0)
              if searching { searchField }
              if browser.drawerArchive {
                ArchiveList(browser: browser, query: searching ? needle : "")
              } else if searching, !needle.isEmpty {
                found(needle, rows: rows)
              } else {
                if rows.isEmpty, let space {
                  empty(spaceName(space, strings))
                }
                ForEach(rows, id: \.id) { row in
                  drawerRow(row, rows: rows)
                }
              }
            }
            .padding(.horizontal, Space.sm)
            .padding(.bottom, 80)
            .panelPosition(
              browser, panel: (browser.drawerArchive ? "archive-" : "bookmarks-") + app.activeSpaceId, query: needle,
              cleared: browser.drawerArchive ? app.store.archive(spaceId: app.activeSpaceId).isEmpty : rows.isEmpty
            )
          }
          .coordinateSpace(name: "drawer-list")
          .onPreferenceChange(DrawerRowFrames.self) { frames = $0 }
          .onPreferenceChange(DrawerPull.self) { top in
            atTop = top > -2
            if top > Self.pullToSearch { showSearch() }
          }
        }
        .padding(.top, Space.lg)
        .frame(width: geometry.size.width * Self.width)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(
          ZStack {
            Color(RGBA(0x10, 0x10, 0x12))
            LinearGradient(colors: [color.opacity(0.45), color.opacity(0.12), .clear], startPoint: .top, endPoint: .bottom)
          }
          .animation(.easeOut(duration: 0.25), value: app.activeSpaceId)
          .clipShape(RoundedCornerShape(radius: Radius.panel, corners: [.topLeft]))
        )
        .padding(.top, geometry.safeAreaInsets.top)
        .overlay(alignment: .bottomTrailing) {
          if !browser.drawerArchive { saveButton(bottom: geometry.safeAreaInsets.bottom) }
        }
        .offset(x: shift * 0.3)
        // Beside the list's own scrolling, which a plain gesture here would take over.
        .simultaneousGesture(spaceSwipe)
        .environment(\.colorScheme, .dark)
      }
      .background(Color.black.opacity(0.55))
      .ignoresSafeArea()
    }
    .accessibilityElement(children: .contain)
    .accessibilityAddTraits(.isModal)
    .accessibilityAction(.escape, browser.closeDrawer)
    .accessibilityIdentifier("bookmarks-drawer")
    .onAppear {
      open = browser.drawerOpenFolders[app.activeSpaceId] ?? []
      if let folder = browser.drawerFolder { open.insert(folder) }
    }
    .onChange(of: app.activeSpaceId) { id in
      open = browser.drawerOpenFolders[id] ?? []
      preview = nil
    }
    .baySheet(isPresented: Binding(get: { preview != nil }, set: { if !$0 { preview = nil } }), maxFraction: 0.58) {
      if let preview {
        FolderPreviewSheet(browser: browser, folderId: preview.id, title: preview.title, bookmarks: true, close: { self.preview = nil }) { item in
          browser.drawerOpenFolders[app.activeSpaceId] = open
          browser.openPreviewItem(item, bookmarks: true)
        } actions: {
          ForEach(DrawerRowAction.offered(for: preview).filter { $0 != .preview }, id: \.self) { action in
            Button(strings.t(action.label), role: action == .remove ? .destructive : nil) {
              self.preview = nil
              perform(action, on: preview)
            }
          }
        }
        .environmentObject(app)
        .environmentObject(strings)
      }
    }
    .confirmationDialog(
      actionsFor.map { $0.title.isEmpty ? displayUrl(url: $0.url) : $0.title } ?? "",
      isPresented: Binding(get: { actionsFor != nil }, set: { if !$0 { actionsFor = nil } }), titleVisibility: .visible,
      presenting: actionsFor
    ) { row in
      ForEach(DrawerRowAction.offered(for: row), id: \.self) { action in
        Button(strings.t(action.label), role: action == .remove ? .destructive : nil) { perform(action, on: row) }
      }
    }
    .baySheet(isPresented: Binding(get: { moving != nil }, set: { if !$0 { moving = nil } }), maxFraction: 0.62) {
      if let moving {
        DrawerMoveSheet(row: moving, from: parent(of: moving, in: rows)) { folder in
          app.dispatch(.moveBookmark(spaceId: app.activeSpaceId, id: moving.id, parentId: folder, index: nil))
          if folder != bookmarksRoot { open.insert(folder) }
          self.moving = nil
        }
        .environmentObject(strings)
        .environmentObject(app)
      }
    }
  }

  /// The + at the drawer's foot: saves the page showing here.
  private func saveButton(bottom: CGFloat) -> some View {
    Button {
      browser.closeDrawer()
      browser.panel = .save
    } label: {
      BayIconView(.add, size: IconSize.control, color: BayColor.foreground)
        .frame(width: 52, height: 52)
        .background(BayColor.fill, in: Circle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: strings.t("drawer.saveHere")))
    .accessibilityIdentifier("drawer-add")
    .padding(Space.lg)
    .padding(.bottom, bottom)
  }

  private func drawerRow(_ row: BookmarkTreeRow, rows: [BookmarkTreeRow]) -> some View {
    let moving = dragging == row.id
    return DrawerRow(
      row: row, current: row.url == browser.activeUrl, open: open.contains(row.id), renaming: renaming == row.id,
      targeted: dropTarget == row.id, lifted: moving
    ) {
      guard dragging == nil, actionsFor == nil, preview == nil else { return }
      if row.folder {
        withAnimation(Motion.settle.animation) {
          if open.contains(row.id) { open.remove(row.id) } else { open.insert(row.id) }
        }
      } else {
        browser.closeDrawer()
        browser.open(.url(row.url), privately: false)
      }
    } rename: { name in
      renaming = nil
      let title = name.trimmingCharacters(in: .whitespaces)
      guard let title = title.isEmpty ? nil : title, title != row.title else { return }
      app.dispatch(.renameBookmark(spaceId: app.activeSpaceId, id: row.id, title: title, url: nil))
    } perform: { action in
      perform(action, on: row)
    }
    .offset(y: moving ? lift : 0)
    .zIndex(moving ? 1 : 0)
    .background(GeometryReader { proxy in
      Color.clear.preference(key: DrawerRowFrames.self, value: [row.id: proxy.frame(in: .named("drawer-list"))])
    })
    .gesture(hold(row, rows: rows))
    .panelRow(row.id)
  }

  /// Holding a row: lifted and moved, it goes where it's let go; let go where it was, its actions are offered.
  private func hold(_ row: BookmarkTreeRow, rows: [BookmarkTreeRow]) -> some Gesture {
    LongPressGesture(minimumDuration: 0.4)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .named("drawer-list")))
      .onChanged { value in
        guard case .second(true, let drag) = value else { return }
        guard let drag else {
          Haptics.tick()
          return
        }
        if dragging == nil, abs(drag.translation.height) > 8 {
          dragging = row.id
        }
        guard dragging == row.id else { return }
        lift = drag.translation.height
        let over = frames.first { $0.key != row.id && $0.value.minY <= drag.location.y && drag.location.y < $0.value.maxY }?.key
        if over != dropTarget {
          dropTarget = over
          if over != nil { Haptics.selection() }
        }
      }
      .onEnded { value in
        guard case .second(true, _) = value else { return }
        if dragging == row.id {
          if let target = dropTarget.flatMap({ id in rows.first { $0.id == id } }) {
            _ = drop(row.id, onto: target, rows: rows)
          }
          withAnimation(Motion.settle.animation) {
            lift = 0
            dragging = nil
            dropTarget = nil
          }
        } else if row.folder {
          preview = row
        } else {
          actionsFor = row
        }
      }
  }

  /// One of a row's actions, from its menu or VoiceOver.
  private func perform(_ action: DrawerRowAction, on row: BookmarkTreeRow) {
    switch action {
    case .preview: preview = row
    case .share: browser.share(row.url)
    case .rename: renaming = row.id
    // After the menu has gone, so the sheet can come up.
    case .move: DispatchQueue.main.async { moving = row }
    case .remove: app.dispatch(.removeBookmark(spaceId: app.activeSpaceId, id: row.id))
    }
  }

  private func showSearch() {
    guard !searching else { return }
    Haptics.tick()
    withAnimation(Motion.settle.animation) { searching = true }
    searchFocused = true
  }

  /// The search field over the list, with a button that puts it away again.
  private var searchField: some View {
    HStack(spacing: Space.sm) {
      BayIconView(.search, size: IconSize.small, color: BayColor.muted)
      TextField(strings.t(browser.drawerArchive ? "archive.search" : "bookmarks.search"), text: $query)
        .focused($searchFocused)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.search)
        .accessibilityIdentifier("drawer-search")
      Button {
        query = ""
        searchFocused = false
        withAnimation(Motion.settle.animation) { searching = false }
      } label: {
        BayIconView(.close, size: IconSize.small, color: BayColor.muted).frame(width: 32, height: 32).contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: strings.t("search.clear")))
      .accessibilityIdentifier("drawer-search-close")
    }
    .padding(.leading, Space.lg)
    .padding(.trailing, Space.xs)
    .frame(minHeight: 44)
    .background(BayColor.fill, in: Capsule())
    .padding(.bottom, Space.sm)
    .transition(.move(edge: .top).combined(with: .opacity))
  }

  /// What the search finds in the space, whichever folder it's in; a folder found opens where it sits.
  @ViewBuilder private func found(_ needle: String, rows: [BookmarkTreeRow]) -> some View {
    let listing = app.store.bookmarkListing(spaceId: app.activeSpaceId, folderId: bookmarksRoot, query: needle)
    if listing.rows.isEmpty {
      BayText(strings.t("bookmarks.noMatches", ["query": needle]), variant: .callout, tone: .muted)
        .padding(Space.lg)
        .accessibilityIdentifier("drawer-no-matches")
    }
    ForEach(listing.rows, id: \.node.id) { found in
      switch found.node {
      case .url(let id, _, let title, let url, _):
        drawerRow(BookmarkTreeRow(id: id, folder: false, title: title, url: url, depth: 0, links: 0, open: false), rows: rows)
      case .folder(let id, _, let title, _, _):
        DrawerRow(
          row: BookmarkTreeRow(id: id, folder: true, title: title, url: "", depth: 0, links: found.links, open: false), current: false,
          open: false, renaming: false
        ) {
          query = ""
          searchFocused = false
          searching = false
          open.insert(id)
        }
        .panelRow(id)
      }
    }
  }

  /// The folder a row sits in: the nearest folder above it one step out, or the top of the list.
  private func parent(of row: BookmarkTreeRow, in rows: [BookmarkTreeRow]) -> String {
    guard row.depth > 0, let index = rows.firstIndex(where: { $0.id == row.id }) else { return bookmarksRoot }
    return rows[..<index].last { $0.depth == row.depth - 1 }?.id ?? bookmarksRoot
  }

  /// A dragged row let go over `target`: a link over a folder goes into it; otherwise it goes beside the target, after
  /// it when dragged down, so folders reorder among folders (Move puts one inside another).
  private func drop(_ id: String, onto target: BookmarkTreeRow, rows: [BookmarkTreeRow]) -> Bool {
    guard id != target.id else { return false }
    let space = app.activeSpaceId
    let draggedFolder = rows.first { $0.id == id }?.folder ?? false
    if target.folder, !draggedFolder {
      app.dispatch(.moveBookmark(spaceId: space, id: id, parentId: target.id, index: nil))
      open.insert(target.id)
    } else {
      // After the target when dragged down to it, before it when dragged up.
      let from = rows.firstIndex { $0.id == id }
      let to = rows.firstIndex { $0.id == target.id }
      let after = from.flatMap { from in to.map { from < $0 } } ?? false
      guard let place = app.store.bookmarkDrop(spaceId: space, id: id, target: target.id, after: after) else { return false }
      app.dispatch(.moveBookmark(spaceId: space, id: id, parentId: place.parentId, index: place.index))
    }
    Haptics.commit()
    return true
  }

  /// Nothing saved in this space: say so, and offer to save the page here.
  private func empty(_ name: String) -> some View {
    VStack(alignment: .leading, spacing: Space.md) {
      BayText(strings.t("drawer.empty", ["space": name]), variant: .callout, tone: .muted)
      PillButton(strings.t("drawer.saveHere")) {
        browser.closeDrawer()
        browser.panel = .save
      }
      .accessibilityIdentifier("drawer-empty-save")
    }
    .padding(Space.lg)
  }

  /// Sideways across the list: the space before or after, switched to. Down from the list's top: the search.
  private var spaceSwipe: some Gesture {
    DragGesture(minimumDistance: 24)
      .onChanged { value in
        // A row being moved keeps the drag to itself.
        guard dragging == nil else { return }
        guard abs(value.translation.width) > abs(value.translation.height) else {
          if atTop, value.translation.height > Self.pullToSearch { showSearch() }
          return
        }
        shift = value.translation.width
      }
      .onEnded { value in
        defer { withAnimation(Motion.settle.animation) { shift = 0 } }
        guard dragging == nil, abs(value.translation.width) > abs(value.translation.height), abs(value.translation.width) > 80,
          let index = app.spaces.firstIndex(where: { $0.id == app.activeSpaceId })
        else { return }
        let next = index + (value.translation.width < 0 ? 1 : -1)
        guard app.spaces.indices.contains(next) else { return }
        open = []
        query = ""
        Haptics.commit()
        browser.switchSpace(app.spaces[next].id, announce: false)
      }
  }
}

/// The top of a space's bookmarks, the folder everything else sits in.
private let bookmarksRoot = "bookmarks"

/// How far the drawer's list sits below its top: past zero while it's pulled down.
private struct DrawerPull: PreferenceKey {
  static let defaultValue: CGFloat = 0
  static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

/// Where each drawer row sits in the list.
private struct DrawerRowFrames: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue()) { $1 }
  }
}

/// What holding a drawer row offers.
private enum DrawerRowAction: CaseIterable {
  case preview, share, rename, move, remove

  var label: String {
    switch self {
    case .preview: return "folder.preview"
    case .share: return "drawer.share"
    case .rename: return "drawer.rename"
    case .move: return "drawer.move"
    case .remove: return "drawer.remove"
    }
  }

  /// A link can be shared; anything can be renamed, moved or removed.
  static func offered(for row: BookmarkTreeRow) -> [DrawerRowAction] {
    allCases.filter { row.folder ? $0 != .share : $0 != .preview }
  }
}

/// One row of the drawer: a folder with its count, turning to show it's open, or a link with its site's icon. The page
/// showing sits on a light wash; a row being moved is lifted, and the row it would land on is lit. While it's being
/// renamed its name is a field. Its hold (the menu, moving it) is the drawer's; VoiceOver gets the same actions by name.
private struct DrawerRow: View {
  @EnvironmentObject private var strings: Strings
  let row: BookmarkTreeRow
  let current: Bool
  let open: Bool
  let renaming: Bool
  var targeted = false
  var lifted = false
  let action: () -> Void
  var rename: (String) -> Void = { _ in }
  /// Nil for a row that only opens (a folder the search found).
  var perform: ((DrawerRowAction) -> Void)?
  @State private var name = ""
  @FocusState private var naming: Bool

  var body: some View {
    let title = row.title.isEmpty ? displayUrl(url: row.url) : row.title
    if renaming {
      HStack(spacing: Space.md) {
        icon
        TextField(title, text: $name)
          .focused($naming)
          .submitLabel(.done)
          .onSubmit { rename(name) }
          .accessibilityLabel(Text(verbatim: strings.t("drawer.rename")))
          .accessibilityIdentifier("drawer-rename-field")
      }
      .padding(.leading, Space.md + CGFloat(row.depth) * Space.lg)
      .padding(.trailing, Space.md)
      .frame(minHeight: 46)
      .background(Color.white.opacity(0.1), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
      .onAppear {
        name = row.title
        DispatchQueue.main.async { naming = true }
      }
      // Tapping elsewhere keeps the name typed so far.
      .onChange(of: naming) { focused in
        if !focused { rename(name) }
      }
    } else {
      content(title)
    }
  }

  @ViewBuilder private var icon: some View {
    if row.folder {
      BayIconView(.folder, size: IconSize.row, color: BayColor.foreground).frame(width: 24)
    } else {
      SiteIcon(url: row.url, size: 24, bare: true)
    }
  }

  private func content(_ title: String) -> some View {
    HStack(spacing: Space.md) {
      icon
      BayText(title, weight: row.folder ? .semibold : .regular).lineLimit(1)
      Spacer(minLength: 0)
      if row.folder {
        if row.links > 0 { BayText("\(row.links)", variant: .footnote, tone: .muted) }
        BayIconView(.chevron, size: IconSize.inline, color: BayColor.muted).rotationEffect(.degrees(open ? 90 : 0))
      }
    }
    .padding(.leading, Space.md + CGFloat(row.depth) * Space.lg)
    .padding(.trailing, Space.md)
    .frame(minHeight: 46)
    .background(
      targeted ? BayColor.accent.opacity(0.3) : lifted ? PrivateColor.fill : current ? Color.white.opacity(0.1) : .clear,
      in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    )
    .scaleEffect(lifted ? 1.03 : 1)
    .elevation(.lifted, shown: lifted)
    .contentShape(Rectangle())
    .onTapGesture(perform: action)
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(.isButton)
    .accessibilityLabel(Text(verbatim: row.folder ? "\(row.title), \(row.links == 1 ? strings.t("drawer.linksOne") : strings.t("drawer.links", ["count": "\(row.links)"]))" : row.title))
    .accessibilityHint(Text(verbatim: row.folder ? strings.t(open ? "drawer.closeFolder" : "drawer.openFolder", ["title": row.title]) : ""))
    .accessibilityAction(.default, action)
    .modifier(DrawerRowActions(row: row, perform: perform))
    .accessibilityIdentifier("drawer-row-\(row.id)")
  }
}

/// A row's actions for VoiceOver, by name, where the row has them.
private struct DrawerRowActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let row: BookmarkTreeRow
  let perform: ((DrawerRowAction) -> Void)?

  func body(content: Content) -> some View {
    if let perform {
      DrawerRowAction.offered(for: row).reduce(AnyView(content)) { view, action in
        AnyView(view.accessibilityAction(named: Text(verbatim: strings.t(action.label))) { perform(action) })
      }
    } else {
      content
    }
  }
}

/// Where a drawer row moves to: the space's folders, the one it's in ticked. A folder can't go inside itself.
private struct DrawerMoveSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let row: BookmarkTreeRow
  let from: String
  let onMove: (String) -> Void

  var body: some View {
    let title = strings.t("drawer.moveTitle")
    ChoiceSheet(
      title: title, testID: "drawer-move", words: strings.sheetWords(title),
      choices: targets.map { choice in
        let top = choice.id == bookmarksRoot
        return Choice(
          id: choice.id, label: top ? strings.t("save.topOfList") : choice.title, testID: "drawer-move-\(choice.id)",
          icon: top ? .bookmark : .folder, depth: max(0, Int(choice.depth) - 1))
      },
      selected: from, onClose: { onMove(from) }, choose: onMove)
  }

  /// The space's folders, less the row itself and what's inside it when it's a folder.
  private var targets: [BookmarkFolderChoice] {
    var inside: UInt32?
    return app.store.bookmarkFolders(spaceId: app.activeSpaceId).filter { choice in
      if let depth = inside {
        if choice.depth > depth { return false }
        inside = nil
      }
      if choice.id == row.id {
        inside = choice.depth
        return false
      }
      return true
    }
  }
}

/// Bookmarks or the archive, side by side at the drawer's top.
private struct DrawerToggle: View {
  @EnvironmentObject private var strings: Strings
  let archive: Bool
  let choose: (Bool) -> Void

  var body: some View {
    HStack(spacing: 0) {
      segment(false, strings.t("drawer.title"), testID: "drawer-bookmarks")
      segment(true, strings.t("archive.title"), testID: "drawer-archive")
    }
    .padding(3)
    .frame(height: 40)
    .background(BayColor.fill, in: Capsule())
    .animation(.easeOut(duration: 0.18), value: archive)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("drawer-toggle")
  }

  private func segment(_ isArchive: Bool, _ label: String, testID: String) -> some View {
    let picked = isArchive == archive
    return Button {
      guard !picked else { return }
      choose(isArchive)
    } label: {
      BayText(label, variant: .subhead, weight: .semibold, tone: picked ? .default : .muted).lineLimit(1)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(picked ? BayColor.background : .clear, in: Capsule())
        .contentShape(Capsule())
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityAddTraits(picked ? [.isSelected, .isButton] : .isButton)
    .accessibilityIdentifier(testID)
  }
}

// MARK: Panel scroll positions
