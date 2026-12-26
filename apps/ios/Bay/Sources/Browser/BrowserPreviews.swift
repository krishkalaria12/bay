import BayCore
import BayDesign
import BayEngine
import UIKit

/// A held link: its menu, its live preview, and previews set aside.
extension BrowserModel {
  /// The tab button keeps the live page for this parent. Close and swipe down still discard it.
  func showTabsFromPreview() {
    guard panel == .link, preview != nil else { return }
    overlay = .tabs
    parkPreview()
  }

  func parkPreview() {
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

  func showLinkMenu(_ press: LinkPress) {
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
}
