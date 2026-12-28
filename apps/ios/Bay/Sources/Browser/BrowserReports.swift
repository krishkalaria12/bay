import BayCore
import BayEngine
import Foundation

/// What each page reports: where it is, how far it has loaded, its colours and its messages.
extension BrowserModel {
  func receive(_ tabId: String, _ event: EngineEvent) {
    switch event {
    case .activityChanged:
      scheduleRefresh()
    case .renderer(let status):
      failures[tabId] = nil
      switch status {
      case .recovering:
        stopTranslation(tabId)
        recovering.insert(tabId)
      case .recovered:
        recovering.remove(tabId)
        recordLifecycle(.rendererRecovered, tabId)
        capture(tabId)
      case .stopped:
        stopTranslation(tabId)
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
      stopTranslation(tabId)
      failed.insert(tabId)
      scheduleRefresh()
      // The web view is on no page by now, so the tab says what was being opened.
      let url = error.url.isEmpty ? (app.allTabs.first { $0.id == tabId }?.url ?? "") : error.url
      failures[tabId] = (tabId, url, error.message, networkSignIn(url: url, code: error.code, captive: false), Date())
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
  func readPageColors(_ tabId: String, _ view: EngineView) async {
    if let drawn = await view.edgeColors() {
      pageColors[tabId] = drawn.top
      return
    }
    pageColors[tabId] = (try? await view.runScript(.pageColor, args: nil))
      .flatMap { try? JSONDecoder().decode([Double]?.self, from: Data($0.utf8)) } ?? nil
  }

  /// Reads a page's edge colours now and again a moment later, once a page that fetches what it shows has drawn it.
  func refreshPageColors(_ tabId: String, _ view: EngineView) {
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

  func navigated(_ tabId: String, _ state: NavigationState) {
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
    if started || moved { stopTranslation(tabId) }
    if started {
      if tabId == app.activeTabId { bar.show() }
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
    if finished || movedWithin { considerTranslation(tabId, url: state.url) }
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
      app.dispatch(.pageTitle(spaceId: tab.spaceId, url: state.url, title: state.title))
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
