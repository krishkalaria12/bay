import BayCore
import BayDesign
import SwiftUI

/// The top of a space's bookmarks, the folder everything else sits in.
let bookmarksRoot = "bookmarks"

/// The space's bookmarks, folders opening where they sit. Holding a row picks it, and holding and dragging it drops a
/// link into a folder, or puts a row beside another. A search looks through every folder.
struct LibraryBookmarks: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @ObservedObject var library: LibraryState
  /// The row being dragged to a new place, how far it has come, whether a finger holds one, and the row it would land on.
  @State private var dragging: String?
  @State private var lift: CGFloat = 0
  @State private var holding = false
  @State private var dropTarget: String?
  /// Where each row sits on the screen, to know which one a dragged row is over.
  @State private var frames = RowFrames()

  private var space: String { app.activeSpaceId }

  var body: some View {
    LibraryList(library: library, place: library.needle.isEmpty ? "bookmarks-\(space)" : nil, focus: library.renaming) {
      LazyVStack(alignment: .leading, spacing: 2) {
        if !library.needle.isEmpty {
          found
        } else {
          let rows = browser.bookmarksShown
          if rows.isEmpty { empty }
          ForEach(rows, id: \.id) { row(for: $0, rows: rows) }
        }
      }
    }
    .onPreferenceChange(BookmarkFrames.self) { frames.rects = $0 }
    .onChange(of: holding) { if !$0 { endDrag() } }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("bookmarks-screen")
  }

  private func row(for row: BookmarkTreeRow, rows: [BookmarkTreeRow]) -> some View {
    let moving = dragging == row.id
    return BookmarkRow(
      row: row, picked: library.selected?.contains(row.id), current: row.url == browser.activeUrl, open: isOpen(row.id),
      renaming: library.renaming == row.id, targeted: dropTarget == row.id, lifted: moving
    ) {
      guard dragging == nil else { return }
      if library.selected != nil {
        Haptics.selection()
        library.pick(row.id)
      } else if row.folder {
        withAnimation(Motion.settle.animation) { toggle(row.id) }
      } else {
        browser.closeDrawer()
        browser.open(.url(row.url), privately: false)
      }
    } rename: { name in
      library.renaming = nil
      let title = name.trimmingCharacters(in: .whitespaces)
      guard !title.isEmpty, title != row.title else { return }
      app.dispatch(.renameBookmark(spaceId: space, id: row.id, title: title, url: nil))
    } perform: { action in
      switch action {
      case .remove: browser.removeFromLibrary([row.id], part: .bookmarks)
      case .rename: library.renaming = row.id
      case .share: browser.share(row.url)
      case .select: library.pick(row.id)
      }
    }
    .offset(y: moving ? lift : 0)
    .zIndex(moving ? 1 : 0)
    .background(GeometryReader { proxy in
      Color.clear.preference(key: BookmarkFrames.self, value: [row.id: proxy.frame(in: .global)])
    })
    .holdDrag(after: 0.4, isActive: $holding, enabled: library.selected == nil, onChanged: { carry(row, $0) }, onEnded: { letGo(row, rows: rows) })
    .transition(.opacity)
  }

  /// Holding a row: lifted and moved, it goes where it's let go; let go where it was, it's picked.
  private func carry(_ row: BookmarkTreeRow, _ finger: HeldFinger?) {
    guard let finger else { return Haptics.tick() }
    if dragging == nil, abs(finger.translation.height) > 8 { dragging = row.id }
    guard dragging == row.id else { return }
    lift = finger.translation.height
    let over = frames.rects.first { $0.key != row.id && $0.value.minY <= finger.location.y && finger.location.y < $0.value.maxY }?.key
    if over != dropTarget {
      dropTarget = over
      if over != nil { Haptics.selection() }
    }
  }

  private func letGo(_ row: BookmarkTreeRow, rows: [BookmarkTreeRow]) {
    guard dragging == row.id else { return library.pick(row.id) }
    if let target = dropTarget.flatMap({ id in rows.first { $0.id == id } }) { drop(row, onto: target, rows: rows) }
  }

  /// Also when the hold was taken away, which leaves the row where it was.
  private func endDrag() {
    guard dragging != nil else { return }
    withAnimation(Motion.settle.animation) {
      lift = 0
      dragging = nil
      dropTarget = nil
    }
  }

  private func isOpen(_ id: String) -> Bool { library.folders[space]?.contains(id) == true }

  private func toggle(_ id: String) {
    if library.folders[space, default: []].remove(id) == nil { library.folders[space, default: []].insert(id) }
  }

  /// What the search finds in the space, whichever folder it's in; a folder found opens where it sits.
  @ViewBuilder private var found: some View {
    let listing = app.store.bookmarkListing(spaceId: space, folderId: bookmarksRoot, query: library.needle)
    if listing.rows.isEmpty {
      NoMatches(text: strings.t("bookmarks.noMatches", ["query": library.needle]), testID: "bookmarks-no-matches")
    }
    ForEach(listing.rows, id: \.node.id) { found in
      switch found.node {
      case .url(let id, _, let title, let url, _):
        row(for: BookmarkTreeRow(id: id, folder: false, title: title, url: url, depth: 0, links: 0, open: false), rows: [])
      case .folder(let id, _, let title, _, _):
        BookmarkRow(
          row: BookmarkTreeRow(id: id, folder: true, title: title, url: "", depth: 0, links: found.links, open: false),
          picked: library.selected?.contains(id), current: false, open: false, renaming: false
        ) {
          guard library.selected == nil else { return library.pick(id) }
          library.query = ""
          library.folders[space, default: []].insert(id)
        }
      }
    }
  }

  /// A dragged row let go over `target`: a link over a folder goes into it; otherwise it goes beside the target, after
  /// it when dragged down, so folders reorder among folders (Move puts one inside another).
  private func drop(_ row: BookmarkTreeRow, onto target: BookmarkTreeRow, rows: [BookmarkTreeRow]) {
    guard row.id != target.id else { return }
    if target.folder, !row.folder {
      app.dispatch(.moveBookmark(spaceId: space, id: row.id, parentId: target.id, index: nil))
      library.folders[space, default: []].insert(target.id)
    } else {
      guard let from = rows.firstIndex(where: { $0.id == row.id }), let to = rows.firstIndex(where: { $0.id == target.id }),
            let place = app.store.bookmarkDrop(spaceId: space, id: row.id, target: target.id, after: from < to) else { return Haptics.reject() }
      app.dispatch(.moveBookmark(spaceId: space, id: row.id, parentId: place.parentId, index: place.index))
    }
    Haptics.commit()
  }

  /// Nothing saved in this space: how bookmarks get here, and both ways to start.
  private var empty: some View {
    let name = app.spaces.first { $0.id == space }.map { spaceName($0, strings) } ?? ""
    return LibraryEmpty(
      icon: .bookmark, title: strings.t("drawer.empty", ["space": name]), detail: strings.t("bookmarks.emptyDetail"), testID: "bookmarks-empty"
    ) {
      if browser.hasPage {
        PillButton(strings.t("drawer.saveHere")) {
          browser.closeDrawer()
          browser.panel = .save
        }
        .accessibilityIdentifier("drawer-empty-save")
      }
      PillButton(strings.t("bookmarks.import")) {
        browser.closeDrawer()
        browser.panel = .import
      }
      .accessibilityIdentifier("drawer-empty-import")
    }
  }
}

extension BookmarkNode {
  var id: String {
    switch self {
    case .url(let id, _, _, _, _), .folder(let id, _, _, _, _): return id
    }
  }
}

/// Where each bookmark's row sits in the list.
private struct BookmarkFrames: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue()) { $1 }
  }
}

/// What a screen reader can do to a row besides opening it.
private enum BookmarkAction: CaseIterable {
  case share, rename, select, remove

  var label: String {
    switch self {
    case .share: return "drawer.share"
    case .rename: return "drawer.rename"
    case .select: return "tabGroup.select"
    case .remove: return "drawer.remove"
    }
  }
}

/// One row of the bookmarks: a folder with its count, turning to show it's open, or a link with its site's icon. The
/// page showing sits on a light wash; a row being moved is lifted, and the row it would land on is lit. While it's being
/// renamed its name is a field.
private struct BookmarkRow: View {
  @EnvironmentObject private var strings: Strings
  let row: BookmarkTreeRow
  /// Nil while no rows are being picked.
  let picked: Bool?
  let current: Bool
  let open: Bool
  let renaming: Bool
  var targeted = false
  var lifted = false
  let action: () -> Void
  var rename: (String) -> Void = { _ in }
  /// Nil for a row that only opens (a folder the search found).
  var perform: ((BookmarkAction) -> Void)?
  @State private var name = ""
  @FocusState private var naming: Bool
  @Environment(\.dynamicTypeSize) private var textSize

  private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: Radius.control, style: .continuous) }

  var body: some View {
    let title = row.title.isEmpty ? displayUrl(url: row.url) : row.title
    if renaming {
      HStack(spacing: Space.md) {
        icon
        TextField(title, text: $name)
          .font(TextVariant.body.font(sizeCategory: textSize))
          .focused($naming)
          .submitLabel(.done)
          .onSubmit { rename(name) }
          .accessibilityLabel(Text(verbatim: strings.t("drawer.rename")))
          .accessibilityIdentifier("drawer-rename-field")
      }
      .modifier(Indented(depth: row.depth))
      .background(BayColor.fill, in: shape)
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
      BayIconView(.folder, size: IconSize.row).frame(width: 28)
    } else {
      SiteIcon(url: row.url)
    }
  }

  private func content(_ title: String) -> some View {
    HStack(spacing: Space.md) {
      if let picked { PickMark(picked: picked) }
      icon
      BayText(title, variant: .callout, weight: row.folder ? .semibold : .regular).lineLimit(textSize.isAccessibilitySize ? 2 : 1)
      Spacer(minLength: 0)
      if row.folder {
        if row.links > 0 { BayText("\(row.links)", variant: .footnote, tone: .muted) }
        BayIconView(.chevron, size: IconSize.inline, color: BayColor.muted).rotationEffect(.degrees(open ? 90 : 0))
      }
    }
    .modifier(Indented(depth: row.depth))
    .background(targeted ? BayColor.accent.opacity(0.3) : picked == true ? BayColor.accent.opacity(0.14) : current ? BayColor.fill : .clear, in: shape)
    .background(lifted ? BayColor.surface : .clear, in: shape)
    .scaleEffect(lifted ? 1.03 : 1)
    .elevation(.lifted, shown: lifted)
    .contentShape(Rectangle())
    .onTapGesture(perform: action)
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(picked == true ? [.isButton, .isSelected] : .isButton)
    .accessibilityLabel(Text(verbatim: row.folder ? "\(row.title), \(count)" : title))
    .accessibilityHint(Text(verbatim: row.folder ? strings.t(open ? "drawer.closeFolder" : "drawer.openFolder", ["title": row.title]) : ""))
    .accessibilityAction(.default, action)
    .modifier(BookmarkRowActions(folder: row.folder, perform: perform))
    .accessibilityIdentifier("drawer-row-\(row.id)")
    .animation(Motion.tint, value: picked)
  }

  private var count: String {
    row.links == 1 ? strings.t("drawer.linksOne") : strings.t("drawer.links", ["count": "\(row.links)"])
  }
}

private struct Indented: ViewModifier {
  let depth: UInt32

  func body(content: Content) -> some View {
    content
      .padding(.leading, Space.md + CGFloat(depth) * Space.lg)
      .padding(.trailing, Space.md)
      .padding(.vertical, Space.xs)
      .frame(minHeight: 48)
  }
}

/// A row's actions for screen readers, by name, where the row has them. Only a link can be shared.
private struct BookmarkRowActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let folder: Bool
  let perform: ((BookmarkAction) -> Void)?

  func body(content: Content) -> some View {
    if let perform {
      BookmarkAction.allCases.filter { !folder || $0 != .share }.reduce(AnyView(content)) { view, action in
        AnyView(view.accessibilityAction(named: Text(verbatim: strings.t(action.label))) { perform(action) })
      }
    } else {
      content
    }
  }
}
