import BayCore
import BayDesign
import SwiftUI

extension AppModel {
  func syncedTabMatches(query: String) -> [SyncedTabMatch] {
    guard syncView.types.tabs, !syncView.devices.isEmpty,
      !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return [] }
    return sync.tabMatches(space: activeSpaceId, query: query, nowMs: Self.now())
  }
}

/// Use a local icon. Merely searching the cache must not contact a site visited on another device.
struct SyncedTabResults: View {
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  let matches: [SyncedTabMatch]
  @State private var expanded: String?

  var body: some View {
    BayText(strings.t("search.otherDevices"), variant: .footnote, tone: .muted)
      .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, Space.md).padding(.top, Space.sm)
    ForEach(Array(matches.enumerated()), id: \.element.url) { index, match in
      if let first = match.sources.first {
        let choices = match.sources.count > 1 || first.percent > 0
        let devices = match.sources.map(\.name).joined(separator: ", ")
        ActionRow(match.title, testID: "synced-tab-\(index)", icon: .sync,
                  detail: "\(devices) · \(age(first)) · \(displayUrl(url: match.url))", chevron: choices) {
          if choices {
            expanded = expanded == match.url ? nil : match.url
          } else {
            browser.openSyncedTab(match, source: first)
          }
        }
        if choices && expanded == match.url {
          ForEach(Array(match.sources.enumerated()), id: \.element.deviceId) { offset, source in
            let id = "synced-tab-\(index)-\(offset)"
            ActionRow(strings.t("search.openSynced", ["device": source.name]), testID: id,
                      icon: .link, detail: age(source)) {
              browser.openSyncedTab(match, source: source)
            }
            if source.percent > 0 {
              ActionRow(strings.t("search.resumeSynced", ["percent": String(source.percent)]),
                        testID: "\(id)-resume", icon: .reader, detail: source.name) {
                browser.openSyncedTab(match, source: source, resume: true)
              }
            }
          }
        }
      }
    }
  }

  private func age(_ source: SyncedTabSource) -> String {
    let formatter = RelativeDateTimeFormatter()
    formatter.unitsStyle = .abbreviated
    return formatter.localizedString(for: Date(timeIntervalSince1970: Double(source.activeMs) / 1000), relativeTo: Date())
  }
}
