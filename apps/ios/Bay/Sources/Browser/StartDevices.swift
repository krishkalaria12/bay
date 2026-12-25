import BayCore

/// The last pages open on another device, for the start page.
struct DevicePages: Equatable {
  let deviceId: String
  let name: String
  let pages: [RemoteTab]
}

extension BrowserModel {
  /// The last few pages open on each of the owner's other devices, the device used last first. None while Sync is off,
  /// and none a day old: those are no longer where anyone stopped.
  func devicePages(limit: Int) -> [DevicePages] {
    guard app.syncView.status != .off else { return [] }
    let since = AppModel.now() - 24 * 60 * 60 * 1000
    return app.syncView.remoteTabs.sorted { $0.lastSeenMs > $1.lastSeenMs }.compactMap { device in
      let pages = device.tabs.filter { ($0.activeMs > 0 ? $0.activeMs : device.lastSeenMs) >= since && isWebUrl(value: $0.url) }
        .sorted { $0.activeMs > $1.activeMs }
      return pages.isEmpty ? nil : DevicePages(deviceId: device.deviceId, name: device.name, pages: Array(pages.prefix(limit)))
    }
  }

  /// Opens a page from another device where it was read to there.
  func openDevicePage(_ url: String, from device: DevicePages) {
    let match = app.syncedTabMatches(query: url).first { $0.url == url }
    guard let match, let source = match.sources.first(where: { $0.deviceId == device.deviceId }) else { return open(.url(url), privately: false) }
    openSyncedTab(match, source: source, resume: true)
  }
}
