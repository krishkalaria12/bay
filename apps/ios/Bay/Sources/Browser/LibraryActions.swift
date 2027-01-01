import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// What can be done with the rows picked, in place of the Library's search and parts.
struct LibraryActions: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @ObservedObject var library: LibraryState
  @State private var moving = false
  @State private var preview: BookmarkTreeRow?
  @State private var copying: String?

  private var picked: Set<String> { library.selected ?? [] }

  var body: some View {
    HStack(spacing: Space.sm) {
      switch library.part {
      case .bookmarks:
        if let only = onlyBookmark {
          if only.folder {
            action(.visibility, "folder.preview", "preview") { preview = only }
            if !browser.inPrivate {
              action(.copy, "save.newSpace", "space-copy") { copying = only.id }
            }
          } else {
            action(.share, "drawer.share", "share") { done { browser.share(only.url) } }
          }
          action(.edit, "drawer.rename", "rename") {
            library.selected = nil
            library.renaming = only.id
          }
        }
        action(.folder, "drawer.move", "move") { moving = true }
      case .history:
        action(.tabs, "library.open", "open", perform: browser.openSelectedHistory)
        if picked.count == 1, let url = picked.first { action(.share, "drawer.share", "share") { done { browser.share(url) } } }
      case .downloads:
        if let file = onlyDownload, file.state == .finished {
          action(.file, "library.open", "open") { done { browser.openDownload(file) } }
        }
      case .archive:
        action(.undo, "library.open", "restore", perform: browser.restoreSelectedArchive)
      }
      action(.delete, "drawer.remove", "remove", danger: true) {
        browser.removeFromLibrary(Array(picked), part: library.part)
        library.selected = nil
      }
    }
    .accessibilityElement(children: .contain)
    .baySheet(isPresented: Binding(get: { copying != nil }, set: { if !$0 { copying = nil } })) {
      if let copying {
        SpaceCopySheet(spaceID: app.activeSpaceId, folderID: copying) { self.copying = nil }
          .environmentObject(app)
          .environmentObject(strings)
      }
    }
    .baySheet(isPresented: $moving) {
      MoveBookmarks(ids: picked, close: { moving = false }) { folder in
        moving = false
        move(to: folder)
      }
      .environmentObject(strings)
      .environmentObject(app)
    }
    .baySheet(isPresented: Binding(get: { preview != nil }, set: { if !$0 { preview = nil } }), maxFraction: 0.58) {
      if let preview {
        FolderPreviewSheet(browser: browser, folderId: preview.id, title: preview.title, bookmarks: true, close: { self.preview = nil }) { item in
          browser.openPreviewItem(item, bookmarks: true)
        } actions: {
          Button(strings.t("drawer.rename")) {
            self.preview = nil
            library.selected = nil
            library.renaming = preview.id
          }
          Button(strings.t("drawer.move")) {
            self.preview = nil
            moving = true
          }
          Button(strings.t("drawer.remove"), role: .destructive) {
            self.preview = nil
            library.selected = nil
            browser.removeFromLibrary([preview.id], part: .bookmarks)
          }
        }
        .environmentObject(app)
        .environmentObject(strings)
      }
    }
  }

  private func action(_ icon: BayIcon, _ label: String, _ id: String, danger: Bool = false, perform: @escaping () -> Void) -> some View {
    Button(action: perform) {
      VStack(spacing: Space.xs) {
        BayIconView(icon, size: IconSize.control, color: danger ? BayColor.danger : BayColor.foreground)
        BayText(strings.t(label), variant: .caption, weight: .medium, tone: danger ? .danger : .default).lineLimit(1).minimumScaleFactor(0.7)
      }
      .padding(.horizontal, Space.xs)
      .frame(maxWidth: .infinity, minHeight: 60)
      .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
    }
    .buttonStyle(.pressFeedback)
    .disabled(picked.isEmpty)
    .opacity(picked.isEmpty ? 0.4 : 1)
    .accessibilityIdentifier("library-select-\(id)")
  }

  /// Ends the picking, then does it.
  private func done(_ perform: () -> Void) {
    library.selected = nil
    perform()
  }

  private var onlyBookmark: BookmarkTreeRow? {
    guard picked.count == 1, let id = picked.first else { return nil }
    if let row = browser.bookmarksShown.first(where: { $0.id == id }) { return row }
    // Found by a search, inside a folder that's closed.
    switch app.store.bookmarks(spaceId: app.activeSpaceId)[id] {
    case .url(_, _, let title, let url, _): return BookmarkTreeRow(id: id, folder: false, title: title, url: url, depth: 0, links: 0, open: false)
    case .folder(_, _, let title, _, _): return BookmarkTreeRow(id: id, folder: true, title: title, url: "", depth: 0, links: 0, open: false)
    case nil: return nil
    }
  }

  private var onlyDownload: DownloadItem? {
    picked.count == 1 ? app.downloads.first { picked.contains($0.id) } : nil
  }

  private func move(to folder: String) {
    app.moveBookmarks(browser.libraryIds.filter(picked.contains), to: folder)
    if folder != bookmarksRoot { library.folders[app.activeSpaceId, default: []].insert(folder) }
    library.selected = nil
  }
}

extension BrowserStore {
  /// Append in Library order. The store still validates and reports each move, but the app only needs the final state.
  func moveBookmarks(_ ids: [String], to folder: String, spaceId: String) -> Bool {
    var moved = false
    for id in ids {
      if dispatch(action: .moveBookmark(spaceId: spaceId, id: id, parentId: folder, index: nil)) { moved = true }
    }
    return moved
  }
}

/// Where the picked bookmarks move to: the space's folders. A folder can't go inside itself.
private struct MoveBookmarks: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let ids: Set<String>
  let close: () -> Void
  let onMove: (String) -> Void

  var body: some View {
    let title = strings.t("drawer.moveTitle")
    let targets = folderTargets(app.store.bookmarkFolders(spaceId: app.activeSpaceId), moving: ids)
    ChoiceSheet(
      title: title, testID: "drawer-move", words: strings.sheetWords(title),
      choices: targets.map { choice in
        let top = choice.id == bookmarksRoot
        return Choice(
          id: choice.id, label: top ? strings.t("save.topOfList") : choice.title, testID: "drawer-move-\(choice.id)",
          icon: top ? .bookmark : .folder, depth: max(0, Int(choice.depth) - 1))
      },
      selected: home, onClose: close, choose: onMove)
  }

  /// The folder they're all in now, if it's one.
  private var home: String? {
    let tree = app.store.bookmarks(spaceId: app.activeSpaceId)
    let parents = Set(ids.map { id -> String? in
      switch tree[id] {
      case .url(_, let parent, _, _, _): return parent
      case .folder(_, let parent, _, _, _): return parent
      case nil: return nil
      }
    })
    return parents.count == 1 ? parents.first ?? nil : nil
  }
}

/// The folders things can move to: all but the ones moving and what's inside them. `folders` is the tree top to bottom.
func folderTargets(_ folders: [BookmarkFolderChoice], moving: Set<String>) -> [BookmarkFolderChoice] {
  var inside: UInt32?
  return folders.filter { folder in
    if let depth = inside {
      if folder.depth > depth { return false }
      inside = nil
    }
    guard moving.contains(folder.id) else { return true }
    inside = folder.depth
    return false
  }
}

extension BrowserModel {
  /// Recheck the current search and space before closing the drawer. Keep the list's order, not the order of taps.
  private var pickedLibraryIds: [String] {
    let picked = library.selected ?? []
    return libraryIds.filter(picked.contains)
  }

  func openSelectedHistory() {
    let urls = pickedLibraryIds
    closeDrawer()
    guard !urls.isEmpty else { return }
    if urls.count == 1 { return openListed(urls[0]) }
    let opened = app.openHistoryTabs(urls)
    guard !opened.isEmpty else { return }
    scheduler.requestMany(ids: opened)
    refreshMounted()
    if opened.count > 1 { count(.tabBatchEdit) }
    let key = opened.count == 1 ? "toast.openedTab" : "toast.openedTabs"
    showToast(strings.t(key, ["count": "\(opened.count)"]))
  }

  func restoreSelectedArchive() {
    let ids = pickedLibraryIds
    closeDrawer()
    guard !ids.isEmpty else { return }
    if ids.count == 1 { return restoreArchived(ids[0]) }
    let wasPrivate = inPrivate
    panel = nil
    overlay = .none
    let restored = app.restoreTabs(ids)
    guard restored > 0 else { return }
    // The store keeps the whole jump trail. Mount only the final selection.
    refreshMounted()
    if restored > 1 && !wasPrivate { count(.tabBatchEdit) }
  }

  /// The bookmarks and folders in view, top to bottom.
  var bookmarksShown: [BookmarkTreeRow] {
    let space = app.activeSpaceId
    let open = library.folders[space] ?? []
    return bookmarkRows.value(for: BookmarkRows(revision: app.store.revisions().bookmarks, space: space, open: open)) {
      app.store.bookmarkTreeRows(spaceId: space, open: Array(open))
    }
  }

  /// The archived tabs the search leaves, newest first.
  var archiveShown: [ArchivedTab] {
    let needle = library.needle.lowercased()
    let items = app.store.archive(spaceId: app.activeSpaceId)
    return needle.isEmpty ? items : items.filter { $0.tab.title.lowercased().contains(needle) || $0.tab.url.lowercased().contains(needle) }
  }

  /// The downloads the search leaves, newest first. While private tabs are locked, theirs stay out of sight too.
  var downloadsShown: [DownloadItem] {
    let needle = library.needle.lowercased()
    return app.downloads.filter { !(locked && $0.private) && (needle.isEmpty || $0.filename.lowercased().contains(needle)) }
  }

  /// The rows of the part showing, top to bottom, by what picks them.
  var libraryIds: [String] {
    switch library.part {
    case .bookmarks:
      guard !library.needle.isEmpty else { return bookmarksShown.map(\.id) }
      return app.store.bookmarkListing(spaceId: app.activeSpaceId, folderId: bookmarksRoot, query: library.needle).rows.map(\.node.id)
    case .history:
      return app.store.history(spaceId: app.activeSpaceId, query: library.needle, offset: 0, limit: .max).map(\.url)
    case .downloads: return downloadsShown.map(\.id)
    case .archive: return archiveShown.map(\.tab.id)
    }
  }

  func cancelDownload(_ item: DownloadItem) {
    Engine.cancelDownload(item.id)
  }
}
