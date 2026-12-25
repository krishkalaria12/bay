import BayCore
import BayDesign
import SwiftUI

/// The tab view, its cards, pins and folders, and the tabs' pictures.
extension BrowserModel {
  /// The space's tabs the switcher's grid shows: a tab showing a pinned page is reached by its pin instead.
  var switcherTabs: [BrowserTab] {
    let pinned = Set(app.pinTabs.values)
    return app.tabs.filter { !pinned.contains($0.id) }
  }

  func cardFrame(for id: String) -> CGRect? {
    if let group = group(for: id), group.collapsed { return stackFrames[group.id] }
    return cardFrames[id]
  }

  func showSpaceOverview() {
    panel = .spaceOverview
    if activeTab?.private == false { app.telemetry.browserAction(action: .spaceOverview, nowMs: AppModel.now()) }
  }

  func moveFromOverview(_ tab: BrowserTab, to space: BrowserSpace) {
    guard !tab.private, tab.spaceId != space.id,
          app.allTabs.contains(where: { $0.id == tab.id && !$0.private && $0.spaceId == tab.spaceId }),
          app.spaces.contains(where: { $0.id == space.id }) else { return }
    guard editTabs(.moveTabs(ids: [tab.id], spaceId: space.id), strings.t("tabs.movedTo", ["space": spaceName(space, strings)])) else { return }
    refreshMounted()
    if activeTab?.private == false { app.telemetry.browserAction(action: .spaceMove, nowMs: AppModel.now()) }
  }

  /// Opens the switcher. From a page, a fresh picture is taken first, if it comes quickly, so the page that shrinks into
  /// its card is the page as it is now.
  func showTabs() {
    guard hasPage, let tab = activeTab, !UIAccessibility.isReduceMotionEnabled else {
      if hasPage { capture(app.activeTabId) }
      overlay = .tabs
      return
    }
    guard openingTask == nil else { return }
    openingTask = Task { [weak self] in
      guard let self else { return }
      await self.captureNow(tab.id, waiting: Self.openPictureWait)
      self.opening = self.app.tabs.first { $0.id == tab.id } ?? tab
      self.overlay = .tabs
      self.openingTask = nil
    }
  }

  func openingDone() {
    opening = nil
  }

  /// How long opening the switcher waits for a fresh picture of the page before shrinking the last one.
  static let openPictureWait: UInt64 = 400_000_000

  /// Takes the tab's picture, waiting at most `waiting` nanoseconds for it; one that comes later still lands.
  func captureNow(_ tabId: String, waiting: UInt64) async {
    guard let task = captureTask(tabId) else { return }
    // Awaiting an unstructured task in a task group would still wait for it
    // when leaving the group. The switcher cannot block behind a queued capture.
    let completion = AsyncStream<Void> { continuation in
      let timer = Task {
        try? await Task.sleep(nanoseconds: waiting)
        continuation.finish()
      }
      Task {
        await task.value
        timer.cancel()
        continuation.finish()
      }
    }
    for await _ in completion {}
  }

  /// Takes the tab's picture for the switcher now. Private tabs and failed pages keep none.
  func capture(_ tabId: String) {
    _ = captureTask(tabId)
  }

  func captureTask(_ tabId: String, retiring: Bool = false) -> Task<Void, Never>? {
    guard pressure != .critical, let view = views[tabId], !failed.contains(tabId),
          !recovering.contains(tabId), !rendererStopped.contains(tabId),
          app.allTabs.first(where: { $0.id == tabId })?.private == false
    else { return nil }
    let profile = view.profile
    let page = view.webView
    #if BAY_LAB
    let previous = captureProbe?.burst == true ? nil : lastCapture
    #else
    let previous = lastCapture
    #endif
    let task = Task { [weak self, weak view, weak page] in
      await previous?.value
      guard let self, !Task.isCancelled, self.pressure != .critical, let view, self.views[tabId] === view,
            page === view.webView, !self.recovering.contains(tabId), !self.rendererStopped.contains(tabId),
            let tab = self.app.allTabs.first(where: { $0.id == tabId }),
            !retiring || self.scheduler.canSleep(tab: self.activity(tab, admitted: true)) else { return }
      #if BAY_LAB
      let probe = self.captureProbe
      probe?.begin()
      defer { probe?.running -= 1 }
      #endif
      // A cross-Space move can replace the page while WebKit is still capturing its old image.
      guard let uri = try? await view.snapshot(), self.views[tabId] === view,
            page === view.webView, view.profile == profile,
            self.app.allTabs.contains(where: { $0.id == tabId && !$0.private && $0.spaceId == profile }) else { return }
      #if BAY_LAB
      probe?.saved += 1
      #endif
      self.app.dispatch(
        .updateTab(id: tabId, update: TabUpdate(url: nil, title: nil, favicon: nil, lastVisit: nil, snapshot: .some(uri))))
    }
    lastCapture = task
    return task
  }

  /// Archives every tab in the switcher's grid; the pinned ones stay. A toast brings them back.
  func archiveAll() {
    let tabs = switcherTabs
    let count = tabs.filter { !$0.url.isEmpty && !$0.private }.count
    let text = count == 1 ? strings.t("toast.oneTabArchived") : strings.t("toast.tabsArchived", ["count": "\(count)"])
    closeCards(tabs.map(\.id), archive: true, text: text)
    overlay = .none
  }

  /// Switches to a space: the tab it was last on (or a fresh one) becomes current.
  func selectSpace(_ id: String) {
    guard id != app.activeSpaceId else { return }
    // The page left keeps its latest picture, for the switcher and for coming back to it.
    if hasPage { capture(app.activeTabId) }
    // Set in the same update as the switch, so the new space's page is first drawn where it starts: set after it, the
    // page showed in place for a frame and then jumped aside to slide in.
    let from = app.spaces.firstIndex { $0.id == app.activeSpaceId }
    let to = app.spaces.firstIndex { $0.id == id }
    if overlay == .none, !UIAccessibility.isReduceMotionEnabled, let from, let to {
      spaceSlide = (to > from ? 1 : -1) * UIScreen.main.bounds.width
    }
    let hasTab = app.allTabs.contains { $0.spaceId == id }
    app.dispatch(.selectSpace(id: id, blankTab: hasTab ? nil : Self.blankTab(spaceId: id)))
    refreshMounted()
    // A tab that wasn't kept loaded shows its picture until its page has drawn, rather than white.
    if overlay == .none, let tab = activeTab, !tab.url.isEmpty { tabSwipe.cover(tab) }
    if spaceSlide != 0 {
      DispatchQueue.main.async { [weak self] in
        withAnimation(Motion.settle.animation) { self?.spaceSlide = 0 }
      }
    }
  }

  func createSpace(name: String) {
    let space = app.store.newSpace(id: UUID().uuidString, name: name)
    app.dispatch(.createSpace(space: space, blankTab: Self.blankTab(spaceId: space.id)))
    refreshMounted()
  }

  /// A pinned folder in the space showing, named `name`; answers its id.
  @discardableResult
  func newFolder(_ name: String) -> String {
    let folder = BrowserFolder(id: UUID().uuidString, spaceId: app.activeSpaceId, name: name)
    app.dispatch(.newFolder(folder: folder))
    return folder.id
  }

  func renameFolder(_ id: String, _ name: String) {
    app.dispatch(.renameFolder(id: id, name: name))
  }

  /// Deletes a pinned folder; its pinned rows stay pinned, loose in the space.
  func deleteFolder(_ id: String) {
    app.dispatch(.deleteFolder(id: id))
  }

  /// Puts a pinned folder before the folder `beside`, or after it when `after`.
  func moveFolder(_ id: String, beside: String, after: Bool) {
    editTabs(.moveFolder(id: id, beside: beside, after: after), strings.t("toast.folderMoved"))
  }

  /// Makes a pin an Essential or a pinned row, in `folderId` or loose, and beside the pin `beside` when it was dropped
  /// on one (after it when `after`).
  func movePin(_ site: PinnedSite, kind: PinKind, folderId: String?, beside: String? = nil, after: Bool = false) {
    editTabs(.movePin(id: site.id, kind: kind, folderId: folderId, beside: beside, after: after), strings.t("toast.pinMoved"))
  }

  func moveTab(_ tab: BrowserTab, to spaceId: String) {
    guard let space = app.spaces.first(where: { $0.id == spaceId && $0.id != tab.spaceId }) else { return }
    tabMove = TabMove(ids: [tab.id], destination: space)
  }

  /// Private moves have no Undo history.
  func commitMoveTab(_ tab: BrowserTab, to spaceId: String) {
    guard tab.spaceId != spaceId, let space = app.spaces.first(where: { $0.id == spaceId }) else { return }
    let action = Action.moveTab(id: tab.id, spaceId: spaceId, folderId: nil)
    let text = strings.t("tabs.movedTo", ["space": spaceName(space, strings)])
    if tab.private {
      if app.dispatch(action) { showTopNote(TopNote(text: text, space: space)) }
    } else {
      editTabs(.moveTabs(ids: [tab.id], spaceId: spaceId), text)
    }
    refreshMounted()
  }

  /// The space in the bar under `point`, a dragged card's place on screen.
  func cardDragged(to point: CGPoint?) {
    let over = point.flatMap { point in spaceDropFrames.first { $0.value.insetBy(dx: -6, dy: -14).contains(point) }?.key }
    if over != cardDropSpace {
      if over != nil { Haptics.selection() }
      cardDropSpace = over
    }
  }

  /// A space with the next default name ("Space 3").
  func newSpace() {
    createSpace(name: strings.t("space.default", ["index": "\(app.spaces.count + 1)"]))
  }

  /// The pin sheet for a held tab card. Private and blank tabs have nothing to pin.
  func showPinMenu(_ tab: BrowserTab) {
    guard !tab.private, !tab.url.isEmpty else { return }
    pinTab = tab
    panel = .pin
  }

  /// Sets how a tab's page is pinned from its sheet, which stays open: nil unpins it (with Undo), and a pin already
  /// there moves rather than toggling off.
  func setPin(_ tab: BrowserTab, kind: PinKind?, folderId: String?) {
    let current = pinForTab(tab)
    guard let kind else {
      if let current {
        unpin(current)
      }
      return
    }
    if let current {
      guard current.kind != kind || current.folderId != folderId else { return }
      movePin(current, kind: kind, folderId: folderId)
    } else {
      editTabs(.pinTabs(ids: [tab.id], pinIds: [UUID().uuidString], kind: kind, folderId: folderId, beside: nil, after: false), strings.t("toast.pinned"))
    }
  }

  /// A copy of a tab beside it, in the background.
  func duplicate(_ tab: BrowserTab) {
    guard !tab.url.isEmpty else { return }
    openTab(tab.url, privately: tab.private, background: true)
  }

  var canReturnToFolder: Bool {
    guard let origin = folderOrigin else { return false }
    return app.activeTabId == origin.tab && (activeUrl == origin.url || !activeNavigation.canGoBack)
  }

  func openPreviewItem(_ item: FolderPreviewItem, bookmarks: Bool = false) {
    closeDrawer()
    if let id = item.tabId, app.tabs.contains(where: { $0.id == id && !$0.private && (!bookmarks || $0.url == item.url) }) {
      activate(id)
    } else if !bookmarks, let pin = app.pins.first(where: { $0.url == item.url }) {
      openPin(pin)
    } else {
      overlay = .none
      openTab(item.url)
    }
    folderOrigin = (app.activeTabId, activeTab?.url ?? item.url, bookmarks)
  }

  func forgetFolderOrigin() {
    if let origin = folderOrigin, origin.tab != app.activeTabId || drawerOpen || overlay == .tabs {
      folderOrigin = nil
    }
  }

  /// A pin's page: its tab in the space when one is open there, else a new one. An empty tab it's opened from goes.
  func openPin(_ site: PinnedSite) {
    guard site.spaceId == app.activeSpaceId else { return }
    if let open = app.pinTabs[site.id] {
      let blank = activeTab.flatMap { $0.url.isEmpty && !$0.private && $0.id != open ? $0.id : nil }
      activate(open)
      if let blank { close(blank) }
      return
    }
    overlay = .none
    if let blank = activeTab, !blank.private, blank.url.isEmpty {
      navigate(blank.id, site.url)
      app.dispatch(.bindPin(id: site.id, tabId: blank.id))
      return
    }
    let tab = Self.blankTab(spaceId: site.spaceId, url: site.url)
    guard app.dispatch(.newTab(tab: tab, background: false)) else { return }
    app.dispatch(.bindPin(id: site.id, tabId: tab.id))
    refreshMounted()
  }

  func restore(_ id: String) {
    app.dispatch(.restoreTab(id: id, restoredId: UUID().uuidString, now: AppModel.now()))
    refreshMounted()
  }
}
