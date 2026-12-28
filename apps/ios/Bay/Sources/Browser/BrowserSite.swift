import BayCore
import BayEngine
import UIKit

/// A site's own settings and whether Bay blocks ads on it.
extension BrowserModel {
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
      let url = shownAddress(id)
      configure(view, url: url)
      applyTweaks(id, url: url)
    }
    applyBlockingPauses()
  }

  private func shownAddress(_ id: String) -> String { navigation[id]?.url ?? app.allTabs.first { $0.id == id }?.url ?? "" }

  /// The page view's settings for the page it shows: its site's desktop mode, swipe and dark look, and Bay's own choices.
  func configure(_ view: EngineView, url: String) {
    let preferences = app.preferences
    let setting = app.store.siteSetting(url: url)
    view.desktopMode = setting.desktopMode
    view.overrideUserInterfaceStyle = pageStyle(url, inPrivate: inPrivate)
    view.swipeMode = setting.swipe ?? preferences.swipeToNavigate
    view.pullToRefreshEnabled = preferences.pullToRefresh
    view.appLinks = preferences.appLinks
  }

  /// Private's window is dark, which is no page's business: its own keep the look the others have, and the others the
  /// look their pictures show.
  func dressPages(inPrivate: Bool) {
    for (id, view) in views { view.overrideUserInterfaceStyle = pageStyle(shownAddress(id), inPrivate: inPrivate) }
  }

  private func pageStyle(_ url: String, inPrivate: Bool) -> UIUserInterfaceStyle {
    // Forced dark asks the page for its own dark look first; the page script darkens a page that has none.
    if app.store.siteSetting(url: url).forceDark { return .dark }
    guard inPrivate else { return .unspecified }
    let chosen = app.preferences.theme.interfaceStyle
    guard chosen == .unspecified else { return chosen }
    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
    return scene?.traitCollection.userInterfaceStyle ?? .unspecified
  }

  /// Bay's page zoom (the site's own first), the AMP swap, the font and forced dark, on the page a tab shows.
  func applyTweaks(_ tabId: String, url: String) {
    guard let view = views[tabId], isWebUrl(value: url) else { return }
    let setting = app.store.siteSetting(url: url)
    let zoom = setting.textSize ?? app.preferences.textSize
    let skipAmp = app.preferences.skipAmp && !(ampLeft[tabId]?.contains(url) ?? false)
    let face = siteFontFace(font: app.store.siteFont(url: url))
    let forceDark = setting.forceDark
    Task { [weak self] in
      let result = try? await view.runScript(.pageTweaks, args: ["textSize": zoom, "skipAmp": skipAmp])
      guard self?.views[tabId] === view else { return }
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

  var blocking: PageBlocking {
    guard app.preferences.blockContent else { return .off }
    let host = hostOf(url: activeUrl)
    if pausedEntry(host) != nil { return .paused }
    if !host.isEmpty, host == restoredHost { return .restored }
    return .on
  }

  /// The paused host this site falls under: itself or a domain it's part of.
  func pausedEntry(_ host: String) -> String? {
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

  func applyBlockingPauses() {
    Engine.setBlockingPausedHosts(app.preferences.blockingPausedHosts + (restoredHost.map { [$0] } ?? []))
  }
}
