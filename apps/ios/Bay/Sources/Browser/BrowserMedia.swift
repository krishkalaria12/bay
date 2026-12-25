import BayCore
import BayEngine
import UIKit

/// Media playing in tabs: the mini player, the system's controls and what pages report.
extension BrowserModel {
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

  func latestMedia(where include: (BrowserTab) -> Bool) -> (tab: BrowserTab, media: TabMedia)? {
    let tabs = app.allTabs
    return media.compactMap { id, state -> (BrowserTab, TabMedia)? in
      guard let tab = tabs.first(where: { $0.id == id }), include(tab) else { return nil }
      return (tab, state)
    }
    .max { a, b in a.1.report.playing == b.1.report.playing ? a.1.at < b.1.at : !a.1.report.playing }
  }

  /// The lock screen and Control Center show the latest media outside private tabs.
  func updateMediaSession() {
    if let session = latestMedia(where: { !$0.private }) {
      let title = session.media.report.title.isEmpty ? session.tab.title : session.media.report.title
      Engine.setMediaSession(title: title, site: hostOf(url: session.tab.url), playing: session.media.report.playing)
    } else {
      Engine.setMediaSession(title: nil, site: "", playing: false)
    }
  }

  func mediaControl(_ control: MediaControl) {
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
  func command(_ tabId: String, _ script: PageScript, args: [String: Any]? = nil) {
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

  func mediaReported(_ tabId: String, _ report: MediaReport) {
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
      if !tab.url.isEmpty { tabSwipe.cover(tab) }
      return
    }
    zoom = (tab, frame)
  }

  func zoomFinished() {
    guard let zoom else { return }
    self.zoom = nil
    activate(zoom.tab.id)
    if !zoom.tab.url.isEmpty { tabSwipe.cover(zoom.tab) }
  }
}
