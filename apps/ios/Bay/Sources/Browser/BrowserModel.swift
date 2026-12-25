import BayCore
import BayDesign
import BayEngine
import Combine
import Foundation
import LocalAuthentication
import SwiftUI
import UIKit
import WebKit

/// What a search opens: a page, an open tab, or a tab back from the archive.
enum OpenTarget: Equatable {
  case url(String)
  case tab(String)
  case archived(String)
}

/// One short message above the bar; a newer one replaces it. One with an action (Undo) stays longer.
/// A short notice at the top of the screen, by the Dynamic Island: the space just switched to, where a bookmark went.
/// Tapping it does `action`, when it has one.
struct TopNote: Identifiable {
  let id = UUID()
  let text: String
  /// The space it's about, whose glyph shows beside the words.
  var space: BrowserSpace?
  var action: (() -> Void)?
}

struct ToastMessage: Identifiable {
  let id = UUID()
  let text: String
  let actionLabel: String?
  let action: (() -> Void)?
  /// A reading tool's notice (Inspect, Reader, the element picker), which has its own id.
  var notice = false
  var editor: BrowserModel.Panel?
}

/// What a tab's media last reported, and when.
struct TabMedia {
  var report: MediaReport
  var at: Date
}

/// The browser screen's state over the store: which pages are loaded, what each reports, and what is over them. Every
/// change to tabs goes through the core's store.
@MainActor
final class BrowserModel: ObservableObject {
  enum Overlay: Equatable {
    case none, search, tabs
  }

  /// The sheet open over the browser.
  enum Panel: Equatable {
    case translation
    case page, spaceOverview, spaceEdit, history, save, downloads, siteSettings, link, pin, request, reader, inspect, `import`
  }

  /// Ad and tracker blocking on the page showing: on, paused for its site, off for this visit only, or off in Settings.
  enum PageBlocking: Equatable {
    case on, paused, restored, off
  }

  /// Find on page: the words, and what the page found for them.
  struct FindState: Equatable {
    var query = ""
    var matchCase = false
    var wholeWords = false
    /// Nil while the search is pending. Stepping never uses a previous query's result.
    var count: Int?
    /// The current match, from 0.
    var index = -1
    var reportedMatch = false
  }

  #if BAY_LAB
  var captureProbe: CaptureProbe?
  var simulatedLosses = UserDefaults.standard.integer(forKey: "bayRendererLosses")
  #endif

  /// Private WebKit history never enters the disk-backed tab state store.
  var privateHistory: [String: (profile: String, state: Any)] = [:]
  var scheduler = TabScheduler()
  var schedulerTimer: Task<Void, Never>?
  var retirement: Task<Void, Never>?
  var lastCapture: Task<Void, Never>?
  var refreshPending = false
  var pressure: PagePressure = .normal
  let pressureSource = DispatchSource.makeMemoryPressureSource(eventMask: [.normal, .warning, .critical], queue: .main)
  var powerWatch: AnyCancellable?
  @Published var reasons: [String: String] = [:]
  @Published var keptAwake: Set<String> = []
  @Published var recovering: Set<String> = []
  @Published var rendererStopped: Set<String> = []

  let app: AppModel
  let strings: Strings
  @Published var overlay: Overlay = .none
  @Published var panel: Panel? {
    didSet {
      // The prompts sheet swiped away (or covered by another): the page's question is cancelled.
      if oldValue == .request, panel != .request, shownRequest != nil { answerPageRequest(accepted: false) }
      if oldValue == .link, panel != .link {
        linkOwner?.presentedLink = nil
        linkOwner = nil
        if let preview {
          preview.cancel()
          if !preview.parent.private { app.telemetry.browserAction(action: .previewDismissed, nowMs: AppModel.now()) }
        }
        preview = nil
        link = nil
      }
      // Inspect stays on, ready for the next tap.
      if oldValue == .inspect, panel != .inspect { inspected = nil }
      if oldValue == .translation, panel != .translation, translations[app.activeTabId]?.status != .running {
        stopTranslation(app.activeTabId)
      }
      if oldValue == .downloads, panel != .downloads { focusedDownload = nil }
      if panel == .downloads { unseenDownloads = [] }
    }
  }
  /// What pages asked and wait on. A tab's questions wait until it is on screen with nothing over it.
  var pageRequests = PageRequestQueue()
  /// The question the prompts sheet shows.
  @Published var shownRequest: PageRequestQueue.Entry?
  var requestTimer: Task<Void, Never>?
  /// A screen of its own (Settings) is over the browser: no page is active, and VoiceOver skips them.
  @Published var covered = false
  /// A card growing into its page: the tab and where its card sat on screen.
  @Published var zoom: (tab: BrowserTab, frame: CGRect)?
  @Published var toast: ToastMessage?
  @Published var topNote: TopNote?
  /// The bookmarks drawer is out, opened on `drawerFolder` when it has one.
  @Published var drawerOpen = false
  var drawerFolder: String?
  /// The drawer shows the space's archived tabs instead of its bookmarks.
  @Published var drawerArchive = false
  var topNoteTimer: Task<Void, Never>?
  /// The bar's place as the page scrolls, the swipe to the tabs beside it, and what holding its buttons opens: each
  /// moves every frame, so the views that draw it watch it alone.
  let bar = BarMotion()
  let holdMenu = HoldMenu()
  private(set) lazy var tabSwipe = TabSwipe(self)
  /// A field in the page has the keyboard: the bar steps aside until it closes.
  @Published private(set) var pageTyping = false
  private var keyboard: Set<AnyCancellable> = []
  /// Tabs whose page wouldn't take Bay's font, and shows in the phone's instead.
  @Published var fontBlocked: Set<String> = []
  /// The bar is back for a moment on a site that keeps it hidden, after a tap on the screen's bottom edge.
  @Published var fullscreenPeek = false
  var peekTimer: Task<Void, Never>?
  /// Media playing (or paused) in each tab, as its page reports it.
  @Published var media: [String: TabMedia] = [:]
  /// Private tabs are covered once Bay has been in the background, until the owner unlocks them.
  @Published var locked = false
  /// The search was started for a new tab (from the switcher) rather than for the page on screen.
  @Published var searchInNewTab = false
  @Published var searchPrivately = false
  /// The search opened over a page, which stays frosted behind it.
  @Published var searchKeepsPage = false
  /// The tab a swipe past the last one left, and the empty one it made: going nowhere from there takes it away again.
  private var swipedFrom: (tab: String, new: String)?
  /// The search card starts listening as it opens: the widget's microphone (C7).
  @Published var searchListening = false
  /// What each loaded page last reported.
  @Published var navigation: [String: NavigationState] = [:]
  /// Two panes can fail independently, including while the other one has focus.
  typealias PageFailure = (tabId: String, url: String, message: String, portal: Bool)
  @Published var failures: [String: PageFailure] = [:]
  var failure: PageFailure? { failures[app.activeTabId] }
  /// A split protects both WebKit pages from retirement, even under memory pressure.
  @Published var widePairs = false
  /// The loaded pages, the focused one first.
  @Published var mounted: [String] = []
  /// The colour at the top of each page, for the strip behind the status bar ([r, g, b]); nil when it has none.
  @Published var pageColors: [String: [Double]] = [:]
  /// The reads of each page's edge colours under way (refreshPageColors).
  var colorReads: [String: Task<Void, Never>] = [:]
  /// Find on page, while it is open over the page showing.
  @Published var find: FindState?
  /// What the blocker stopped on each page, where the engine counts it.
  @Published var blocked: [String: Int] = [:]
  /// A site shown without blocking until its tab leaves it.
  @Published var restoredHost: String?
  /// What the element picker does with a tap on the page: hide the element, or describe it.
  enum PickMode { case hide, inspect }
  /// The element picker on the page showing, while it runs.
  @Published var picking: PickMode?
  /// What the picker selected last.
  @Published var picked: PickedElement?
  @Published var editingLayout = false
  @Published var previewRule: String?
  @Published var previewPaused = false
  @Published var elementUndo: [[String]] = []
  var pickerRevision = 0
  /// What Inspect read about the picked element.
  @Published var inspected: InspectedElement?
  /// Private tabs' hidden elements, by tab and host: kept in memory only, and gone with the tab.
  var privateRules: [String: [String: [String]]] = [:]
  var youtubeWatch: AnyCancellable?
  /// The download the toast above the bar shows: the latest one, until six seconds after it settles.
  @Published var downloadToastId: String?
  var downloadToastTimer: Task<Void, Never>?
  @Published var focusedDownload: String?
  /// Files that came in since the downloads were last looked at.
  @Published var unseenDownloads: Set<String> = []
  var downloadCue: String?

  func showDownload(_ id: String) {
    focusedDownload = id
    panel = .downloads
  }

  /// Consume at presentation, so progress ticks and remounting the toast never replay a flight.
  func takeDownloadCue(_ item: DownloadItem) -> Bool {
    guard downloadCue == item.id else { return false }
    downloadCue = nil
    guard item.state == .downloading || item.state == .finished else { return false }
    if !item.private { app.telemetry.browserAction(action: .downloadCue, nowMs: AppModel.now()) }
    return true
  }
  @Published var translations: [String: PageTranslation] = [:]
  /// The tab whose page Reader is showing; a new page in it, or another tab, ends Reader.
  @Published var readerTab: String?
  /// The address Reader last opened by itself on (a site that keeps Reader on), so coming back stays quiet.
  var autoReaderUrl: String?
  /// The tab whose card was held, for the pin sheet.
  @Published var pinTab: BrowserTab?
  /// The link (or bare image) a long press on the page showing opened the link menu for.
  @Published var link: LinkPress?
  var preview: LinkPreview?
  weak var linkOwner: EngineView?
  // The oldest parked page is released first. Neither the page nor its URL goes into session storage.
  var parkedPreviews: [LinkPreview] = []
  var previewForeground = true

  var views: [String: EngineView] = [:]
  /// The address each tab was last counted as a visit for.
  var visited: [String: String] = [:]
  var timing: [String: ScriptTiming] = [:]
  var failed: Set<String> = []
  /// AMP pages each tab already left for their publisher's page. One that comes back stays, so the two never bounce.
  var ampLeft: [String: Set<String>] = [:]
  var findTimer: Task<Void, Never>?

  var toastTimer: Task<Void, Never>?
  /// Tabs stopped from the mini player or the system's controls: the pause report that follows stays out.
  var stopped: Set<String> = []

  init(app: AppModel, strings: Strings) {
    self.app = app
    self.strings = strings
    pressureSource.setEventHandler { [weak self] in
      guard let self else { return }
      let event = self.pressureSource.data
      self.pressure = event.contains(.critical) ? .critical : event.contains(.warning) ? .warning : .normal
      self.refreshMounted()
    }
    pressureSource.activate()
    powerWatch = NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)
      .receive(on: RunLoop.main).sink { [weak self] _ in self?.refreshMounted() }
    watchKeyboard()
    // Back after a scroll: the page has moved under the bar, so what's along its edges may have changed.
    bar.cameBack = { [weak self] in
      guard let self, let view = self.views[self.app.activeTabId] else { return }
      self.refreshPageColors(self.app.activeTabId, view)
    }
    app.mediaControl = { [weak self] control in self?.mediaControl(control) }
    app.downloadUpdated = { [weak self] update in self?.downloadUpdated(update) }
    Engine.checkDownload = { [weak self] address, profile, isPrivate, decide in
      guard let self else { return decide(true) }
      self.checkDownload(address, profile: profile, isPrivate: isPrivate, decide: decide)
    }
    // Published before it changes: the pages hear it once the new value is in.
    youtubeWatch = app.$preferences.map(\.youtube).removeDuplicates().dropFirst().receive(on: RunLoop.main)
      .sink { [weak self] _ in self?.applyHiddenToOpenPages() }
  }

  /// A nil selection keeps ordinary gestures active. An empty selection is still selecting.
  @Published var tabSelection: Set<String>?
  @Published var groupDraft: TabGroupDraft?
  @Published var tabMove: TabMove?
  @Published var returnPin: PinnedSite?
  /// Where each tab's card sits in the switcher, on screen: the page shrinks into it and grows out of it.
  var cardFrames: [String: CGRect] = [:]
  var stackFrames: [String: CGRect] = [:]
  /// The page shrinking into its card as the switcher opens, until it lands (`openingDone`).
  @Published var opening: BrowserTab?
  var openingTask: Task<Void, Never>?
  /// Where a space switched to from a page starts, beside the screen on the side its space sits; slid to 0 at once.
  @Published var spaceSlide: CGFloat = 0
  /// A tab card being dragged in the tab view: the space in the bar it's over, which lights up and takes it when let go.
  @Published var cardDropSpace: String?
  /// Where each space sits in the tab view's bar, on screen, for a dragged card to find the one it's over.
  var spaceDropFrames: [String: CGRect] = [:]
  /// Session-only. A preview never unfolds the folder, even after its page becomes active.
  @Published var pinFolderToggles: [String: Bool] = [:]
  var pinPreviewReturn: (space: String, folder: String, anchor: CGFloat)?
  var drawerOpenFolders: [String: Set<String>] = [:]
  @Published var folderOrigin: (tab: String, url: String, bookmarks: Bool)?
  /// Tabs and sites answered from a saved login whose server hasn't accepted it yet: asking again right after means the
  /// saved password is wrong, so that time the sheet asks.
  var signedInSilently: Set<String> = []

  // MARK: What shows

  var activeTab: BrowserTab? {
    app.tabs.first { $0.id == app.activeTabId }
  }

  /// The tab showing has a page; otherwise the start page shows.
  var hasPage: Bool {
    !(activeTab?.url.isEmpty ?? true)
  }

  struct PageSelection {
    let tabId: String
    let text: String
    let address: SelectedAddress?
  }

  @Published var selection: PageSelection?

  func useSelection(_ value: PageSelection, preview: Bool = false) {
    guard value.tabId == app.activeTabId, let address = value.address, let tab = activeTab else { return }
    selection = nil
    if !tab.private {
      app.telemetry.browserAction(action: preview ? .selectionPreview : .selectionOpen, nowMs: AppModel.now())
    }
    if preview {
      showLinkMenu(LinkPress(url: address.url, title: address.host, x: nil, y: nil, image: false))
    } else {
      openPageLink(address.url, from: tab)
    }
  }

  func searchSelection(_ value: PageSelection) {
    guard value.tabId == app.activeTabId, let tab = activeTab else { return }
    selection = nil
    openTab(searchUrl(engineUrl: engine.url, query: value.text), privately: tab.private)
  }

  var activeNavigation: NavigationState {
    navigation[app.activeTabId] ?? .empty
  }

  var engine: SearchEngine {
    searchEngine(id: app.preferences.searchEngineId, customUrl: app.preferences.customSearchUrl)
  }

  // MARK: Actions

  func search(inNewTab: Bool, privately: Bool = false, listening: Bool = false) {
    searchInNewTab = inNewTab
    searchPrivately = privately
    searchListening = listening
    searchKeepsPage = !inNewTab || (overlay == .none && hasPage)
    overlay = .search
  }

  /// The address in the bar: over a page it's that page's to edit, and going somewhere stays in its tab. Over the start
  /// page it searches in that tab.
  func searchFromBar() {
    if hasPage { count(.addressEdit) }
    search(inNewTab: false)
  }

  /// + searches for a new tab, which is only made on going somewhere.
  func searchNewTab(privately: Bool) {
    if !privately { count(.newTabSearch) }
    search(inNewTab: true, privately: privately)
  }

  /// Swiped to the tab beside this one, or gone there by its name.
  func swiped(to tab: BrowserTab) {
    app.dispatch(.tipSeen(id: .bar))
    capture(app.activeTabId)
    activate(tab.id)
  }

  /// Swiped past the last tab: a new tab, its search up.
  func swipedToNewTab() {
    app.dispatch(.tipSeen(id: .bar))
    let before = app.activeTabId
    let privately = activeTab?.private ?? false
    capture(before)
    openTab("", privately: privately)
    search(inNewTab: false, privately: privately)
    swipedFrom = (before, app.activeTabId)
  }

  func dismissSearch() {
    overlay = .none
    if !searchInNewTab, hasPage { count(.addressDismissed) }
    guard let swipedFrom else { return }
    self.swipedFrom = nil
    guard app.activeTabId == swipedFrom.new, activeTab?.url.isEmpty == true else { return }
    activate(swipedFrom.tab)
    close(swipedFrom.new)
  }

  /// Counts how the bar is used, never from a private tab.
  private func count(_ action: BrowserAction) {
    guard activeTab?.private != true else { return }
    app.telemetry.browserAction(action: action, nowMs: AppModel.now())
  }

  /// There is something to paste. Asking this doesn't read it, so iOS doesn't ask either.
  var clipboardHasText: Bool { UIPasteboard.general.hasStrings || UIPasteboard.general.hasURLs }

  /// Goes to the copied address in this tab, or searches for the copied words.
  func pasteAndGo() {
    guard let text = UIPasteboard.general.string ?? UIPasteboard.general.url?.absoluteString, let tab = activeTab,
          let url = addressFor(input: text, engine: engine) else { return }
    navigate(tab.id, url)
  }

  /// The tab closed last in this space.
  var lastClosed: String? { app.store.archive(spaceId: app.activeSpaceId).max { $0.closedAt < $1.closedAt }?.tab.id }

  func open(_ target: OpenTarget, privately: Bool) {
    overlay = .none
    swipedFrom = nil
    switch target {
    case .tab(let id): activate(id)
    case .archived(let id): restore(id)
    case .url(let url):
      // The tab showing takes the page unless the search was for a new tab, or private mode changed.
      let active = activeTab
      if let active, !searchInNewTab || !hasPage, active.private == privately {
        navigate(active.id, url)
        return
      }
      let emptyTab = hasPage ? nil : active?.id
      openTab(url, privately: privately)
      if let emptyTab { close(emptyTab) }
    }
  }

  func navigate(_ tabId: String, _ url: String) {
    if views[tabId] == nil {
      privateHistory[tabId] = nil
      Engine.discardTabState(tabId)
    }
    app.dispatch(.updateTab(id: tabId, update: TabUpdate(url: url, title: nil, favicon: nil, lastVisit: nil, snapshot: nil)))
    if let view = views[tabId] {
      dropRequests(tabId)
      try? view.load(url)
    }
    refreshMounted()
  }

  func activate(_ id: String) {
    if id != app.activeTabId { leaveCurrentTab() }
    app.dispatch(.activateTab(id: id, now: AppModel.now()))
    didSelectTab()
  }

  var tabChoicesLocked: Bool { locked && activeTab?.private == true }

  /// The hold snapshots these IDs once. Reading the list never creates an engine view.
  var recentChoices: [BrowserTab] {
    guard !tabChoicesLocked, let active = activeTab else { return [] }
    return app.tabs.filter { $0.id != active.id && $0.private == active.private && !$0.url.isEmpty }
      .sorted { $0.lastVisit > $1.lastVisit }
  }

  func pickRecent(_ id: String) {
    guard let tab = recentChoices.first(where: { $0.id == id }) else { return }
    if overlay == .none { capture(app.activeTabId) }
    if tab.snapshot != nil { tabSwipe.cover(tab) }
    activate(id)
    if activeTab?.private == false {
      app.telemetry.browserAction(action: .recentTabPicked, nowMs: AppModel.now())
    }
  }

  func jumpTab(forward: Bool) {
    guard !tabChoicesLocked, app.store.canJumpTab(forward: forward) else { return }
    if overlay == .none { capture(app.activeTabId) }
    leaveCurrentTab()
    guard app.jumpTab(forward: forward) else { return }
    if let activeTab, activeTab.snapshot != nil { tabSwipe.cover(activeTab) }
    didSelectTab()
    if activeTab?.private == false {
      app.telemetry.browserAction(action: .tabJump, nowMs: AppModel.now())
    }
  }

  func leaveCurrentTab() {
    endFind()
    readerTab = nil
    if picking != nil { endPicking() }
  }

  func didSelectTab() {
    overlay = .none
    bar.show()
    refreshMounted()
  }

  func openSyncedTab(_ match: SyncedTabMatch, source: SyncedTabSource, resume: Bool = false) {
    // A peer can leave while its choices are expanded. Recheck the active space before opening.
    guard let current = app.syncedTabMatches(query: match.url).first(where: { $0.url == match.url })?
      .sources.first(where: { $0.deviceId == source.deviceId }) else { return }
    let blank = activeTab.flatMap { !$0.private && $0.url.isEmpty ? $0.id : nil }
    let tab = Self.blankTab(spaceId: app.activeSpaceId, url: match.url)
    leaveCurrentTab()
    guard app.dispatch(.newTab(tab: tab, background: false)) else { return }
    if resume {
      app.reading.resumeSynced(space: tab.spaceId, tabId: tab.id, url: tab.url, privateTab: tab.private, percent: current.percent)
    }
    if let blank { close(blank) }
    didSelectTab()
    app.telemetry.browserAction(action: .remoteTabOpened, nowMs: AppModel.now())
  }

  /// Only new links enter routing. Explicit tab copies, same-tab loads, restores and preview
  /// promotions keep their own session. A different Space must create a fresh engine view.
  func openPageLink(_ url: String, from opener: BrowserTab?, route: Bool = true, destination: String? = nil,
                    background: Bool = false, reuseBlank: Bool = false) {
    let privately = opener?.private == true
    let source = opener?.spaceId ?? app.activeSpaceId
    let rule = route && !privately ? app.store.spaceRoute(url: url, privately: false)?.spaceId : nil
    let target = privately ? source : (destination ?? rule ?? source)
    guard app.spaces.contains(where: { $0.id == target }) else { return }
    if reuseBlank, let opener, opener.url.isEmpty, opener.spaceId == target, !background {
      navigate(opener.id, url)
      return
    }
    let tab = Self.blankTab(spaceId: target, url: url, privately: privately)
    if !background { leaveCurrentTab() }
    guard app.dispatch(.newTab(tab: tab, background: background)) else { return }
    if background {
      scheduler.request(id: tab.id)
      refreshMounted()
    } else { didSelectTab() }
    if !privately, target != source { app.telemetry.browserAction(action: .spaceRoute, nowMs: AppModel.now()) }
  }

  func openTab(_ url: String, privately: Bool = false, background: Bool = false) {
    let tab = Self.blankTab(spaceId: app.activeSpaceId, url: url, privately: privately)
    guard app.dispatch(.newTab(tab: tab, background: background)) else { return }
    if background { scheduler.request(id: tab.id) }
    refreshMounted()
  }

  /// Closes a tab into the archive (private tabs are simply gone). A space left without tabs gets a blank one.
  func close(_ id: String) {
    let spaceId = app.allTabs.first { $0.id == id }?.spaceId ?? app.activeSpaceId
    app.dispatch(.closeTab(id: id, now: AppModel.now(), fallback: Self.blankTab(spaceId: spaceId)))
    visited[id] = nil
    refreshMounted()
  }

  func archive(_ id: String) {
    closeCards([id], archive: true, text: strings.t("toast.tabArchived"))
  }

  func discard(_ id: String) {
    closeCards([id], archive: false, text: strings.t("toast.tabClosed"))
  }

  /// The grid keeps stable tab IDs. A restored card needs fresh gesture state even if SwiftUI cached its cell.
  @Published var restoredCards: [String: UUID] = [:]

  func closeCards(_ ids: [String], archive: Bool, text: String) {
    let close = app.closeTabs(ids, fallback: Self.blankTab(spaceId: app.activeSpaceId), archive: archive)
    for id in ids { visited[id] = nil }
    refreshMounted()
    guard let close else { return }
    showToast(text, actionLabel: strings.t("toast.undo")) { [weak self] in
      guard let self else { return }
      self.app.undoClose(close)
      let restored = Set(ids)
      self.restoredCards = Dictionary(uniqueKeysWithValues: self.app.tabs.compactMap { tab in
        restored.contains(tab.id) && !tab.private ? (tab.id, UUID()) : nil
      })
      self.refreshMounted()
    }
  }

  /// Takes a pin away, with a toast to put it back where it was.
  func unpin(_ site: PinnedSite) {
    editTabs(.removePin(id: site.id), strings.t("toast.unpinned"))
  }

  @discardableResult
  func editTabs(_ action: Action, _ message: String) -> Bool {
    guard let edit = app.editTabs(action) else { return false }
    show(ToastMessage(text: message, actionLabel: strings.t("toast.undo"), action: { [weak self] in
      self?.app.undoTabEdit(edit)
      self?.refreshMounted()
    }, editor: panel))
    return true
  }

  func reorderTab(_ id: String, beside: String, after: Bool) {
    editTabs(.reorderTab(id: id, beside: beside, after: after), strings.t("toast.tabMoved"))
  }

  func showToast(_ text: String, actionLabel: String? = nil, action: (() -> Void)? = nil) {
    show(ToastMessage(text: text, actionLabel: actionLabel, action: action))
  }

  /// A notice at the top of the screen for a moment; one with an action stays a little longer.
  func showTopNote(_ note: TopNote) {
    topNote = note
    UIAccessibility.post(notification: .announcement, argument: note.text)
    topNoteTimer?.cancel()
    topNoteTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: note.action == nil ? 1_400_000_000 : 3_000_000_000)
      guard !Task.isCancelled, self?.topNote?.id == note.id else { return }
      self?.topNote = nil
    }
  }

  func dismissTopNote() {
    topNote = nil
  }

  /// Slides the bookmarks drawer out over the page, with `folder` open in it, or on the space's archive.
  func openDrawer(folder: String? = nil, archive: Bool = false) {
    panel = nil
    drawerFolder = folder
    drawerArchive = archive
    drawerOpen = true
  }

  func closeDrawer() {
    drawerOpen = false
  }

  /// Switches space and says so at the top: for switching from a page, where nothing else shows which space it is.
  /// `announce` false where the screen already shows the space (the bookmarks drawer).
  func switchSpace(_ id: String, announce: Bool = true) {
    guard id != app.activeSpaceId, let space = app.spaces.first(where: { $0.id == id }) else { return }
    selectSpace(id)
    if announce { showTopNote(TopNote(text: spaceName(space, strings), space: space)) }
  }

  /// A reading tool's notice: what Inspect, Reader or the element picker did, or why it couldn't.
  func showNotice(_ text: String) {
    show(ToastMessage(text: text, actionLabel: nil, action: nil, notice: true))
  }

  func show(_ message: ToastMessage) {
    toast = message
    UIAccessibility.post(notification: .announcement, argument: message.actionLabel.map { "\(message.text). \($0)" } ?? message.text)
    toastTimer?.cancel()
    toastTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: Self.stay(message))
      guard !Task.isCancelled, self?.toast?.id == message.id else { return }
      self?.toast = nil
    }
  }

  /// How long a message stays: longer with Undo, and longer still for someone who has to hear it first.
  private static func stay(_ message: ToastMessage) -> UInt64 {
    let seconds = message.action == nil ? 2.5 : 8
    return UInt64((UIAccessibility.isVoiceOverRunning ? max(10, seconds * 3) : seconds) * 1_000_000_000)
  }

  func dismissToast() {
    toast = nil
  }

  // MARK: The bar

  /// The page showing is on a site that keeps the bar and status bar hidden, and the bar isn't back for a moment. Find
  /// and the element picker bring it back while they're open.
  var fullscreen: Bool {
    overlay == .none && hasPage && !covered && find == nil && picking == nil && !fullscreenPeek && siteSetting.fullscreen
  }

  /// What the bar's Tabs button shows, front first: the two tabs used last before the one showing, or the one showing
  /// when it's the only one.
  var recentTabs: [BrowserTab] {
    let others = recentChoices.prefix(2)
    return others.isEmpty ? (activeTab.map { [$0] } ?? []) : Array(others)
  }

  /// A tap on the bottom edge of a fullscreen site: the bar for a few seconds.
  func peekBar() {
    fullscreenPeek = true
    bar.show()
    peekTimer?.cancel()
    peekTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 4_000_000_000)
      guard !Task.isCancelled else { return }
      self?.fullscreenPeek = false
    }
  }

  /// Something needs the bar, whatever the page does.
  var barStays: Bool {
    !hasPage || overlay != .none || covered || fullscreen || fullscreenPeek || find != nil || picking != nil || tip != nil ||
      failures[app.activeTabId] != nil || UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning
  }

  /// The page scrolled: the bar goes and comes with it. A page that fits without the bar, or bounces, leaves it alone.
  func pageScrolled(_ tabId: String, _ step: PageScroll) {
    guard tabId == app.activeTabId else { return }
    guard step.travel >= BarScroll.hideTravel, !barStays else { return bar.show() }
    bar.scrolled(step)
  }

  /// The words selected on the page showing, while nothing else has the screen's foot.
  var shownSelection: PageSelection? {
    guard let selection, selection.tabId == app.activeTabId, overlay == .none, panel == nil, !covered, !fullscreen, find == nil,
          picking == nil, !tabChoicesLocked else { return nil }
    return selection
  }

  /// Watches the keyboard for one a page's own field opened.
  private func watchKeyboard() {
    let center = NotificationCenter.default
    center.publisher(for: UIResponder.keyboardWillShowNotification).sink { [weak self] _ in
      guard let self else { return }
      let typing = self.overlay == .none && self.panel == nil && self.find == nil && !self.covered && !self.drawerOpen &&
        self.views.values.contains { $0.ownsKeyboard }
      if typing != self.pageTyping { self.pageTyping = typing }
    }
    .store(in: &keyboard)
    center.publisher(for: UIResponder.keyboardWillHideNotification).sink { [weak self] _ in
      if self?.pageTyping == true { self?.pageTyping = false }
    }
    .store(in: &keyboard)
  }

  // MARK: Tips

  /// The first-run tip showing, if any, one at a time and never while anything else is up: what blocking did, over the
  /// first page that finishes loading with it on, then the bar's swipe once two pages are open. It goes after a while
  /// unanswered.
  var tip: TipId? {
    guard app.preferences.welcomed, overlay == .none, panel == nil, !locked, !covered, link == nil, find == nil else { return nil }
    let seen = app.preferences.tipsSeen
    if !seen.contains(.blocking), hasPage, !activeNavigation.isLoading, blocking == .on, case .ready = app.blockerStatus {
      return .blocking
    }
    guard !seen.contains(.bar) else { return nil }
    return app.tabs.filter { !$0.url.isEmpty && !$0.private }.count > 1 ? .bar : nil
  }

  var tipTimer: Task<Void, Never>?

  /// Starts the unanswered tip's clock when one shows.
  func tipShown(_ tip: TipId?) {
    tipTimer?.cancel()
    guard let tip else { return }
    tipTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 12_000_000_000)
      guard !Task.isCancelled else { return }
      self?.app.dispatch(.tipSeen(id: tip))
    }
  }

  // MARK: Spaces

  var activeSpace: BrowserSpace? {
    app.spaces.first { $0.id == app.activeSpaceId }
  }

  func renameSpace(_ id: String, _ name: String) {
    app.dispatch(.renameSpace(id: id, name: name))
  }

  func setSpaceIcon(_ id: String, _ icon: String) {
    app.dispatch(.setSpaceIcon(id: id, icon: icon))
  }

  func setSpaceColor(_ id: String, _ color: SpaceColor) {
    app.dispatch(.setSpaceColor(id: id, color: color))
  }

  /// Moves a space one place along the bar.
  func moveSpace(_ id: String, by step: Int) {
    guard let index = app.spaces.firstIndex(where: { $0.id == id }) else { return }
    editTabs(.reorderSpace(id: id, to: Int64(index + step)), strings.t("toast.spaceMoved"))
  }

  /// Deletes a space with what it kept, and a moment later its website data.
  func deleteSpace(_ id: String) {
    panel = nil
    app.dispatch(.deleteSpace(id: id, blankTab: Self.blankTab(spaceId: app.store.spaces().first { $0.id != id }?.id ?? "personal")))
    refreshMounted()
    Task {
      try? await Task.sleep(nanoseconds: 1_000_000_000)
      await Engine.deleteProfile(id)
    }
  }

  // MARK: Private tabs

  /// Bay left the foreground: private tabs lock, when the owner asked for that and there are any.
  func appLeft() {
    previewForeground = false
    if panel == .link { parkPreview() }
    if app.preferences.lockPrivateTabs, app.allTabs.contains(where: \.private) { locked = true }
  }

  /// Something private is on screen: a private tab, the tab view with private cards, or a private search. Bay is
  /// covered as it leaves then, so the app switcher's picture doesn't show it (PrivacyShield).
  var privateShowing: Bool {
    activeTab?.private == true || (overlay == .tabs && switcherTabs.contains(where: \.private)) || (overlay == .search && searchPrivately)
  }

  /// Face ID, Touch ID or the passcode unlocks the private tabs.
  func unlock() {
    let context = LAContext()
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: strings.t("lock.prompt")) { success, _ in
      Task { @MainActor [weak self] in
        if success { self?.locked = false }
      }
    }
  }

  // MARK: The tab switcher
  /// The icon the page names, for its site; the core keeps it when the site has none yet, or only a small one.
  func fetchIcon(_ view: EngineView, pageUrl: String) {
    struct Named: Decodable {
      let href: String
      let userAgent: String
    }
    Task { [app] in
      let named = (try? await view.runScript(.favicon)).flatMap { try? JSONDecoder().decode(Named?.self, from: Data($0.utf8)) } ?? nil
      guard let named else { return }
      await app.iconFetcher.pageLoaded(pageUrl: pageUrl, href: named.href, userAgent: named.userAgent)
    }
  }

  func isPrivate(_ tabId: String) -> Bool {
    app.allTabs.first { $0.id == tabId }?.private ?? false
  }

  /// Opens a page from history or bookmarks: a page on screen stays, and the listed one opens beside it.
  func openListed(_ url: String) {
    panel = nil
    overlay = .none
    if hasPage || activeTab == nil {
      openTab(url)
    } else if let tab = activeTab {
      navigate(tab.id, url)
    }
  }

  /// Answers a link from another app (B9, B14, B15). A `bay://` command opens a fresh tab, a private tab, or the search
  /// card over the tab showing; a page takes the tab showing when it's blank, and a new tab otherwise. What is open
  /// over the browser goes first. False for anything else, which is left alone.
  @discardableResult
  func openIncoming(_ value: String) -> Bool {
    if let command = bayCommand(value: value) {
      panel = nil
      link = nil
      switch command {
      // The widget's search is a new search, so it doesn't take the page over: a new tab, as from the bar.
      case .search: search(inNewTab: hasPage)
      case .voice: search(inNewTab: hasPage, listening: true)
      case .newTab, .privateTab:
        overlay = .none
        openTab("", privately: command == .privateTab)
      }
      return true
    }
    guard let url = incomingLink(value: value) else { return false }
    overlay = .none
    panel = nil
    link = nil
    // External URLs have no private opener. Never reuse a private blank tab.
    openPageLink(url, from: activeTab.flatMap { $0.private ? nil : $0 }, reuseBlank: true)
    return true
  }

  /// Brings an archived tab back and shows it.
  func restoreArchived(_ id: String) {
    panel = nil
    overlay = .none
    restore(id)
  }

  // MARK: Import

  /// Opens pasted links as background tabs, or files them in the archive, and says how many came in.
  func importLinks(_ tabs: [ImportedTab], archive: Bool) {
    let existing = Set(app.store.tabs().map(\.id))
    let count = Int(app.store.importTabs(tabs: tabs, archive: archive, now: AppModel.now()))
    panel = nil
    guard count > 0 else {
      showToast(strings.t("toast.linksAlreadyHere"))
      return
    }
    if !archive {
      // The store's change notice reconciles these requests when it publishes the new tabs.
      for tab in app.store.tabs() where !existing.contains(tab.id) { scheduler.request(id: tab.id) }
    }
    let key = archive ? (count == 1 ? "toast.archivedTab" : "toast.archivedTabs") : (count == 1 ? "toast.openedTab" : "toast.openedTabs")
    showToast(strings.t(key, ["count": "\(count)"]))
  }

  /// Adds the chosen parts of an export to the space showing; its bookmarks go in a folder named for the browser.
  func importExport(_ chosen: ChosenExport, choice: ImportChoice, folderName: String) -> ImportCounts {
    app.store.importExport(contents: chosen.contents, choice: choice, folderName: folderName, now: AppModel.now())
  }

  func reloadStopped(_ tab: BrowserTab) {
    guard rendererStopped.contains(tab.id) else { return }
    // Reopen the address with a fresh GET, never replay a form request.
    navigate(tab.id, tab.url)
  }

  func retry(_ id: String) {
    guard let failure = failures.removeValue(forKey: id) else { return }
    navigate(failure.tabId, failure.url)
  }

  static func blankTab(spaceId: String, url: String = "", privately: Bool = false) -> BrowserTab {
    let now = AppModel.now()
    return BrowserTab(
      id: UUID().uuidString, url: url, title: "", favicon: nil, createdAt: now, lastVisit: now, snapshot: nil,
      private: privately, spaceId: spaceId, folderId: nil)
  }

  // MARK: Reading progress

  func readingPercent(_ tab: BrowserTab, unfinishedOnly: Bool = false) -> Int32 {
    app.reading.percent(tabId: tab.id, url: tab.url, privateTab: tab.private, unfinishedOnly: unfinishedOnly)
  }

  func setReadingEnabled(_ enabled: Bool) {
    app.reading.setEnabled(enabled: enabled)
    for tab in app.allTabs where views[tab.id] != nil { observeReading(tab) }
    objectWillChange.send()
  }

  func observeReading(_ tab: BrowserTab) {
    guard let view = views[tab.id],
      let options = app.reading.options(tabId: tab.id, url: tab.url, privateTab: tab.private) else { return }
    let index = view.webView.backForwardList.backList.count
    Task { _ = try? await view.runScript(.watchReading, args: ["options": options, "nativeIndex": index]) }
  }

  func continueReading(_ tab: BrowserTab) {
    guard !tab.private, activeTab?.private != true, readingPercent(tab, unfinishedOnly: true) > 0 else { return }
    app.telemetry.browserAction(action: .readingResumed, nowMs: AppModel.now())
    activate(tab.id)
  }
}
