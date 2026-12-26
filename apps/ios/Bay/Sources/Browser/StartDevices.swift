import BayCore

extension BrowserModel {
  /// Opens a page from another device where it was read to there.
  func openDevicePage(_ url: String, from device: DevicePages) {
    let match = app.syncedTabMatches(query: url).first { $0.url == url }
    guard let match, let source = match.sources.first(where: { $0.deviceId == device.deviceId }) else { return open(.url(url), privately: false) }
    openSyncedTab(match, source: source, resume: true)
  }
}
