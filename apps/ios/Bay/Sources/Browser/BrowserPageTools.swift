import BayCore
import BayEngine
import UIKit
import WebKit

/// What the page menu does to a page: hiding and inspecting elements, and Reader.
extension BrowserModel {
  var activeView: EngineView? { views[app.activeTabId] }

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
        self.app.store.clearIconChecks()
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
      unpin(pin)
    } else if !app.folders.isEmpty {
      showPinMenu(tab)
    } else {
      editTabs(.pinTabs(ids: [tab.id], pinIds: [UUID().uuidString], kind: .essential, folderId: nil, beside: nil, after: false), strings.t("toast.pinned"))
    }
  }

  func toggleBookmark() {
    guard let tab = activeTab, !tab.url.isEmpty else { return }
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
    let page = translations[app.activeTabId]
    if let page, page.status == .running {
      if page.automatic && page.reported { page.record(self, "reverted") }
      stopTranslation(app.activeTabId)
    } else {
      translate(to: page?.target ?? strings.locale)
    }
  }

  func translate(to locale: String) {
    guard let view = activeView else { return }
    let tab = app.activeTabId
    stopTranslation(tab)
    translations[tab] = PageTranslation(view: view, tab: tab, url: activeUrl, target: locale)
    panel = .translation
  }

  func stopTranslation(_ tab: String) {
    guard let page = translations.removeValue(forKey: tab) else { return }
    page.restore()
    if tab == app.activeTabId && panel == .translation { panel = nil }
  }

  /// The elements hidden on a tab's site: its own list in a private tab, else the site's saved one.
  func hiddenSelectors(_ tab: BrowserTab, url: String? = nil) -> [String] {
    let address = url ?? tab.url
    if tab.private { return privateRules[tab.id]?[hostOf(url: address)] ?? [] }
    return app.store.hiddenSelectors(url: address)
  }

  /// Everything a page hides: its site's hidden elements, and on YouTube what Settings > YouTube cleans up.
  struct PageRules {
    let host: String
    let rules: [String]
    let selectors: [String]
    var isEmpty: Bool { rules.isEmpty && selectors.isEmpty }
  }

  func pageHidden(_ tab: BrowserTab, url: String) -> PageRules {
    PageRules(host: hostOf(url: url), rules: hiddenSelectors(tab, url: url), selectors: youtubeSelectors(cleanup: app.preferences.youtube, url: url))
  }

  /// A change to Settings > YouTube reaches the YouTube pages already open.
  func applyHiddenToOpenPages() {
    for (tabId, view) in views {
      guard let tab = app.allTabs.first(where: { $0.id == tabId }) else { continue }
      let reported = navigation[tabId]?.url ?? ""
      hide(pageHidden(tab, url: reported.isEmpty ? tab.url : reported), in: view)
    }
  }

  /// The elements hidden on the page showing.
  var activeHidden: [String] { activeTab.map { hiddenSelectors($0, url: activeUrl) } ?? [] }

  func hide(_ page: PageRules, in view: EngineView) {
    Task { _ = try? await view.runScript(.hideElements, args: ["host": page.host, "rules": page.rules, "selectors": page.selectors]) }
  }

  /// Keeps the site's hidden elements and applies them to the page showing at once.
  func setHidden(_ selectors: [String], remember: Bool = true) {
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
  func pickerGone() {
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
  func editElement(_ op: ElementEdit) {
    guard let view = activeView, picking == .hide else { return }
    let host = hostOf(url: activeUrl)
    let revision = pickerRevision
    let selector = picked?.selector ?? ""
    let labels = [strings.t("picker.move"), strings.t("picker.resize")]
    Task { [weak self] in
      let result = try? await view.editElement(op, selector: selector, labels: labels)
      guard let self, pickerRevision == revision, activeView === view, hostOf(url: activeUrl) == host else { return }
      switch op {
      case let .preview(rule):
        previewPaused = result != .accepted
        previewRule = rule
      case .clear:
        guard result == .accepted else { return }
        pickerRevision += 1
        picked = nil
        editingLayout = false
        previewRule = nil
      case .hide, .save:
        guard let result = result?.ruleJSON, let next = saveElementRule(rules: activeHidden, host: host, json: result, layout: op == .save) else {
          showNotice(strings.t("picker.paused"))
          return
        }
        setHidden(next)
        if activeTab?.private == false {
          app.telemetry.browserAction(action: op == .save ? .elementLayout : .elementHidden, nowMs: AppModel.now())
        }
      case .begin:
        editingLayout = result == .accepted
        if !editingLayout { showNotice(strings.t("picker.paused")) }
      case .step: break
      }
    }
  }

  func previewNextRule() {
    let rules = activeHidden
    guard !rules.isEmpty else { return }
    let index = previewRule.flatMap { rules.firstIndex(of: $0) } ?? -1
    editElement(.preview(rules[(index + 1) % rules.count]))
  }

  func restoreRule() {
    guard let previewRule, activeHidden.contains(previewRule) else { return }
    setHidden(activeHidden.filter { $0 != previewRule })
  }

  func hidePicked() { editElement(.hide) }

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
  func openReaderBySite(_ tabId: String, url: String) {
    guard readerTab != tabId, autoReaderUrl[tabId] != url, !url.isEmpty, app.store.siteSetting(url: url).reader,
      !(locked && activeTab?.private == true), let view = views[tabId]
    else { return }
    autoReaderUrl[tabId] = url
    Task { [weak self] in
      if await self?.startReader(view) == true, self?.app.activeTabId == tabId { self?.readerTab = tabId }
    }
  }

  /// Runs Reader's open script with the chosen look; false when the page has no article.
  func startReader(_ view: EngineView) async -> Bool {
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
}
