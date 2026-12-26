import BayCore
import Foundation

extension AppModel {
  func syncedTabMatches(query: String) -> [SyncedTabMatch] {
    guard syncView.types.tabs, !syncView.devices.isEmpty,
      !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return [] }
    return sync.tabMatches(space: activeSpaceId, query: query, nowMs: Self.now())
  }
}

extension SyncedTabMatch {
  /// Its devices, how long ago it was read there, and its address.
  var `where`: String {
    [sources.map(\.name).joined(separator: ", "), sources.first?.age, displayUrl(url: url)].compactMap { $0 }.joined(separator: " · ")
  }
}

extension SyncedTabSource {
  var age: String {
    let formatter = RelativeDateTimeFormatter()
    formatter.unitsStyle = .abbreviated
    return formatter.localizedString(for: Date(timeIntervalSince1970: Double(activeMs) / 1000), relativeTo: Date())
  }
}
