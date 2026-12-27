import BayCore
import UIKit
import WidgetKit

extension AppModel {
  func publishWidgetTabs(_ strings: Strings, afterUnlock: Bool = false) {
    guard UIApplication.shared.isProtectedDataAvailable, let file = TabSnapshot.file else { return }
    let current = leavingSync ? nil : sync.widgetGroups(nowMs: Self.now())
    let groups = current?.compactMap { group -> TabSnapshot.Group? in
      guard let space = spaces.first(where: { $0.id == group.spaceId }) else { return nil }
      return .init(
        id: group.key, label: "\(group.device) · \(spaceName(space, strings))",
        seen: Date(timeIntervalSince1970: Double(group.seenMs) / 1000),
        rows: group.rows.map { row in
          .init(id: row.key, title: row.title, detail: row.percent > 0
            ? strings.t("reading.percent", ["percent": "\(row.percent)"]) : strings.t("widget.recent"))
        })
    }
    let snapshot = TabSnapshot(
      groups: groups, off: strings.t("widget.enable"), empty: strings.t("widget.empty"),
      unavailable: strings.t("widget.unavailable"))
    guard snapshot != TabSnapshot.read() else {
      // A timeline requested while the file was protected only has a generic shortcut.
      if afterUnlock { WidgetCenter.shared.reloadTimelines(ofKind: TabSnapshot.kind) }
      return
    }
    do {
      try JSONEncoder().encode(snapshot).write(to: file, options: [.atomic, .completeFileProtection])
      var location = file
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try location.setResourceValues(values)
    } catch {
      // An obsolete snapshot is worse than an unavailable widget.
      try? FileManager.default.removeItem(at: file)
    }
    WidgetCenter.shared.reloadTimelines(ofKind: TabSnapshot.kind)
  }

  func clearWidgetTabs() {
    if let file = TabSnapshot.file { try? FileManager.default.removeItem(at: file) }
    WidgetCenter.shared.reloadTimelines(ofKind: TabSnapshot.kind)
  }
}

extension BrowserModel {
  func handleWidget(_ value: String, settings: SettingsModel) -> Bool {
    let prefix = "bay://synced/"
    guard value == "bay://downloads" || value.hasPrefix(prefix) else { return false }
    guard !protectingPrivateInput else { return true }
    guard UIApplication.shared.isProtectedDataAvailable else {
      if value != "bay://downloads" { app.telemetry.featureOutcome("widget_open_result", "locked") }
      return true
    }
    settings.close()
    overlay = .none
    drawerOpen = false
    panel = nil
    link = nil
    if value == "bay://downloads" {
      library.rest()
      openDrawer(.downloads)
      return true
    }
    let key = String(value.dropFirst(prefix.count))
    if key == "refresh" { app.syncNow() }
    if !app.leavingSync, key.utf8.count == 64, let target = app.sync.resolveWidgetTab(key: key, nowMs: AppModel.now()),
       let source = target.tab.sources.first {
      switchSpace(target.spaceId)
      if app.activeSpaceId == target.spaceId,
         let current = openSyncedTab(target.tab, source: source, resume: true) {
        app.telemetry.featureOutcome("widget_open_result", current.percent > 0 ? "resumed" : "opened")
        return true
      }
    }
    if key == "locked" {
      app.telemetry.featureOutcome("widget_open_result", "locked")
    } else if !["refresh", "enable", "devices"].contains(key) {
      app.telemetry.featureOutcome("widget_open_result", "stale")
    }
    settings.open(at: [.sync])
    return true
  }
}
