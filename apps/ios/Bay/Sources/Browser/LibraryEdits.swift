import BayCore

/// Opening the Library and taking things out of it.
extension BrowserModel {
  /// Slides the Library out over the page at one of its parts, with a bookmarks folder open when one is named.
  func openDrawer(_ part: LibraryPart = .bookmarks, folder: String? = nil) {
    panel = nil
    library.part = part
    if let folder, folder != bookmarksRoot { library.folders[app.activeSpaceId, default: []].insert(folder) }
    drawerOpen = true
  }

  func closeDrawer() {
    drawerOpen = false
  }

  /// Opens the Library at one download, lit.
  func showDownload(_ id: String) {
    focusedDownload = id
    openDrawer(.downloads)
  }

  /// Takes rows off one of the Library's lists, with a message to put them back where they were. A download leaves its
  /// file; one still coming in stops.
  func removeFromLibrary(_ ids: [String], part: LibraryPart) {
    if part == .downloads {
      for item in app.downloads where item.state == .downloading && ids.contains(item.id) { cancelDownload(item) }
    }
    guard let removal = app.store.removeListed(kind: part.listed, spaceId: app.activeSpaceId, ids: ids) else { return }
    let count = removal.count()
    let text = count == 1 ? strings.t("library.removedOne") : strings.t("library.removed", ["count": "\(count)"])
    showToast(text, actionLabel: strings.t("toast.undo")) { [weak self] in
      guard let self, self.app.store.undoRemoval(removal: removal) else { return }
      self.count(.listUndo)
    }
  }

  /// Empties the list of downloads. The files stay, and so do the ones still coming in.
  func clearDownloadList() {
    removeFromLibrary(app.downloads.filter { $0.state != .downloading }.map(\.id), part: .downloads)
  }

  func clearArchive() {
    removeFromLibrary(app.store.archive(spaceId: app.activeSpaceId).map(\.tab.id), part: .archive)
  }

  /// Clearing history asks how far back first, on its page in Settings.
  func openClearData() {
    closeDrawer()
    openSettings?([.privacy, .clearData])
  }
}

extension LibraryPart {
  fileprivate var listed: ListedKind {
    switch self {
    case .bookmarks: return .bookmarks
    case .history: return .history
    case .downloads: return .downloads
    case .archive: return .archive
    }
  }
}
