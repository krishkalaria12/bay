import BayCore
import Foundation

extension AppModel {
  var spaceSyncView: SyncView {
    if showingPrivate || leavingSync {
      var view = syncView
      view.remoteTabs = []
      return view
    }
    return activeSpaceId == "personal" ? syncView : sync.viewForSpace(space: activeSpaceId)
  }

  func syncedTabMatches(query: String) -> [SyncedTabMatch] {
    guard !leavingSync, syncView.types.tabs, !syncView.devices.isEmpty,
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
  var age: String { snapshotAge(seenMs) }
}

func snapshotAge(_ seenMs: Int64) -> String {
  let formatter = RelativeDateTimeFormatter()
  formatter.unitsStyle = .abbreviated
  return formatter.localizedString(for: Date(timeIntervalSince1970: Double(seenMs) / 1000), relativeTo: Date())
}
