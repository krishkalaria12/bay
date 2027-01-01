import BayCore
import BayEngine
import Foundation
import WebKit

/// Which pages stay loaded: making, waking, retiring and closing their engine views.
extension BrowserModel {
  /// The page view for a tab, made the first time it is shown and kept while it stays loaded.
  func view(for tab: BrowserTab) -> EngineView {
    if let view = views[tab.id] { return view }
    let view = EngineView(isPrivate: tab.private, profile: tab.spaceId)
    if tab.private {
      if let history = privateHistory.removeValue(forKey: tab.id), history.profile == tab.spaceId {
        view.restorePrivateHistory(history.state)
      }
    } else { view.stateKey = tab.id }
    attach(view, to: tab)
    view.loadInitial(tab.url.isEmpty ? nil : tab.url)
    return view
  }

  func attach(_ view: EngineView, to tab: BrowserTab) {
    let id = tab.id
    view.onEvent = { [weak self] event in
      // EngineView reports on the main thread.
      MainActor.assumeIsolated { self?.receive(id, event) }
    }
    view.onScroll = { [weak self] step in
      MainActor.assumeIsolated { self?.pageScrolled(id, step) }
    }
    views[tab.id] = view
    configure(view, url: tab.url)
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

  func activity(_ tab: BrowserTab, admitted: Bool) -> PageActivity {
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
  func scheduleRefresh() {
    guard !refreshPending else { return }
    refreshPending = true
    DispatchQueue.main.async { [weak self] in
      self?.refreshPending = false
      self?.refreshMounted()
    }
  }

  func retire(_ id: String, _ view: EngineView, snapshot: Bool) {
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

  func release(_ id: String, _ view: EngineView) {
    view.onEvent = nil
    view.saveState()
    view.stateKey = nil
    view.stop()
    view.removeFromSuperview()
    forgetReports(id)
    views[id] = nil
  }

  func forgetReports(_ id: String) {
    stopTranslation(id)
    if selection?.tabId == id { selection = nil }
    navigation[id] = nil
    failures[id] = nil
    failed.remove(id)
    timing[id] = nil
    autoReaderUrl[id] = nil
    colorReads.removeValue(forKey: id)?.cancel()
    if recovering.contains(id) { recovering.remove(id) }
    if rendererStopped.contains(id) { rendererStopped.remove(id) }
    dropRequests(id)
    if media[id] != nil {
      media[id] = nil
      updateMediaSession()
    }
  }

  func recordLifecycle(_ action: BrowserAction, _ id: String) {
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
      view.stateKey = nil
      view.stop()
      view.removeFromSuperview()
    }
    translations.removeAll()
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
}

#if BAY_LAB
/// Runs the same four thumbnail captures on matching, freshly seeded sessions.
/// The concurrent comparison is only available to the isolated lab product.
@MainActor
final class CaptureProbe {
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
