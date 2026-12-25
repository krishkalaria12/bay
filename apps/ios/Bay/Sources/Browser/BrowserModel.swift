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
  private var captureProbe: CaptureProbe?
  private var simulatedLosses = UserDefaults.standard.integer(forKey: "bayRendererLosses")
  #endif

  /// Private WebKit history never enters the disk-backed tab state store.
  private var privateHistory: [String: (profile: String, state: Any)] = [:]
  private var scheduler = TabScheduler()
  private var schedulerTimer: Task<Void, Never>?
  private var retirement: Task<Void, Never>?
  private var lastCapture: Task<Void, Never>?
  private var refreshPending = false
  private var pressure: PagePressure = .normal
  private let pressureSource = DispatchSource.makeMemoryPressureSource(eventMask: [.normal, .warning, .critical], queue: .main)
  private var powerWatch: AnyCancellable?
  @Published private var reasons: [String: String] = [:]
  @Published private(set) var keptAwake: Set<String> = []
  @Published private(set) var recovering: Set<String> = []
  @Published private(set) var rendererStopped: Set<String> = []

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
    }
  }
  /// What pages asked and wait on. A tab's questions wait until it is on screen with nothing over it.
  private var pageRequests = PageRequestQueue()
  /// The question the prompts sheet shows.
  @Published private(set) var shownRequest: PageRequestQueue.Entry?
  private var requestTimer: Task<Void, Never>?
  /// A screen of its own (Settings) is over the browser: no page is active, and VoiceOver skips them.
  @Published var covered = false
  /// A card growing into its page: the tab and where its card sat on screen.
  @Published private(set) var zoom: (tab: BrowserTab, frame: CGRect)?
  @Published private(set) var toast: ToastMessage?
  @Published private(set) var topNote: TopNote?
  /// The bookmarks drawer is out, opened on `drawerFolder` when it has one.
  @Published private(set) var drawerOpen = false
  private(set) var drawerFolder: String?
  /// The drawer shows the space's archived tabs instead of its bookmarks.
  @Published var drawerArchive = false
  private var topNoteTimer: Task<Void, Never>?
  /// The bar is scrolled away while the page scrolls down.
  @Published private(set) var barHidden = false
  /// Tabs whose page wouldn't take Bay's font, and shows in the phone's instead.
  @Published private(set) var fontBlocked: Set<String> = []
  /// The bar is back for a moment on a site that keeps it hidden, after a tap on the screen's bottom edge.
  @Published private(set) var fullscreenPeek = false
  private var peekTimer: Task<Void, Never>?
  /// Media playing (or paused) in each tab, as its page reports it.
  @Published private(set) var media: [String: TabMedia] = [:]
  /// Private tabs are covered once Bay has been in the background, until the owner unlocks them.
  @Published private(set) var locked = false
  /// The search was started for a new tab (from the switcher) rather than for the page on screen.
  @Published private(set) var searchInNewTab = false
  @Published private(set) var searchPrivately = false
  /// The page the bar's search opened over, for a new tab: the sheet's first row edits its address instead.
  @Published private(set) var searchOverPage: BrowserTab?
  /// The search sheet is about the page on screen (editing it, or from its bar), so the page stays frosted behind.
  var searchKeepsPage: Bool { !searchInNewTab || searchOverPage != nil }
  /// The search card starts listening as it opens: the widget's microphone (C7).
  @Published private(set) var searchListening = false
  /// What each loaded page last reported.
  @Published private(set) var navigation: [String: NavigationState] = [:]
  /// Two panes can fail independently, including while the other one has focus.
  typealias PageFailure = (tabId: String, url: String, message: String, portal: Bool)
  @Published private(set) var failures: [String: PageFailure] = [:]
  var failure: PageFailure? { failures[app.activeTabId] }
  /// A split protects both WebKit pages from retirement, even under memory pressure.
  @Published var widePairs = false
  /// The loaded pages, the focused one first.
  @Published private(set) var mounted: [String] = []
  /// The colour at the top of each page, for the strip behind the status bar ([r, g, b]); nil when it has none.
  @Published private(set) var pageColors: [String: [Double]] = [:]
  /// The reads of each page's edge colours under way (refreshPageColors).
  private var colorReads: [String: Task<Void, Never>] = [:]
  /// Find on page, while it is open over the page showing.
  @Published private(set) var find: FindState?
  /// What the blocker stopped on each page, where the engine counts it.
  @Published private(set) var blocked: [String: Int] = [:]
  /// A site shown without blocking until its tab leaves it.
  @Published private(set) var restoredHost: String?
  /// What the element picker does with a tap on the page: hide the element, or describe it.
  enum PickMode { case hide, inspect }
  /// The element picker on the page showing, while it runs.
  @Published private(set) var picking: PickMode?
  /// What the picker selected last.
  @Published private(set) var picked: PickedElement?
  @Published private(set) var editingLayout = false
  @Published private(set) var previewRule: String?
  @Published private(set) var previewPaused = false
  @Published private(set) var elementUndo: [[String]] = []
  private var pickerRevision = 0
  /// What Inspect read about the picked element.
  @Published private(set) var inspected: InspectedElement?
  /// Private tabs' hidden elements, by tab and host: kept in memory only, and gone with the tab.
  private var privateRules: [String: [String: [String]]] = [:]
  private var youtubeWatch: AnyCancellable?
  /// The download the toast above the bar shows: the latest one, until six seconds after it settles.
  @Published private(set) var downloadToastId: String?
  private var downloadToastTimer: Task<Void, Never>?
  @Published private(set) var focusedDownload: String?
  private var downloadCue: String?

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
  @Published private(set) var translations: [String: PageTranslation] = [:]
  /// The tab whose page Reader is showing; a new page in it, or another tab, ends Reader.
  @Published private(set) var readerTab: String?
  /// The address Reader last opened by itself on (a site that keeps Reader on), so coming back stays quiet.
  private var autoReaderUrl: String?
  /// The tab whose card was held, for the pin sheet.
  @Published private(set) var pinTab: BrowserTab?
  /// The link (or bare image) a long press on the page showing opened the link menu for.
  @Published private(set) var link: LinkPress?
  private(set) var preview: LinkPreview?
  private weak var linkOwner: EngineView?
  // The oldest parked page is released first. Neither the page nor its URL goes into session storage.
  private var parkedPreviews: [LinkPreview] = []
  private var previewForeground = true

  private var views: [String: EngineView] = [:]
  /// The address each tab was last counted as a visit for.
  private var visited: [String: String] = [:]
  private var timing: [String: ScriptTiming] = [:]
  private var failed: Set<String> = []
  /// AMP pages each tab already left for their publisher's page. One that comes back stays, so the two never bounce.
  private var ampLeft: [String: Set<String>] = [:]
  private var findTimer: Task<Void, Never>?

  private var toastTimer: Task<Void, Never>?
  /// Tabs stopped from the mini player or the system's controls: the pause report that follows stays out.
  private var stopped: Set<String> = []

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

  /// The page view for a tab, made the first time it is shown and kept while it stays loaded.
  func view(for tab: BrowserTab) -> EngineView {
    if let view = views[tab.id] { return view }
    let view = EngineView(isPrivate: tab.private, profile: tab.spaceId)
    if tab.private {
      if let history = privateHistory.removeValue(forKey: tab.id), history.profile == tab.spaceId {
        view.restorePrivateHistory(history.state)
      }
    } else { view.stateKey = tab.id }
    let id = tab.id
    view.onEvent = { [weak self] event in
      // EngineView reports on the main thread.
      MainActor.assumeIsolated { self?.receive(id, event) }
    }
    views[tab.id] = view
    configure(view, url: tab.url)
    view.loadInitial(tab.url.isEmpty ? nil : tab.url)
    return view
  }

  /// The scheduler only admits new work. A resident page stays in the host until its
  /// serialized retirement has finished and its protection has been checked again.
  func refreshMounted() {
    if let preview, !preview.belongs(to: activeTab) { parkPreview() }
    let tabs = app.allTabs
    parkedPreviews.removeAll { page in
      guard !tabs.contains(where: { page.belongs(to: $0) }) else { return false }
      page.cancel()
      return true
    }
    // An attachment opened directly can clear its address while WKDownload
    // still depends on this web view to resume an interrupted transfer.
    let pages = tabs.filter { !$0.url.isEmpty || views[$0.id]?.hasTransfer == true }
    let profiles = Dictionary(uniqueKeysWithValues: pages.map { ($0.id, $0.spaceId) })
    if !privateHistory.isEmpty {
      privateHistory = privateHistory.filter { profiles[$0.key] == $0.value.profile }
    }
    if !keptAwake.isSubset(of: profiles.keys) { keptAwake.formIntersection(profiles.keys) }
    for (id, view) in views where profiles[id] != view.profile {
      if let destination = profiles[id] {
        // Move and Undo keep the ID but replace the website data store.
        forgetReports(id)
        view.profile = destination
      } else {
        release(id, view)
      }
    }
    let admitted = Set(mounted)
    #if BAY_LAB
    if ForegroundLab.seeded, UserDefaults.standard.bool(forKey: "bayCriticalPressure") { pressure = .critical }
    #endif
    let plan = scheduler.plan(
      tabs: pages.map { activity($0, admitted: admitted.contains($0.id) || $0.id == app.activeTabId) },
      pressure: pressure, memoryMb: Int32(clamping: ProcessInfo.processInfo.physicalMemory / 1_048_576),
      lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, now: Int64(CACurrentMediaTime() * 1000))
    if reasons != plan.reasons { reasons = plan.reasons }
    let active = app.activeTabId
    let next = (hasPage ? [active] : []) + plan.live.filter { $0 != active }
    if next != mounted {
      for id in next where id != active && !admitted.contains(id) && views[id] == nil {
        recordLifecycle(.backgroundLoad, id)
      }
      mounted = next
    }
    if let id = plan.retire, retirement == nil, let view = views[id] {
      retire(id, view, snapshot: plan.snapshot)
    }
    if !plan.waiting {
      schedulerTimer?.cancel()
      schedulerTimer = nil
    } else if schedulerTimer == nil {
      schedulerTimer = Task { [weak self] in
        do { try await Task.sleep(nanoseconds: 1_000_000_000) } catch { return }
        self?.schedulerTimer = nil
        self?.refreshMounted()
      }
    }
  }

  private func activity(_ tab: BrowserTab, admitted: Bool) -> PageActivity {
    let id = tab.id
    let view = views[id]
    return PageActivity(
      id: id, visible: id == app.activeTabId || id == companionId, resident: view != nil || admitted,
      loading: recovering.contains(id) || (view?.webView.isLoading ?? false) || (admitted && navigation[id] == nil && !failed.contains(id)),
      // A page waiting on an answer stays loaded: asleep, its question would be gone.
      draft: view?.hasDraft == true || pageRequests.waits(id), transfer: view?.hasTransfer == true, call: view?.hasCall == true,
      media: media[id]?.report.playing == true || view?.hasPlayingMedia == true, pip: view?.hasPictureInPicture == true,
      kept: keptAwake.contains(id), recent: tab.lastVisit)
  }

  /// Never run policy from a WebKit callback inside an in-progress SwiftUI host update.
  private func scheduleRefresh() {
    guard !refreshPending else { return }
    refreshPending = true
    DispatchQueue.main.async { [weak self] in
      self?.refreshPending = false
      self?.refreshMounted()
    }
  }

  private func retire(_ id: String, _ view: EngineView, snapshot: Bool) {
    let page = view.webView
    retirement = Task { [weak self, weak view, weak page] in
      guard let self, !Task.isCancelled else { return }
      defer {
        if !Task.isCancelled {
          self.retirement = nil
          self.refreshMounted()
        }
      }
      @MainActor func eligible() -> Bool {
        guard !Task.isCancelled, let view, self.views[id] === view, view.webView === page,
              let tab = self.app.allTabs.first(where: { $0.id == id }), tab.spaceId == view.profile else { return false }
        return self.scheduler.canSleep(tab: self.activity(tab, admitted: true))
      }
      guard eligible() else { return }
      if snapshot, self.pressure != .critical { await self.captureTask(id, retiring: true)?.value }
      guard eligible(), let view else { return }
      if view.isPrivate, let history = view.webView.interactionState {
        self.privateHistory[id] = (view.profile, history)
      }
      self.release(id, view)
      self.mounted.removeAll { $0 == id }
      self.recordLifecycle(.tabSleep, id)
    }
  }

  private func release(_ id: String, _ view: EngineView) {
    view.onEvent = nil
    view.saveState()
    view.stop()
    view.removeFromSuperview()
    forgetReports(id)
    views[id] = nil
  }

  private func forgetReports(_ id: String) {
    stopTranslation(id)
    if selection?.tabId == id { selection = nil }
    navigation[id] = nil
    failures[id] = nil
    failed.remove(id)
    timing[id] = nil
    colorReads.removeValue(forKey: id)?.cancel()
    if recovering.contains(id) { recovering.remove(id) }
    if rendererStopped.contains(id) { rendererStopped.remove(id) }
    dropRequests(id)
    if media[id] != nil {
      media[id] = nil
      updateMediaSession()
    }
  }

  private func recordLifecycle(_ action: BrowserAction, _ id: String) {
    guard app.allTabs.first(where: { $0.id == id })?.private == false else { return }
    app.telemetry.browserAction(action: action, nowMs: AppModel.now())
  }

  func reason(for tab: BrowserTab) -> String {
    if rendererStopped.contains(tab.id) { return "stopped" }
    if recovering.contains(tab.id) { return "recovering" }
    switch reasons[tab.id] {
    case "visible": return "active"
    case let value?: return value
    case nil: return "sleeping"
    }
  }

  func sleep(_ tab: BrowserTab) {
    guard tab.id != app.activeTabId, reason(for: tab) == "warm" else { return }
    scheduler.sleep(id: tab.id)
    refreshMounted()
  }

  func wake(_ tab: BrowserTab) {
    guard reason(for: tab) == "sleeping" else { return }
    scheduler.request(id: tab.id)
    recordLifecycle(.tabWake, tab.id)
    refreshMounted()
  }

  func toggleKeepAwake(_ tab: BrowserTab) {
    if keptAwake.remove(tab.id) == nil {
      keptAwake.insert(tab.id)
      if !mounted.contains(tab.id) { scheduler.request(id: tab.id) }
      recordLifecycle(.tabKeepAwake, tab.id)
    }
    refreshMounted()
  }

  /// Takes every page view off the screen and forgets what they reported, for clearing browsing data.
  func closeAllPages() {
    parkedPreviews.forEach { $0.cancel() }
    parkedPreviews.removeAll()
    for id in views.keys { dropRequests(id) }
    overlay = .none
    panel = nil
    retirement?.cancel()
    retirement = nil
    schedulerTimer?.cancel()
    schedulerTimer = nil
    scheduler = TabScheduler()
    keptAwake = []
    privateHistory = [:]
    reasons = [:]
    recovering = []
    rendererStopped = []
    for view in views.values {
      view.onEvent = nil
      view.removeFromSuperview()
    }
    views = [:]
    navigation = [:]
    timing = [:]
    visited = [:]
    media = [:]
    pageColors = [:]
    failures.removeAll()
    failed.removeAll()
    mounted = []
    Engine.setMediaSession(title: nil, site: "", playing: false)
  }

  // MARK: Actions

  func search(inNewTab: Bool, privately: Bool = false, listening: Bool = false) {
    searchInNewTab = inNewTab
    searchPrivately = privately
    searchListening = listening
    searchOverPage = nil
    overlay = .search
  }

  /// The bar's search. Over a page it's for a new tab, so searching never loses the page (a private page's new tab is
  /// private too), and the page stays frosted behind; the sheet's first row edits the page's address instead
  /// (`editPageAddress`). Over a new tab, it searches in that tab.
  func searchFromBar() {
    guard hasPage, let page = activeTab else { return search(inNewTab: false) }
    search(inNewTab: true, privately: page.private)
    searchOverPage = page
  }

  /// The sheet's "this page" row: the search goes back to the page on screen, its address to edit.
  func editPageAddress() {
    searchInNewTab = false
    searchOverPage = nil
  }

  /// Swiped past the last tab: a new tab, its search up.
  func swipedToNewTab() {
    let privately = activeTab?.private ?? false
    openTab("", privately: privately)
    search(inNewTab: false, privately: privately)
  }

  func dismissSearch() {
    overlay = .none
  }

  func open(_ target: OpenTarget, privately: Bool) {
    overlay = .none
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
    if tab.snapshot != nil { cover(tab) }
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
    if let activeTab, activeTab.snapshot != nil { cover(activeTab) }
    didSelectTab()
    if activeTab?.private == false {
      app.telemetry.browserAction(action: .tabJump, nowMs: AppModel.now())
    }
  }

  private func leaveCurrentTab() {
    endFind()
    readerTab = nil
    if picking != nil { endPicking() }
  }

  private func didSelectTab() {
    overlay = .none
    resetBarScroll()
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
  @Published private(set) var restoredCards: [String: UUID] = [:]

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

  /// How long a toast with Undo stays.
  private static let undoNanoseconds: UInt64 = 8_000_000_000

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
    Haptics.tick()
    selectSpace(id)
    if announce { showTopNote(TopNote(text: spaceName(space, strings), space: space)) }
  }

  /// A reading tool's notice: what Inspect, Reader or the element picker did, or why it couldn't.
  func showNotice(_ text: String) {
    show(ToastMessage(text: text, actionLabel: nil, action: nil, notice: true))
  }

  private func show(_ message: ToastMessage) {
    toast = message
    UIAccessibility.post(notification: .announcement, argument: message.actionLabel.map { "\(message.text). \($0)" } ?? message.text)
    toastTimer?.cancel()
    toastTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: message.notice ? 4_000_000_000 : message.action == nil ? 2_500_000_000 : Self.undoNanoseconds)
      guard !Task.isCancelled, self?.toast?.id == message.id else { return }
      self?.toast = nil
    }
  }

  func dismissToast() {
    toast = nil
  }

  // MARK: The bar

  // MARK: Sliding between tabs

  /// Sliding the bar sideways, as Arc Search does: the page follows the finger and the tab beside it comes in as its
  /// picture; let go far or fast enough and it carries on to that tab, else it springs back. The picture stays over the
  /// page it became for a moment, while a page that wasn't loaded draws. Past the last tab a new tab comes in, its search
  /// up as it lands (Safari's way to a new tab).
  @Published private(set) var swipeOffset: CGFloat = 0
  /// The tab coming in beside the page, while there is one that way.
  @Published private(set) var swipeIncoming: BrowserTab?
  /// A new tab is coming in, past the last tab.
  @Published private(set) var swipeIncomingNew = false
  /// The tab just swiped or zoomed to, its picture over its page until the page draws (`cover`).
  @Published private(set) var swipeCover: BrowserTab?
  @Published private(set) var swipeCoverShown = false
  private var swipeSettling: DispatchWorkItem?

  /// The tab the other side of the page, in the switcher's order: left of it for a drag right, and so on.
  private func neighbour(towards: CGFloat) -> BrowserTab? {
    guard towards != 0, let index = app.tabs.firstIndex(where: { $0.id == app.activeTabId }) else { return nil }
    let next = index + (towards < 0 ? 1 : -1)
    return app.tabs.indices.contains(next) ? app.tabs[next] : nil
  }

  /// A drag left from the last tab, which brings a new tab.
  private func towardsNew(_ towards: CGFloat) -> Bool {
    towards < 0 && app.tabs.last?.id == app.activeTabId
  }

  /// The finger has moved `distance` along the bar since the drag began.
  func swipeMoved(_ distance: CGFloat) {
    swipeSettling?.cancel()
    if swipeCover != nil {
      coverTask?.cancel()
      swipeCover = nil
      swipeCoverShown = false
    }
    let next = neighbour(towards: distance)
    if next?.id != swipeIncoming?.id { swipeIncoming = next }
    let toNew = next == nil && towardsNew(distance)
    if toNew != swipeIncomingNew { swipeIncomingNew = toNew }
    // Before the first tab the page gives a little, and comes back.
    swipeOffset = next == nil && !toNew ? distance * 0.18 : distance
  }

  /// The finger left after `distance`, heading for `predicted`: on to the tab coming in, or back.
  func swipeEnded(_ distance: CGFloat, predicted: CGFloat, width: CGFloat) {
    let target = neighbour(towards: distance)
    let toNew = target == nil && towardsNew(distance)
    let flicked = abs(predicted - distance) > 120 && (predicted - distance).sign == distance.sign
    guard target != nil || toNew, abs(distance) > width * 0.28 || flicked else {
      withAnimation(.spring(response: 0.32, dampingFraction: 0.86)) { swipeOffset = 0 }
      settle(after: 0.32) { [weak self] in
        self?.swipeIncoming = nil
        self?.swipeIncomingNew = false
      }
      return
    }
    guard let target else {
      Haptics.press()
      withAnimation(.spring(response: 0.26, dampingFraction: 1)) { swipeOffset = -width }
      settle(after: 0.24) { [weak self] in
        guard let self else { return }
        self.app.dispatch(.tipSeen(id: .bar))
        self.capture(self.app.activeTabId)
        self.swipedToNewTab()
        self.swipeIncomingNew = false
        self.swipeOffset = 0
      }
      return
    }
    Haptics.press()
    withAnimation(.spring(response: 0.26, dampingFraction: 1)) { swipeOffset = distance < 0 ? -width : width }
    settle(after: 0.24) { [weak self] in
      guard let self else { return }
      self.cover(target)
      self.swipeIncoming = nil
      self.swipeOffset = 0
      self.app.dispatch(.tipSeen(id: .bar))
      self.capture(self.app.activeTabId)
      self.activate(target.id)
    }
  }

  /// Holds `tab`'s picture over its page until the page has drawn (most of the way loaded), so a tab coming back from
  /// its saved state never shows white. A page already drawn gets none.
  func cover(_ tab: BrowserTab) {
    coverTask?.cancel()
    // WebKit keeps every loaded page drawn: one that's there already needs no picture, which would only ghost over it.
    guard !drawn(tab.id) else {
      swipeCover = nil
      swipeCoverShown = false
      return
    }
    swipeCover = tab
    swipeCoverShown = true
    coverTask = Task { [weak self] in
      let start = Date()
      try? await Task.sleep(nanoseconds: 140_000_000)
      while !Task.isCancelled, let self, self.app.activeTabId == tab.id, !self.drawn(tab.id), Date().timeIntervalSince(start) < 4 {
        try? await Task.sleep(nanoseconds: 50_000_000)
      }
      guard !Task.isCancelled, let self else { return }
      withAnimation(.easeOut(duration: 0.18)) { self.swipeCoverShown = false }
      try? await Task.sleep(nanoseconds: 180_000_000)
      if !Task.isCancelled { self.swipeCover = nil }
    }
  }

  private var coverTask: Task<Void, Never>?

  /// The page has something on screen: it finished loading, or is most of the way there.
  private func drawn(_ id: String) -> Bool {
    guard let state = navigation[id], !state.url.isEmpty else { return false }
    return !state.isLoading || state.progress >= 0.5
  }

  private func settle(after seconds: Double, _ work: @escaping @MainActor () -> Void) {
    let item = DispatchWorkItem { MainActor.assumeIsolated { work() } }
    swipeSettling = item
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: item)
  }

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

  func resetBarScroll() {
    scrollRun = 0
    if barHidden { barHidden = false }
  }

  /// A tap on the bottom edge of a fullscreen site: the bar for a few seconds.
  func peekBar() {
    fullscreenPeek = true
    resetBarScroll()
    peekTimer?.cancel()
    peekTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 4_000_000_000)
      guard !Task.isCancelled else { return }
      self?.fullscreenPeek = false
    }
  }

  /// How far the person has scrolled the page one way since it last turned: down positive, up negative.
  private var scrollRun = 0.0

  /// Ignore bounce on pages that fit without the bar. Require a deliberate scroll to hide it,
  /// but only a small reversal to regain access to tabs and search.
  private func scrolled(_ tabId: String, offsetY: Double, deltaY: Double) {
    guard tabId == app.activeTabId, let scroll = views[tabId]?.webView.scrollView else { return }
    let travel = Double(scroll.contentSize.height - scroll.bounds.height)
    guard travel >= 48, offsetY > 0, overlay == .none, !covered, !fullscreen, !fullscreenPeek,
          find == nil, picking == nil, tip == nil, !UIAccessibility.isVoiceOverRunning,
          !UIAccessibility.isSwitchControlRunning else {
      scrollRun = 0
      if barHidden { barCameBack(tabId) }
      return
    }
    guard deltaY != 0 else { return }
    scrollRun = (deltaY > 0) == (scrollRun > 0) ? scrollRun + deltaY : deltaY
    if !barHidden, scrollRun >= 48 {
      barHidden = true
    } else if barHidden, scrollRun <= -14 || offsetY < 12 {
      barCameBack(tabId)
    }
  }

  /// Back after a scroll: the page has moved under the bar, so what's along its edges may have changed.
  private func barCameBack(_ tabId: String) {
    resetBarScroll()
    if let view = views[tabId] { refreshPageColors(tabId, view) }
  }

  // MARK: Media

  /// The tab whose media the mini player shows: the latest playing one that isn't on screen, from a site that keeps
  /// its mini player.
  var player: (tab: BrowserTab, media: TabMedia)? {
    let onScreen = overlay == .none && hasPage ? app.activeTabId : nil
    let other = onScreen == nil ? nil : companionId
    return latestMedia { $0.id != onScreen && $0.id != other && !(locked && $0.private) && app.store.siteSetting(url: $0.url).miniPlayer }
  }

  /// Media from a site with its mini player turned off pauses once its tab is left (another tab, or the tab view).
  func pauseMediaLeft() {
    let onScreen = overlay != .tabs && hasPage ? app.activeTabId : nil
    let tabs = app.allTabs
    let other = onScreen == nil ? nil : companionId
    for (id, state) in media where state.report.playing && id != onScreen && id != other {
      guard let tab = tabs.first(where: { $0.id == id }), !app.store.siteSetting(url: tab.url).miniPlayer else { continue }
      command(id, .pauseMedia)
    }
  }

  private func latestMedia(where include: (BrowserTab) -> Bool) -> (tab: BrowserTab, media: TabMedia)? {
    let tabs = app.allTabs
    return media.compactMap { id, state -> (BrowserTab, TabMedia)? in
      guard let tab = tabs.first(where: { $0.id == id }), include(tab) else { return nil }
      return (tab, state)
    }
    .max { a, b in a.1.report.playing == b.1.report.playing ? a.1.at < b.1.at : !a.1.report.playing }
  }

  /// The lock screen and Control Center show the latest media outside private tabs.
  private func updateMediaSession() {
    if let session = latestMedia(where: { !$0.private }) {
      let title = session.media.report.title.isEmpty ? session.tab.title : session.media.report.title
      Engine.setMediaSession(title: title, site: hostOf(url: session.tab.url), playing: session.media.report.playing)
    } else {
      Engine.setMediaSession(title: nil, site: "", playing: false)
    }
  }

  private func mediaControl(_ control: MediaControl) {
    guard let session = latestMedia(where: { !$0.private }) else { return }
    switch control {
    case .toggle: toggleMedia(session.tab.id)
    case .stop: stopMedia(session.tab.id)
    case .skipForward: seekMedia(session.tab.id, by: 10)
    case .skipBackward: seekMedia(session.tab.id, by: -10)
    }
  }

  func toggleMedia(_ tabId: String) {
    command(tabId, .toggleMedia)
  }

  func seekMedia(_ tabId: String, by seconds: Int) {
    command(tabId, .seekMedia, args: ["seconds": seconds])
  }

  func stopMedia(_ tabId: String) {
    stopped.insert(tabId)
    command(tabId, .pauseMedia)
    media[tabId] = nil
    scheduleRefresh()
    updateMediaSession()
  }

  func pictureInPicture(_ tabId: String) {
    command(tabId, .pipMedia)
  }

  /// Runs a media script on a tab's page; one that finds no media there forgets the tab's media.
  private func command(_ tabId: String, _ script: PageScript, args: [String: Any]? = nil) {
    guard let view = views[tabId] else { return }
    Task { [weak self] in
      let result = try? await view.runScript(script, args: args)
      if result == "null" {
        self?.media[tabId] = nil
        self?.scheduleRefresh()
        self?.updateMediaSession()
      }
    }
  }

  private func mediaReported(_ tabId: String, _ report: MediaReport) {
    if !report.playing, stopped.contains(tabId) { return }
    stopped.remove(tabId)
    if media[tabId]?.report.playing != report.playing { scheduleRefresh() }
    media[tabId] = TabMedia(report: report, at: Date())
    updateMediaSession()
    if report.playing { pauseMediaLeft() }
  }

  /// A card picked in the switcher grows into its page (`TabMorph`).
  func pick(_ tab: BrowserTab, frame: CGRect) {
    guard zoom == nil else { return }
    guard !UIAccessibility.isReduceMotionEnabled else {
      activate(tab.id)
      if !tab.url.isEmpty { cover(tab) }
      return
    }
    zoom = (tab, frame)
  }

  func zoomFinished() {
    guard let zoom else { return }
    self.zoom = nil
    activate(zoom.tab.id)
    if !zoom.tab.url.isEmpty { cover(zoom.tab) }
  }

  // MARK: Tips

  /// The first-run tip showing, if any, one at a time and never while anything else is up: what blocking did, over the
  /// first page that finishes loading with it on, then the bar's swipe once two pages are open. It goes after a while
  /// unanswered.
  var tip: TipId? {
    guard overlay == .none, panel == nil, !locked, !covered, link == nil, find == nil else { return nil }
    let seen = app.preferences.tipsSeen
    if !seen.contains(.blocking), hasPage, !activeNavigation.isLoading, blocking == .on, case .ready = app.blockerStatus {
      return .blocking
    }
    guard !seen.contains(.bar) else { return nil }
    return app.tabs.filter { !$0.url.isEmpty && !$0.private }.count > 1 ? .bar : nil
  }

  private var tipTimer: Task<Void, Never>?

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

  /// The space's tabs the switcher's grid shows: a tab showing a pinned page is reached by its pin instead.
  var switcherTabs: [BrowserTab] {
    let pinned = Set(app.pinTabs.values)
    return app.tabs.filter { !pinned.contains($0.id) }
  }

  /// A nil selection keeps ordinary gestures active. An empty selection is still selecting.
  @Published var tabSelection: Set<String>?
  @Published var groupDraft: TabGroupDraft?
  @Published var tabMove: TabMove?
  @Published var returnPin: PinnedSite?

  /// Where each tab's card sits in the switcher, on screen: the page shrinks into it and grows out of it.
  var cardFrames: [String: CGRect] = [:]
  var stackFrames: [String: CGRect] = [:]

  func cardFrame(for id: String) -> CGRect? {
    if let group = group(for: id), group.collapsed { return stackFrames[group.id] }
    return cardFrames[id]
  }
  /// The page shrinking into its card as the switcher opens, until it lands (`openingDone`).
  @Published private(set) var opening: BrowserTab?
  private var openingTask: Task<Void, Never>?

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
  private static let openPictureWait: UInt64 = 400_000_000

  /// Takes the tab's picture, waiting at most `waiting` nanoseconds for it; one that comes later still lands.
  private func captureNow(_ tabId: String, waiting: UInt64) async {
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

  private func captureTask(_ tabId: String, retiring: Bool = false) -> Task<Void, Never>? {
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
  /// Where a space switched to from a page starts, beside the screen on the side its space sits; slid to 0 at once.
  @Published private(set) var spaceSlide: CGFloat = 0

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
    if overlay == .none, let tab = activeTab, !tab.url.isEmpty { cover(tab) }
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
    Haptics.tick()
    editTabs(.moveFolder(id: id, beside: beside, after: after), strings.t("toast.folderMoved"))
  }

  /// Makes a pin an Essential or a pinned row, in `folderId` or loose, and beside the pin `beside` when it was dropped
  /// on one (after it when `after`).
  func movePin(_ site: PinnedSite, kind: PinKind, folderId: String?, beside: String? = nil, after: Bool = false) {
    Haptics.tick()
    editTabs(.movePin(id: site.id, kind: kind, folderId: folderId, beside: beside, after: after), strings.t("toast.pinMoved"))
  }

  func moveTab(_ tab: BrowserTab, to spaceId: String) {
    guard let space = app.spaces.first(where: { $0.id == spaceId && $0.id != tab.spaceId }) else { return }
    tabMove = TabMove(ids: [tab.id], destination: space)
  }

  /// Private moves have no Undo history.
  func commitMoveTab(_ tab: BrowserTab, to spaceId: String) {
    guard tab.spaceId != spaceId, let space = app.spaces.first(where: { $0.id == spaceId }) else { return }
    Haptics.press()
    let action = Action.moveTab(id: tab.id, spaceId: spaceId, folderId: nil)
    let text = strings.t("tabs.movedTo", ["space": spaceName(space, strings)])
    if tab.private {
      if app.dispatch(action) { showTopNote(TopNote(text: text, space: space)) }
    } else {
      editTabs(.moveTabs(ids: [tab.id], spaceId: spaceId), text)
    }
    refreshMounted()
  }

  /// A tab card being dragged in the tab view: the space in the bar it's over, which lights up and takes it when let go.
  @Published var cardDropSpace: String?
  /// Where each space sits in the tab view's bar, on screen, for a dragged card to find the one it's over.
  var spaceDropFrames: [String: CGRect] = [:]

  /// The space in the bar under `point`, a dragged card's place on screen.
  func cardDragged(to point: CGPoint?) {
    let over = point.flatMap { point in spaceDropFrames.first { $0.value.insetBy(dx: -6, dy: -14).contains(point) }?.key }
    if over != cardDropSpace {
      if over != nil { UISelectionFeedbackGenerator().selectionChanged() }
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
    Haptics.tick()
    pinTab = tab
    panel = .pin
  }

  /// Sets how a tab's page is pinned from its sheet, which stays open: nil unpins it (with Undo), and a pin already
  /// there moves rather than toggling off.
  func setPin(_ tab: BrowserTab, kind: PinKind?, folderId: String?) {
    let current = pinForTab(tab)
    guard let kind else {
      if let current {
        Haptics.tick()
        unpin(current)
      }
      return
    }
    if let current {
      guard current.kind != kind || current.folderId != folderId else { return }
      movePin(current, kind: kind, folderId: folderId)
    } else {
      Haptics.tick()
      editTabs(.pinTabs(ids: [tab.id], pinIds: [UUID().uuidString], kind: kind, folderId: folderId, beside: nil, after: false), strings.t("toast.pinned"))
    }
  }

  /// A copy of a tab beside it, in the background.
  func duplicate(_ tab: BrowserTab) {
    guard !tab.url.isEmpty else { return }
    Haptics.tick()
    openTab(tab.url, privately: tab.private, background: true)
  }

  /// Session-only. A preview never unfolds the folder, even after its page becomes active.
  @Published var pinFolderToggles: [String: Bool] = [:]
  var pinPreviewReturn: (space: String, folder: String, anchor: CGFloat)?
  var drawerOpenFolders: [String: Set<String>] = [:]

  @Published private var folderOrigin: (tab: String, url: String, bookmarks: Bool)?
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

  /// A pin's page: its tab in the space when one is open there, else a new one.
  func openPin(_ site: PinnedSite) {
    guard site.spaceId == app.activeSpaceId else { return }
    if let open = app.pinTabs[site.id] {
      activate(open)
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

  /// The tab button keeps the live page for this parent. Close and swipe down still discard it.
  func showTabsFromPreview() {
    guard panel == .link, preview != nil else { return }
    overlay = .tabs
    parkPreview()
  }

  private func parkPreview() {
    if let page = preview {
      preview = nil
      page.view.parkPreview()
      parkedPreviews.append(page)
      if parkedPreviews.count > 2 { parkedPreviews.removeFirst().cancel() }
      if !page.parent.private { app.telemetry.browserAction(action: .previewParked, nowMs: AppModel.now()) }
    }
    panel = nil
  }

  func returnToPreviews() {
    previewForeground = true
    resumePreview()
  }

  func resumePreview() {
    guard previewForeground, panel == nil, overlay == .none, !covered, !drawerOpen, !tabChoicesLocked,
          let index = parkedPreviews.firstIndex(where: { $0.belongs(to: activeTab) }) else { return }
    let page = parkedPreviews.remove(at: index)
    linkOwner = views[page.parent.id]
    linkOwner?.presentedLink = page.original
    link = page.link
    preview = page
    page.view.resumePreview()
    panel = .link
    if !page.parent.private { app.telemetry.browserAction(action: .previewResumed, nowMs: AppModel.now()) }
  }

  private func showLinkMenu(_ press: LinkPress) {
    Haptics.tick()
    guard panel != .link, let parent = activeTab else { return }
    linkOwner = views[parent.id]
    linkOwner?.presentedLink = press.url
    link = press
    if isWebUrl(value: press.url) {
      if let index = parkedPreviews.firstIndex(where: { $0.parent.id == parent.id }) {
        parkedPreviews.remove(at: index).cancel()
      }
      let page = LinkPreview(parent: parent, link: press)
      configure(page.view, url: press.url)
      page.start(store: app.store)
      preview = page
      if !parent.private { app.telemetry.browserAction(action: .previewOpened, nowMs: AppModel.now()) }
    }
    panel = .link
  }

  /// Adopt the live page before dispatching. Even a synchronous host update must find it in the cache.
  func keepPreview(background: Bool) {
    guard panel == .link, let page = preview, page.belongs(to: activeTab) else { return }
    let parent = page.parent
    let tab = Self.blankTab(spaceId: parent.spaceId, url: page.address, privately: parent.private)
    let view = page.view
    preview = nil
    view.removeFromSuperview()
    view.isLinkPreview = false
    view.stateKey = tab.private ? nil : tab.id
    view.onEvent = { [weak self] event in
      MainActor.assumeIsolated { self?.receive(tab.id, event) }
    }
    configure(view, url: tab.url)
    views[tab.id] = view
    panel = nil
    if !background { leaveCurrentTab() }
    guard app.dispatch(.newTab(tab: tab, background: background)) else {
      views[tab.id] = nil
      page.cancel()
      return
    }
    if background { refreshMounted() } else { didSelectTab() }
    if let state = page.state, !state.url.isEmpty { navigated(tab.id, state) }
    if let status = page.renderer { receive(tab.id, .renderer(status)) }
    if !tab.private {
      app.telemetry.browserAction(action: background ? .previewBackground : .previewPromoted, nowMs: AppModel.now())
    }
  }

  /// Shares a page address (a link's, an image's) through the system's share sheet.
  func share(_ address: String) {
    guard let url = URL(string: cleanUrl(url: address)) else { return }
    present(UIActivityViewController(activityItems: [url], applicationActivities: nil))
  }

  func copy(_ address: String) {
    UIPasteboard.general.string = cleanUrl(url: address)
    showToast(strings.t("toast.linkCopied"))
  }

  /// Saves a web image to the photo library.
  func saveImage(_ address: String) {
    Task {
      do {
        try await Engine.saveImage(address)
        showToast(strings.t("toast.savedToPhotos"))
      } catch {
        showToast(strings.t("toast.imageNotSaved"))
      }
    }
  }

  /// Something over the page may have gone: a held preview or a waiting question can come up. A question waits out the
  /// last sheet's leaving, which a new one would otherwise be lost in.
  func screenCleared() {
    resumePreview()
    guard !pageRequests.entries.isEmpty else { return }
    requestTimer?.cancel()
    requestTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 500_000_000)
      if !Task.isCancelled { self?.showRequest() }
    }
  }

  /// Asks the next question of the tab on screen, once nothing is over its page.
  private func showRequest() {
    guard shownRequest == nil, panel == nil, overlay == .none, !covered, !drawerOpen, !tabChoicesLocked,
          let next = nextRequest() else { return }
    shownRequest = next
    panel = .request
  }

  /// The tab on screen's oldest question, past the sign-ins a saved login answers.
  private func nextRequest() -> PageRequestQueue.Entry? {
    while let entry = pageRequests.next(for: app.activeTabId) {
      guard entry.request.kind == .auth, signInSilently(entry.tabId, entry.request) else { return entry }
      pageRequests.remove(entry)
    }
    return nil
  }

  /// Another tab came up under the prompts sheet: its question waits for its own tab again.
  func leaveRequest() {
    guard let shown = shownRequest, shown.tabId != app.activeTabId else { return }
    shownRequest = nil
    if panel == .request { panel = nil }
  }

  /// Refuses everything a tab has asked: it is closing, or going somewhere else.
  private func dropRequests(_ tabId: String) {
    let dropped = pageRequests.drop(tabId)
    if shownRequest?.tabId == tabId {
      shownRequest = nil
      if panel == .request { panel = nil }
    }
    for entry in dropped { refuse(entry.request, in: tabId) }
  }

  private func refuse(_ request: PageRequest, in tabId: String) {
    views[tabId]?.answerPageRequest(id: request.id, accepted: false, value: nil, username: nil, password: nil)
  }

  /// Answers the page question on show, then shows the tab's next one waiting, if any. `save` files the sign-in typed
  /// into the server's HTTP sign-in, never from a private tab.
  func answerPageRequest(accepted: Bool, value: String? = nil, username: String? = nil, password: String? = nil, save: Bool = false) {
    guard let current = shownRequest else { return }
    pageRequests.remove(current)
    shownRequest = nil
    views[current.tabId]?.answerPageRequest(id: current.request.id, accepted: accepted, value: value, username: username, password: password)
    if save, accepted, current.request.kind == .auth, let username, let password, !isPrivate(current.tabId) {
      _ = app.logins.save(url: current.request.url, username: username, password: password, now: AppModel.now())
    }
    guard panel == .request else { return }
    shownRequest = nextRequest()
    if shownRequest == nil { panel = nil }
  }

  /// Tabs and sites answered from a saved login whose server hasn't accepted it yet: asking again right after means the
  /// saved password is wrong, so that time the sheet asks.
  private var signedInSilently: Set<String> = []

  /// Answers a sign-in with the login saved for its site; false when there's none, it just failed, or the tab is private
  /// (its sign-ins stay in the private session).
  private func signInSilently(_ tabId: String, _ request: PageRequest) -> Bool {
    let key = "\(tabId) \(loginOrigin(request.url))"
    if signedInSilently.remove(key) != nil { return false }
    guard !isPrivate(tabId), let login = app.logins.find(url: request.url), let view = views[tabId] else { return false }
    signedInSilently.insert(key)
    view.answerPageRequest(id: request.id, accepted: true, value: nil, username: login.username, password: login.password)
    return true
  }

  private func loginOrigin(_ url: String) -> String {
    originOf(value: url) ?? url
  }

  /// The icon the page names, for its site; the core keeps it when the site has none yet, or only a small one.
  private func fetchIcon(_ view: EngineView, pageUrl: String) {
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

  private func isPrivate(_ tabId: String) -> Bool {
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

  private func checkDownload(_ address: String, profile: String, isPrivate: Bool, decide: @escaping (Bool) -> Void) {
    let matches = app.store.downloadMatches(address: address, profile: profile, isPrivate: isPrivate)
    guard !matches.isEmpty else { return decide(true) }
    guard let tab = activeTab, tab.private == isPrivate,
          isPrivate ? profile.hasPrefix(tab.spaceId + "/") : profile == tab.spaceId
    else { return decide(false) }
    if let active = matches.first, active.state == .downloading {
      if !isPrivate { app.telemetry.browserAction(action: .downloadActive, nowMs: AppModel.now()) }
      downloadToastTimer?.cancel()
      downloadCue = nil
      downloadToastId = active.id
      showDownload(active.id)
      UIAccessibility.post(notification: .announcement, argument: strings.t("downloads.inProgress", ["filename": active.filename]))
      return decide(false)
    }
    guard let saved = matches.first(where: { $0.path.map(Engine.downloadExists) == true }) else { return decide(true) }
    guard let presenter = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .flatMap(\.windows).first(where: \.isKeyWindow)?.rootViewController, presenter.presentedViewController == nil
    else { return decide(false) }
    let alert = UIAlertController(title: strings.t("downloads.alreadySaved"), message: saved.filename, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: strings.t("downloadToast.open"), style: .default) { [weak self] _ in
      guard self?.activeTab?.id == tab.id else { return decide(false) }
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadOpen, nowMs: AppModel.now()) }
      decide(false)
      // Quick Look must present from the browser after the alert has dismissed.
      if let transition = presenter.transitionCoordinator {
        transition.animate(alongsideTransition: nil) { _ in self?.openDownload(saved) }
      } else {
        self?.openDownload(saved)
      }
    })
    alert.addAction(UIAlertAction(title: strings.t("downloads.again"), style: .default) { [weak self] _ in
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadAgain, nowMs: AppModel.now()) }
      decide(true)
    })
    alert.addAction(UIAlertAction(title: strings.t("downloads.cancel"), style: .cancel) { [weak self] _ in
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadCancel, nowMs: AppModel.now()) }
      decide(false)
    })
    presenter.present(alert, animated: true)
  }

  /// The download toast's item, while it has one.
  var downloadToast: DownloadItem? {
    downloadToastId.flatMap { id in app.downloads.first { $0.id == id && !(locked && $0.private) } }
  }

  /// Shows the toast for a download's update; a Wallet pass or a calendar invitation opens itself once saved.
  func downloadUpdated(_ update: DownloadEvent) {
    // Progress is already observed through the store. Older transfers must not steal the latest toast.
    guard update.state != .progress else { return }
    scheduleRefresh()
    if update.state == .started { downloadCue = update.id }
    if !(locked && update.private) {
      let status: String
      switch update.state {
      case .started: status = strings.t("downloadToast.started", ["filename": update.filename])
      case .finished: status = strings.t("downloadToast.downloaded", ["filename": update.filename])
      case .failed: status = "\(update.filename), \(strings.t("downloads.status.failed"))"
      case .cancelled: status = "\(update.filename), \(strings.t("downloads.status.cancelled"))"
      case .progress: return
      }
      UIAccessibility.post(notification: .announcement, argument: status)
    }
    downloadToastId = update.id
    downloadToastTimer?.cancel()
    if update.state == .finished, opensWhenFinished(filename: update.filename), let item = app.downloads.first(where: { $0.id == update.id }) {
      openDownload(item)
    }
    guard update.state != .started else { return }
    downloadToastTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 6_000_000_000)
      guard !Task.isCancelled else { return }
      self?.downloadToastId = nil
    }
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

  /// Opens a finished download in the phone's viewer for its kind.
  func openDownload(_ item: DownloadItem) {
    guard item.state == .finished, let path = item.path else { return }
    do {
      try Engine.openDownload(path)
    } catch {
      showToast(strings.t("downloads.status.failed"))
    }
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

  private func observeReading(_ tab: BrowserTab) {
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

  // MARK: Page reports

  private func receive(_ tabId: String, _ event: EngineEvent) {
    switch event {
    case .activityChanged:
      scheduleRefresh()
    case .renderer(let status):
      failures[tabId] = nil
      switch status {
      case .recovering:
        recovering.insert(tabId)
      case .recovered:
        recovering.remove(tabId)
        recordLifecycle(.rendererRecovered, tabId)
        capture(tabId)
      case .stopped:
        recovering.remove(tabId)
        rendererStopped.insert(tabId)
        recordLifecycle(.rendererStopped, tabId)
      case .cancelled:
        recovering.remove(tabId)
        rendererStopped.remove(tabId)
      }
      scheduleRefresh()
    case .navigation(let state): navigated(tabId, state)
    case .failure(let error):
      failed.insert(tabId)
      scheduleRefresh()
      let url = error.url.isEmpty ? (navigation[tabId]?.url ?? "") : error.url
      failures[tabId] = (tabId, url, error.message, networkSignIn(url: url, code: error.code, captive: false))
    case .newWindow(let url, let isPrivate, let directLink):
      guard isWebUrl(value: url), let opener = app.allTabs.first(where: { $0.id == tabId && $0.private == isPrivate }) else { return }
      openPageLink(url, from: opener, route: directLink, background: tabId != app.activeTabId)
    case .pageMessage(let message):
      if message == "{\"type\":\"translationReady\"}" {
        translations[tabId]?.wake += 1
        return
      }
      if message.hasPrefix("{\"type\":\"siteSearch\"") {
        _ = app.store.discoverSite(tabId: tabId, message: message)
        return
      }
      if message == "{\"type\":\"readingEntry\"}" {
        if let tab = app.allTabs.first(where: { $0.id == tabId }) { observeReading(tab) }
        return
      }
      if message == "{\"type\":\"scrollCorrected\"}" {
        if app.allTabs.contains(where: { $0.id == tabId && !$0.private }) {
          app.telemetry.browserAction(action: .scrollCorrected, nowMs: AppModel.now())
        }
        return
      }
      if message.hasPrefix("{\"type\":\"reading\"") {
        if let tab = app.allTabs.first(where: { $0.id == tabId }),
          app.reading.observe(space: tab.spaceId, tabId: tab.id, url: tab.url, privateTab: tab.private, message: message),
          overlay == .tabs { objectWillChange.send() }
        return
      }
      if let report = parseMediaMessage(message: message) {
        mediaReported(tabId, report)
      } else if tabId == app.activeTabId, let text = parsePageSelection(message: message) {
        selection = text.isEmpty ? nil : PageSelection(tabId: tabId, text: text, address: selectedAddress(text: text))
      } else if tabId == app.activeTabId, picking != nil, let element = parsePickedMessage(message: message) {
        pickerRevision += 1
        previewRule = nil
        picked = element
        if picking == .inspect { inspectPicked() }
      } else if tabId == app.activeTabId, let press = parseImagePress(message: message) {
        showLinkMenu(LinkPress(url: press.url, title: press.title, x: nil, y: nil, image: true))
      }
    case .linkPress(let press):
      if tabId == app.activeTabId { showLinkMenu(press) }
    case .blockedCount(let count):
      blocked[tabId] = count
    case .scroll(let offsetY, let deltaY):
      scrolled(tabId, offsetY: offsetY, deltaY: deltaY)
    case .pageRequest(let request):
      // A page in the background must not take over a foreground sheet, ask for the wrong site or use a saved sign-in:
      // its question waits until its tab is visited.
      pageRequests.add(request, from: tabId)
      showRequest()
    default:
      break
    }
  }

  /// The colour along a page's top edge: as it draws it, else as its styles say (before it has drawn).
  private func readPageColors(_ tabId: String, _ view: EngineView) async {
    if let drawn = await view.edgeColors() {
      pageColors[tabId] = drawn.top
      return
    }
    pageColors[tabId] = (try? await view.runScript(.pageColor, args: nil))
      .flatMap { try? JSONDecoder().decode([Double]?.self, from: Data($0.utf8)) } ?? nil
  }

  /// Reads a page's edge colours now and again a moment later, once a page that fetches what it shows has drawn it.
  private func refreshPageColors(_ tabId: String, _ view: EngineView) {
    colorReads[tabId]?.cancel()
    colorReads[tabId] = Task { [weak self] in
      await self?.readPageColors(tabId, view)
      try? await Task.sleep(nanoseconds: 1_500_000_000)
      guard !Task.isCancelled else { return }
      await self?.readPageColors(tabId, view)
    }
  }

  /// Bay changed between light and dark, and pages that follow it changed too: the strip above each takes its new colour.
  func schemeChanged() {
    for (tabId, view) in views { refreshPageColors(tabId, view) }
  }

  private func navigated(_ tabId: String, _ state: NavigationState) {
    let before = navigation[tabId]
    let started = state.isLoading && !(navigation[tabId]?.isLoading ?? false)
    let finished = !state.isLoading && (navigation[tabId]?.isLoading ?? true)
    let moved = navigation[tabId]?.url != state.url
    if started || finished || before == nil { scheduleRefresh() }
    if navigation[tabId] != state { navigation[tabId] = state }
    if (started || moved), selection?.tabId == tabId { selection = nil }
    if moved, let view = views[tabId] { configure(view, url: state.url) }
    if tabId == app.activeTabId, let restoredHost, hostOf(url: state.url) != restoredHost {
      // A site shown without blocking for one visit gets its blocking back once the tab is somewhere else.
      self.restoredHost = nil
      applyBlockingPauses()
    }
    if started {
      stopTranslation(tabId)
      if tabId == app.activeTabId { resetBarScroll() }
      blocked[tabId] = nil
      if tabId == app.activeTabId { endFind() }
      if readerTab == tabId { readerTab = nil }
      if tabId == app.activeTabId { pickerGone() }
      failed.remove(tabId)
      failures[tabId] = nil
      // A new document has no media until it reports some.
      if media[tabId] != nil {
        media[tabId] = nil
        updateMediaSession()
      }
    }
    if finished, tabId == app.activeTabId { openReaderBySite(tabId, url: state.url) }
    // Read when a load finishes, and when a site that runs as an app moves to another page without one (YouTube's Shorts
    // are dark under a white feed).
    let movedWithin = before != nil && moved && !state.isLoading
    if finished || movedWithin, let view = views[tabId] {
      refreshPageColors(tabId, view)
    }
    if finished, let view = views[tabId] {
      let contents = strings.t("markdown.contents")
      Task {
        if (try? await view.runScript(.markdownDocument, args: ["contents": contents])) == "true",
           views[tabId] === view, !view.isPrivate, !isPrivate(tabId) {
          app.telemetry.browserAction(action: .markdownOpened, nowMs: AppModel.now())
        }
      }
      // The site's icon, unless the tab is private: its icon would say what was opened privately.
      if !isPrivate(tabId) { fetchIcon(view, pageUrl: state.url) }
    }
    let rules = app.allTabs.first { $0.id == tabId }.map { pageHidden($0, url: state.url) } ?? PageRules(host: "", rules: [], selectors: [])
    let plan = scriptsFor(
      timing: timing[tabId] ?? initialTiming(),
      state: NavigationReport(url: state.url, progress: state.progress, isLoading: state.isLoading), hasRules: !rules.isEmpty)
    timing[tabId] = plan.timing
    if plan.hideElements, let view = views[tabId] { hide(rules, in: view) }
    if plan.watchMedia, let view = views[tabId] {
      // Early in each load (so text doesn't jump late) and again once it finishes.
      applyTweaks(tabId, url: state.url)
      Task {
        _ = try? await view.runScript(.watchMedia)
        _ = try? await view.runScript(.watchSelection)
        // WebKit's menu hook knows links but not bare images, so the page reports their long presses itself.
        _ = try? await view.runScript(.watchImages)
      }
    }

    if state.blank {
      app.dispatch(.updateTab(id: tabId, update: TabUpdate(url: "", title: "", favicon: nil, lastVisit: nil, snapshot: nil)))
      return
    }
    guard isWebUrl(value: state.url) else { return }
    if failed.contains(tabId) {
      app.dispatch(.updateTab(id: tabId, update: TabUpdate(url: state.url, title: nil, favicon: nil, lastVisit: nil, snapshot: nil)))
      return
    }
    app.dispatch(
      .updateTab(
        id: tabId,
        update: TabUpdate(
          url: state.url, title: state.isLoading && state.title.isEmpty ? nil : state.title, favicon: nil, lastVisit: nil, snapshot: nil)))
    // Private pages stay out of history.
    guard let tab = app.allTabs.first(where: { $0.id == tabId }), !tab.private else { return }
    #if BAY_LAB
    if ForegroundLab.seeded, finished, simulatedLosses > 0, let view = views[tabId], tabId == app.activeTabId,
       !ForegroundLab.options.bool(forKey: "bayLossAfterSubmit") || URL(string: state.url)?.path == "/submitted" {
      simulatedLosses -= 1
      DispatchQueue.main.async { [weak self, weak view] in
        guard let self, let view, self.views[tabId] === view, self.app.activeTabId == tabId else { return }
        view.webViewWebContentProcessDidTerminate(view.webView)
      }
    }
    #endif
    if finished || movedWithin { observeReading(tab) }
    if finished, let view = views[tabId], app.store.canDiscoverSite(tabId: tabId) {
      Task { _ = try? await view.runScript(.discoverSite) }
    }
    if !state.title.isEmpty, visited[tabId] == state.url {
      app.dispatch(.pageTitle(url: state.url, title: state.title))
    }
    if !state.isLoading, visited[tabId] != state.url {
      visited[tabId] = state.url
      app.dispatch(
        .visit(spaceId: tab.spaceId, url: state.url, title: state.title, favicon: nil, now: AppModel.now()))
      // The tab's picture once the page has drawn: a newer visit replaces it.
      Task { [weak self] in
        try? await Task.sleep(nanoseconds: 600_000_000)
        self?.capture(tabId)
      }
    }
  }
}

// MARK: - The page menu

extension BrowserModel {
  private var activeView: EngineView? { views[app.activeTabId] }

  /// The address the page showing is at: what it last reported, else its tab's.
  var activeUrl: String {
    let reported = activeNavigation.url
    return reported.isEmpty ? (activeTab?.url ?? "") : reported
  }

  func repairReload() {
    activeView?.webView.reloadFromOrigin()
  }

  /// Media grants last for the page. End any active streams before replacing the document.
  func resetPagePermissions() {
    guard let web = activeView?.webView else { return }
    web.setCameraCaptureState(.none, completionHandler: nil)
    web.setMicrophoneCaptureState(.none, completionHandler: nil)
    web.reload()
  }

  struct SiteRemoval {
    let domain: String
    let confirm: () -> Void
  }

  /// WebKit groups website records by registrable domain. Show the actual record in the
  /// confirmation and retain that exact store rather than resolving the active space again.
  func prepareSiteRemoval(_ ready: @escaping (SiteRemoval) -> Void) {
    guard let view = activeView, let url = view.webView.url, let host = url.host?.lowercased(),
          ["https", "http"].contains(url.scheme ?? ""), url.absoluteString == activeUrl else { return }
    let web = view.webView
    let profile = view.profile
    let store = web.configuration.websiteDataStore
    let types = WKWebsiteDataStore.allWebsiteDataTypes()
    store.fetchDataRecords(ofTypes: types) { [weak self, weak web] records in
      guard let self, let web, self.activeView?.webView === web, web.url == url, self.activeView?.profile == profile else { return }
      let matches = records.filter { record in
        let domain = record.displayName.lowercased()
        return !domain.isEmpty && (host == domain || (domain.contains(".") && host.hasSuffix("." + domain)))
      }
      guard let record = matches.max(by: { $0.displayName.count < $1.displayName.count }) else {
        self.showToast(self.strings.t("site.repair.empty"))
        return
      }
      ready(SiteRemoval(domain: record.displayName) { [weak self, weak web] in
        guard let self, let web, self.activeView?.webView === web, web.url == url, self.activeView?.profile == profile else { return }
        self.panel = nil
        if self.activeTab?.private == false { self.app.telemetry.browserAction(action: .repairClear, nowMs: AppModel.now()) }
        store.removeData(ofTypes: types, for: [record]) { [weak self, weak web] in
          guard let self, let web, self.activeView?.webView === web, web.url == url, self.activeView?.profile == profile else { return }
          web.reloadFromOrigin()
        }
      })
    }
  }

  func goBack() {
    guard canReturnToFolder, let origin = folderOrigin else {
      activeView?.goBack()
      return
    }
    folderOrigin = nil
    if origin.bookmarks { openDrawer() } else { overlay = .tabs }
  }
  func goForward() { activeView?.goForward() }
  func reload() { activeView?.reload() }
  func stop() { activeView?.stop() }

  /// The page showing is pinned in its space, either way.
  var isPinned: Bool {
    activeTab.flatMap(pinForTab) != nil
  }

  var isBookmarked: Bool {
    guard let url = activeTab?.url, !url.isEmpty else { return false }
    return app.store.isBookmarked(spaceId: app.activeSpaceId, url: url)
  }

  /// The page menu's Pin: unpins a pinned page; otherwise pins it as an Essential, or, when the space has folders,
  /// offers the ways to pin it.
  func togglePin() {
    guard let tab = activeTab, !tab.private else { return }
    if let pin = pinForTab(tab) {
      Haptics.tick()
      unpin(pin)
    } else if !app.folders.isEmpty {
      showPinMenu(tab)
    } else {
      Haptics.tick()
      editTabs(.pinTabs(ids: [tab.id], pinIds: [UUID().uuidString], kind: .essential, folderId: nil, beside: nil, after: false), strings.t("toast.pinned"))
    }
  }

  func toggleBookmark() {
    guard let tab = activeTab, !tab.url.isEmpty else { return }
    Haptics.tick()
    let bookmarked = isBookmarked
    app.dispatch(
      .toggleBookmark(
        spaceId: app.activeSpaceId,
        bookmark: .url(id: UUID().uuidString, parentId: "bookmarks", title: tab.title.isEmpty ? tab.url : tab.title, url: tab.url, addedAt: AppModel.now())))
    if bookmarked {
      showToast(strings.t("toast.unbookmarked"))
    } else {
      showToast(strings.t("toast.bookmarked"), actionLabel: strings.t("toast.showBookmarks")) { [weak self] in self?.openDrawer() }
    }
  }

  func share() {
    share(activeUrl)
  }

  func copyLink() {
    copy(activeUrl)
  }

  func translate() {
    if translations[app.activeTabId]?.status == .running {
      stopTranslation(app.activeTabId)
    } else {
      translate(to: strings.locale)
    }
  }

  func translate(to locale: String) {
    guard let view = activeView else { return }
    let tab = app.activeTabId
    stopTranslation(tab)
    translations[tab] = PageTranslation(view: view, tab: tab, url: activeUrl, target: locale)
    panel = .translation
  }

  private func stopTranslation(_ tab: String) {
    guard let page = translations.removeValue(forKey: tab) else { return }
    page.restore()
    if tab == app.activeTabId && panel == .translation { panel = nil }
  }

  // MARK: Hide elements and Inspect

  /// The elements hidden on a tab's site: its own list in a private tab, else the site's saved one.
  func hiddenSelectors(_ tab: BrowserTab, url: String? = nil) -> [String] {
    let address = url ?? tab.url
    if tab.private { return privateRules[tab.id]?[hostOf(url: address)] ?? [] }
    return app.store.hiddenSelectors(url: address)
  }

  /// Everything a page hides: its site's hidden elements, and on YouTube what Settings > YouTube cleans up.
  private struct PageRules {
    let host: String
    let rules: [String]
    let selectors: [String]
    var isEmpty: Bool { rules.isEmpty && selectors.isEmpty }
  }

  private func pageHidden(_ tab: BrowserTab, url: String) -> PageRules {
    PageRules(host: hostOf(url: url), rules: hiddenSelectors(tab, url: url), selectors: youtubeSelectors(cleanup: app.preferences.youtube, url: url))
  }

  /// A change to Settings > YouTube reaches the YouTube pages already open.
  private func applyHiddenToOpenPages() {
    for (tabId, view) in views {
      guard let tab = app.allTabs.first(where: { $0.id == tabId }) else { continue }
      let reported = navigation[tabId]?.url ?? ""
      hide(pageHidden(tab, url: reported.isEmpty ? tab.url : reported), in: view)
    }
  }

  /// The elements hidden on the page showing.
  var activeHidden: [String] { activeTab.map { hiddenSelectors($0, url: activeUrl) } ?? [] }

  private func hide(_ page: PageRules, in view: EngineView) {
    Task { _ = try? await view.runScript(.hideElements, args: ["host": page.host, "rules": page.rules, "selectors": page.selectors]) }
  }

  /// Keeps the site's hidden elements and applies them to the page showing at once.
  private func setHidden(_ selectors: [String], remember: Bool = true) {
    guard let tab = activeTab else { return }
    if remember { elementUndo = Array(elementUndo.suffix(19)) + [activeHidden] }
    pickerRevision += 1
    previewRule = nil
    editingLayout = false
    picked = nil
    let host = hostOf(url: activeUrl)
    if tab.private {
      privateRules[tab.id, default: [:]][host] = selectors
    } else {
      app.dispatch(.hiddenElements(host: host, selectors: selectors))
    }
    applyHiddenToOpenPages()
  }

  /// Starts the element picker: a tap on the page then picks what's under it, and links don't open.
  func startPicking(_ mode: PickMode) {
    guard let view = activeView else { return }
    if readerTab == app.activeTabId {
      stopTranslation(app.activeTabId)
      readerTab = nil
      Task { _ = try? await view.runScript(.closeReader) }
    }
    Task { [weak self] in
      guard (try? await view.runScript(.startPicker)) == "true", self?.activeView === view else { return }
      self?.picked = nil
      self?.inspected = nil
      self?.picking = mode
    }
  }

  func endPicking() {
    if let view = activeView { Task { _ = try? await view.runScript(.stopPicker) } }
    pickerGone()
  }

  /// The picker's state goes with its page (a new document, another tab), which stops it anyway.
  private func pickerGone() {
    pickerRevision += 1
    editingLayout = false
    previewRule = nil
    elementUndo = []
    picking = nil
    picked = nil
    inspected = nil
    if panel == .inspect { panel = nil }
  }

  /// Picks the element around the picked one.
  func pickParent() {
    guard let view = activeView else { return }
    Task { [weak self] in
      let moved = (try? await view.runScript(.pickParent)) == "true"
      if !moved, let self { self.showNotice(self.strings.t("notice.noParent")) }
    }
  }

  /// Only the same picker, selection and site may commit an asynchronous page reply.
  func editElement(_ op: String, delta: Int = 0, rule: String = "") {
    guard let view = activeView, picking == .hide else { return }
    let host = hostOf(url: activeUrl)
    let revision = pickerRevision
    let selector = picked?.selector ?? ""
    let labels = [strings.t("picker.move"), strings.t("picker.resize")]
    Task { [weak self] in
      let result = try? await view.runScript(.editElements, args: [
        "op": op, "selector": selector, "delta": delta, "rule": rule, "labels": labels,
      ])
      guard let self, pickerRevision == revision, activeView === view, hostOf(url: activeUrl) == host else { return }
      switch op {
      case "preview":
        previewPaused = result != "true"
        previewRule = rule
      case "clear":
        pickerRevision += 1
        picked = nil
        editingLayout = false
        previewRule = nil
      case "hide", "save":
        guard let result, let next = saveElementRule(rules: activeHidden, host: host, json: result, layout: op == "save") else {
          showNotice(strings.t("picker.paused"))
          return
        }
        setHidden(next)
        if activeTab?.private == false {
          app.telemetry.browserAction(action: op == "save" ? .elementLayout : .elementHidden, nowMs: AppModel.now())
        }
      case "begin":
        editingLayout = result == "true"
        if !editingLayout { showNotice(strings.t("picker.paused")) }
      default: break
      }
    }
  }

  func previewNextRule() {
    let rules = activeHidden
    guard !rules.isEmpty else { return }
    let index = previewRule.flatMap { rules.firstIndex(of: $0) } ?? -1
    editElement("preview", rule: rules[(index + 1) % rules.count])
  }

  func restoreRule() {
    guard let previewRule, activeHidden.contains(previewRule) else { return }
    setHidden(activeHidden.filter { $0 != previewRule })
  }

  func hidePicked() { editElement("hide") }

  func undoHide() {
    if let previous = elementUndo.popLast() { setHidden(previous, remember: false) }
    else { setHidden(Array(activeHidden.dropLast()), remember: false) }
  }

  func showHidden() { setHidden([]) }

  /// Reads what the picked element is, for the inspect sheet.
  func inspectPicked() {
    guard let view = activeView else { return }
    Task { [weak self] in
      guard let text = try? await view.runScript(.inspect), let element = parseInspectedElement(json: text) else { return }
      self?.inspected = element
      self?.panel = .inspect
    }
  }

  func copyInspected() {
    guard let inspected else { return }
    UIPasteboard.general.string = inspected.agent
    showNotice(strings.t("notice.copiedForAgent"))
  }

  // MARK: Reader

  /// Reader on the page showing, with its settings sheet; when Reader already reads it, only the sheet opens.
  func openReader() {
    let tabId = app.activeTabId
    if readerTab == tabId {
      panel = .reader
      return
    }
    guard let view = activeView else { return }
    Task { [weak self] in
      guard let self else { return }
      if await self.startReader(view) {
        self.readerTab = tabId
        self.panel = .reader
      } else {
        if self.panel == .page { self.panel = nil }
        self.showNotice(self.strings.t("notice.noArticle"))
      }
    }
  }

  /// A site that keeps Reader on: as each page there finishes loading, Reader opens by itself, once per address.
  private func openReaderBySite(_ tabId: String, url: String) {
    guard readerTab != tabId, autoReaderUrl != url, !url.isEmpty, app.store.siteSetting(url: url).reader,
      !(locked && activeTab?.private == true), let view = views[tabId]
    else { return }
    autoReaderUrl = url
    Task { [weak self] in
      if await self?.startReader(view) == true, self?.app.activeTabId == tabId { self?.readerTab = tabId }
    }
  }

  /// Runs Reader's open script with the chosen look; false when the page has no article.
  private func startReader(_ view: EngineView) async -> Bool {
    if activeView === view { stopTranslation(app.activeTabId) }
    struct Opened: Decodable { let ok: Bool }
    let text = try? await view.runScript(.openReader, args: ["variables": readerVariables(settings: app.preferences.reader)])
    return text.flatMap { try? JSONDecoder().decode(Opened.self, from: Data($0.utf8)) }?.ok ?? false
  }

  func exitReader() {
    stopTranslation(app.activeTabId)
    panel = nil
    readerTab = nil
    guard let view = activeView else { return }
    Task { _ = try? await view.runScript(.closeReader) }
  }

  /// Keeps Reader's new look and restyles the page Reader is showing.
  func changeReader(_ settings: ReaderSettings) {
    app.dispatch(.readerSettingsChange(settings: ReaderSettingsInput(theme: settings.theme, font: settings.font, size: Double(settings.size))))
    guard readerTab == app.activeTabId, let view = activeView else { return }
    Task { _ = try? await view.runScript(.updateReader, args: ["variables": readerVariables(settings: settings)]) }
  }

  func copyMarkdown() {
    guard let view = activeView else { return }
    Task { [weak self] in
      struct Result: Decodable { let markdown: String }
      guard let text = try? await view.runScript(.markdown),
        let result = try? JSONDecoder().decode(Result.self, from: Data(text.utf8))
      else { return }
      UIPasteboard.general.string = result.markdown
      self?.showNotice(self?.strings.t("notice.markdownCopied") ?? "")
    }
  }

  // MARK: This site's own settings

  /// What the page showing follows: its site's own setting, else every global choice.
  var siteSetting: SiteSetting { app.store.siteSetting(url: activeUrl) }

  /// The page's zoom in percent: its site's own, else Bay's.
  var pageZoom: Int { Int(siteSetting.textSize ?? app.preferences.textSize) }

  func setZoom(_ zoom: Int) {
    let global = Int(app.preferences.textSize)
    changeSiteSetting { $0.textSize = zoom == global ? nil : Double(zoom) }
  }

  func setDesktop(_ on: Bool) {
    changeSiteSetting { $0.desktopMode = on }
  }

  func changeSiteSetting(for pin: PinnedSite? = nil, _ change: (inout SiteSettingInput) -> Void) {
    let url = pin?.url ?? activeUrl
    let host = siteHost(url: url)
    guard !host.isEmpty else { return }
    let setting = app.store.siteSetting(url: url)
    var input = SiteSettingInput(
      textSize: setting.textSize.map(Double.init), reader: setting.reader, desktopMode: setting.desktopMode, blockOff: setting.blockOff,
      swipe: setting.swipe, font: setting.font, fullscreen: setting.fullscreen, forceDark: setting.forceDark, miniPlayer: setting.miniPlayer,
      hideUnread: setting.hideUnread)
    change(&input)
    app.dispatch(.siteSettings(host: host, update: input))
    if pin == nil { preferencesChanged() }
  }

  /// A changed preference or site setting reaches the open pages at once.
  func preferencesChanged() {
    for (id, view) in views {
      let url = navigation[id]?.url ?? app.tabs.first { $0.id == id }?.url ?? ""
      configure(view, url: url)
      applyTweaks(id, url: url)
    }
    applyBlockingPauses()
  }

  /// The page view's settings for the page it shows: its site's desktop mode, swipe and dark look, and Bay's own choices.
  private func configure(_ view: EngineView, url: String) {
    let preferences = app.preferences
    let setting = app.store.siteSetting(url: url)
    view.desktopMode = setting.desktopMode
    // Forced dark asks the page for its own dark look first; the page script darkens a page that has none.
    view.overrideUserInterfaceStyle = setting.forceDark ? .dark : .unspecified
    view.swipeMode = setting.swipe ?? preferences.swipeToNavigate
    view.pullToRefreshEnabled = preferences.pullToRefresh
    view.appLinks = preferences.appLinks
  }

  /// Bay's page zoom (the site's own first), the AMP swap, the font and forced dark, on the page a tab shows.
  private func applyTweaks(_ tabId: String, url: String) {
    guard let view = views[tabId], isWebUrl(value: url) else { return }
    let setting = app.store.siteSetting(url: url)
    let zoom = setting.textSize ?? app.preferences.textSize
    let skipAmp = app.preferences.skipAmp && !(ampLeft[tabId]?.contains(url) ?? false)
    let face = siteFontFace(font: app.store.siteFont(url: url))
    let forceDark = setting.forceDark
    Task { [weak self] in
      let result = try? await view.runScript(.pageTweaks, args: ["textSize": zoom, "skipAmp": skipAmp])
      if result == "\"amp\"" { self?.ampLeft[tabId, default: []].insert(url) }
      let font = try? await view.runScript(.pageFont, args: ["family": face.family, "faces": SiteFonts.faces(face)])
      if font == "\"blocked\"" {
        self?.fontBlocked.insert(tabId)
      } else if font != nil {
        self?.fontBlocked.remove(tabId)
      }
      let dark = try? await view.runScript(.forceDark, args: ["on": forceDark])
      // Darkened or put back: the strip behind the status bar takes the page's new colour.
      if dark != "\"off\"" || self?.pageColors[tabId] != nil {
        await self?.readPageColors(tabId, view)
      }
    }
  }

  // MARK: Blocking on this page

  var blocking: PageBlocking {
    guard app.preferences.blockContent else { return .off }
    let host = hostOf(url: activeUrl)
    if pausedEntry(host) != nil { return .paused }
    if !host.isEmpty, host == restoredHost { return .restored }
    return .on
  }

  /// The paused host this site falls under: itself or a domain it's part of.
  private func pausedEntry(_ host: String) -> String? {
    guard !host.isEmpty else { return nil }
    return app.preferences.blockingPausedHosts.first { host == $0 || host.hasSuffix(".\($0)") }
  }

  func toggleBlocking() {
    let host = hostOf(url: activeUrl)
    guard !host.isEmpty else { return }
    if restoredHost == host {
      restoredHost = nil
    } else {
      let entry = pausedEntry(host)
      app.dispatch(.pauseBlocking(host: entry ?? host, paused: entry == nil))
    }
    applyBlockingPauses()
    // The change applies to new loads; reload so this page shows it.
    reload()
  }

  /// The page again without blocking, and the question whether that fixed it: yes keeps blocking off for the site;
  /// otherwise it comes back when the tab leaves.
  func restoreOriginal() {
    let host = hostOf(url: activeUrl)
    guard !host.isEmpty else { return }
    restoredHost = host
    applyBlockingPauses()
    reload()
    showToast(strings.t("toast.restoredBlocking"), actionLabel: strings.t("toast.keepBlockingOff")) { [weak self] in
      self?.app.dispatch(.pauseBlocking(host: host, paused: true))
      self?.restoredHost = nil
      self?.applyBlockingPauses()
    }
  }

  private func applyBlockingPauses() {
    Engine.setBlockingPausedHosts(app.preferences.blockingPausedHosts + (restoredHost.map { [$0] } ?? []))
  }

  // MARK: Find on page

  struct Outline: Decodable {
    struct Heading: Decodable {
      let depth: Int
      let label: String
    }
    let token: String
    let rows: [Heading]
  }

  func pageOutline() async -> Outline? {
    guard let view = activeView, let text = try? await view.runScript(.pageOutline),
      !Task.isCancelled, activeView === view,
      let outline = try? JSONDecoder().decode(Outline.self, from: Data(text.utf8)),
      (2...160).contains(outline.rows.count)
    else { return nil }
    return outline
  }

  func jumpToHeading(_ outline: Outline, index: Int) {
    guard let view = activeView else { return }
    if find != nil { endFind() }
    panel = nil
    Task { [weak self] in
      guard let self, activeView === view,
        (try? await view.runScript(.pageOutline, args: ["token": outline.token, "index": index])) == "true",
        activeView === view, activeTab?.private == false
      else { return }
      app.telemetry.browserAction(action: .outlineJump, nowMs: AppModel.now())
    }
  }

  func startFind() {
    find = FindState()
  }

  func findChanged(_ query: String) {
    guard var request = find else { return }
    request.query = query
    search(request, debounce: true)
  }

  func findOptions(matchCase: Bool, wholeWords: Bool) {
    guard var request = find else { return }
    request.matchCase = matchCase
    request.wholeWords = wholeWords
    request.reportedMatch = false
    search(request)
  }

  private struct Found: Decodable {
    let count: Int
    let index: Int
  }

  private func search(_ request: FindState, debounce: Bool = false) {
    findTimer?.cancel()
    var pending = request
    pending.count = nil
    pending.index = -1
    find = pending
    guard let view = activeView else { return }
    findTimer = Task { [weak self] in
      if debounce && !request.query.isEmpty { try? await Task.sleep(nanoseconds: 150_000_000) }
      guard !Task.isCancelled, let self, activeView === view else { return }
      if request.query.isEmpty {
        _ = try? await view.runScript(.findClear)
        return
      }
      let text = try? await view.runScript(.find, args: [
        "query": request.query, "matchCase": request.matchCase, "wholeWords": request.wholeWords,
      ])
      guard !Task.isCancelled, activeView === view else { return }
      let result = text.flatMap { try? JSONDecoder().decode(Found.self, from: Data($0.utf8)) }
      var next = request
      next.count = result?.count ?? 0
      next.index = result?.index ?? -1
      if next.index >= 0, !next.reportedMatch, activeTab?.private == false {
        let action: BrowserAction
        switch (next.matchCase, next.wholeWords) {
        case (true, true): action = .findBoth
        case (true, false): action = .findCase
        case (false, true): action = .findWord
        case (false, false): action = .findDefault
        }
        app.telemetry.browserAction(action: action, nowMs: AppModel.now())
        next.reportedMatch = true
      }
      find = next
    }
  }

  func findStep(_ step: Int) {
    guard let request = find, !request.query.isEmpty, let view = activeView else { return }
    guard let count = request.count else {
      search(request)
      return
    }
    guard count > 0 else { return }
    findTimer?.cancel()
    findTimer = Task { [weak self] in
      guard let text = try? await view.runScript(.findStep, args: ["step": step]),
        let found = try? JSONDecoder().decode(Found.self, from: Data(text.utf8)),
        !Task.isCancelled, let self, activeView === view
      else { return }
      find?.count = found.count
      find?.index = found.index
    }
  }

  func endFind() {
    guard find != nil else { return }
    find = nil
    findTimer?.cancel()
    if let view = activeView { Task { _ = try? await view.runScript(.findClear) } }
  }
}

#if BAY_LAB
/// Runs the same four thumbnail captures on matching, freshly seeded sessions.
/// The concurrent comparison is only available to the isolated lab product.
@MainActor
private final class CaptureProbe {
  let burst: Bool
  var running = 0
  var peak = 0
  var saved = 0
  var peakBytes: UInt64 = 0

  init(burst: Bool) { self.burst = burst }

  func begin() {
    running += 1
    peak = max(peak, running)
  }
}

extension BrowserModel {
  func measureRetirement(burst: Bool) async throws -> String {
    let ids = app.tabs.map(\.id)
    guard ids.count == 6, let visible = ids.last, app.activeTabId == visible else { return "incorrect seed" }
    keptAwake = Set(ids)
    // Mount each fixture in turn so both products start with six complete pages.
    for id in ids {
      app.dispatch(.activateTab(id: id, now: AppModel.now()))
      refreshMounted()
      for _ in 0..<200 {
        if let page = navigation[id], !page.isLoading, page.url.hasPrefix(ForegroundLab.origin) { break }
        try await Task.sleep(nanoseconds: 50_000_000)
      }
      guard navigation[id]?.isLoading == false else { return "page failed to load" }
    }
    try await Task.sleep(nanoseconds: 1_650_000_000)
    await lastCapture?.value
    let probe = CaptureProbe(burst: burst)
    captureProbe = probe
    defer { captureProbe = nil }
    let start = try FrameClock.residentBytes()
    probe.peakBytes = start
    let sampler = Task {
      while !Task.isCancelled {
        probe.peakBytes = max(probe.peakBytes, try FrameClock.residentBytes())
        try await Task.sleep(nanoseconds: 3_000_000)
      }
    }
    defer { sampler.cancel() }
    pressure = .warning
    if burst {
      // Simulate the previous burst with the same capture, save and tear-down work.
      let victims = ids.prefix(4)
      let tasks = victims.compactMap { captureTask($0) }
      for task in tasks { await task.value }
      for id in victims {
        guard let view = views[id] else { return "missing victim" }
        release(id, view)
        mounted.removeAll { $0 == id }
      }
    }
    keptAwake = []
    refreshMounted()
    while let next = retirement { await next.value }
    probe.peakBytes = max(probe.peakBytes, try FrameClock.residentBytes())
    let survivors = mounted.count
    pressure = .critical
    refreshMounted()
    while let next = retirement { await next.value }
    guard survivors == 2, mounted == [visible], probe.saved == 4, probe.peak == (burst ? 4 : 1) else {
      return "failed survivors=\(survivors) final=\(mounted.count) saved=\(probe.saved) overlap=\(probe.peak)"
    }
    return "ok captures=\(probe.saved) overlap=\(probe.peak) startRSS=\(start) peakRSS=\(probe.peakBytes) delta=\(probe.peakBytes - start)"
  }
}
#endif
