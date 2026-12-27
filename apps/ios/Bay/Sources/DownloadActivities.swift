import ActivityKit
import BayCore
import Combine
import UIKit

/// Give short transfers time to finish without flashing an activity. A stale date stops
/// presenting the last tick as current if iOS suspends Bay. No timers claim background time.
struct DownloadPace {
  static let delay: Int64 = 3_000
  static let interval: Int64 = 5_000

  static func eligible(_ item: DownloadItem, now: Int64) -> Bool {
    !item.private && item.state == .downloading && (item.total >= 10_000_000 || now - item.startedAt >= delay)
  }

  enum Start { case wait, request, unavailable }

  static func start(active: Bool, authorized: Bool) -> Start {
    guard active else { return .wait }
    return authorized ? .request : .unavailable
  }

  @available(iOS 16.2, *)
  static func terminal(_ item: DownloadItem?) -> DownloadAttributes.ContentState {
    .init(phase: item?.state == .finished ? .completed : .interrupted, received: item?.received ?? 0, total: item?.total ?? 0)
  }

  static func due(last: Int64?, now: Int64) -> Bool {
    guard let last else { return true }
    return now < last || now - last >= interval
  }
}

@MainActor
final class DownloadActivities {
  private weak var browser: BrowserModel?
  private var observation: AnyCancellable?
  private var pending: Task<Void, Never>?
  private var lastUpdate: [String: Int64] = [:]
  private var declined: Set<String> = []
  private var ending: Set<String> = []

  init(browser: BrowserModel) {
    self.browser = browser
    observation = browser.app.$downloads.map { $0.filter { !$0.private } }.removeDuplicates().sink { [weak self] items in
      self?.follow(items)
    }
  }

  func refresh() {
    if let browser { follow(browser.app.downloads.filter { !$0.private }) }
  }

  private func record(_ result: String) {
    guard let browser, !browser.protectingPrivateInput else { return }
    browser.app.telemetry.featureOutcome("download_activity_result", result)
  }

  private func follow(_ publicItems: [DownloadItem]) {
    guard let browser else { return }
    let now = AppModel.now()
    let running = publicItems.filter { $0.state == .downloading }
    declined.formIntersection(running.map(\.id))
    pending?.cancel()
    if let start = running.filter({ !DownloadPace.eligible($0, now: now) }).map(\.startedAt).min() {
      let milliseconds = min(DownloadPace.delay, DownloadPace.delay - (now - start))
      pending = Task { [weak self] in
        try? await Task.sleep(nanoseconds: UInt64(milliseconds) * 1_000_000)
        if !Task.isCancelled { self?.refresh() }
      }
    }
    let candidates = running.filter { DownloadPace.eligible($0, now: now) && !declined.contains($0.id) }
    guard #available(iOS 16.2, *) else {
      for item in candidates { unavailable(item.id) }
      return
    }
    // A relaunch marks unfinished WKDownloads failed in the store. Close orphaned,
    // cancelled and removed transfers too, even if the toast never observed them.
    let activities = Activity<DownloadAttributes>.activities
    ending.formIntersection(activities.map(\.id))
    for activity in activities where !ending.contains(activity.id) {
      let item = publicItems.first { $0.id == activity.attributes.id }
      guard let item, item.state == .downloading else {
        ending.insert(activity.id)
        lastUpdate[activity.attributes.id] = nil
        let state = DownloadPace.terminal(item)
        let immediate = item == nil || item?.state == .cancelled
        Task { [id = activity.id] in await Self.publish(id, state: state, immediate: immediate) }
        record(state.phase == .completed ? "completed" : "interrupted")
        continue
      }
      guard DownloadPace.due(last: lastUpdate[item.id], now: now) else { continue }
      let content = Self.content(item)
      lastUpdate[item.id] = now
      // Other downloads and foreground changes do not make this transfer any fresher.
      guard activity.content.state != content.state else { continue }
      Task { [id = activity.id] in await Self.publish(id, state: content.state) }
    }
    // Don't recreate an activity the user swiped away.
    lastUpdate = lastUpdate.filter { id, _ in running.contains { $0.id == id } }
    for item in candidates where lastUpdate[item.id] == nil {
      switch DownloadPace.start(active: !browser.protectingPrivateInput && UIApplication.shared.applicationState == .active,
                                authorized: ActivityAuthorizationInfo().areActivitiesEnabled) {
      case .wait: continue
      case .unavailable:
        unavailable(item.id)
        continue
      case .request: break
      }
      let strings = browser.strings
      let attributes = DownloadAttributes(
        id: item.id, downloading: strings.t("downloads.activity.running"),
        completed: strings.t("downloads.activity.done"), interrupted: strings.t("downloads.activity.interrupted"),
        stale: strings.t("downloads.activity.stale"))
      do {
        _ = try Activity.request(attributes: attributes, content: Self.content(item), pushType: nil)
        lastUpdate[item.id] = now
      } catch {
        unavailable(item.id)
      }
    }
  }

  // Keep ActivityKit's non-Sendable handle on the executor that performs the update.
  @available(iOS 16.2, *)
  private nonisolated static func publish(
    _ id: String, state: DownloadAttributes.ContentState, immediate: Bool = false
  ) async {
    guard let activity = Activity<DownloadAttributes>.activities.first(where: { $0.id == id }) else { return }
    if state.phase == .active {
      await activity.update(ActivityContent(state: state, staleDate: Date().addingTimeInterval(60)))
    } else {
      await activity.end(ActivityContent(state: state, staleDate: nil),
                         dismissalPolicy: immediate ? .immediate : .after(Date().addingTimeInterval(15)))
    }
  }

  @available(iOS 16.2, *)
  private static func content(_ item: DownloadItem) -> ActivityContent<DownloadAttributes.ContentState> {
    ActivityContent(
      state: .init(phase: .active, received: item.received, total: item.total),
      staleDate: Date().addingTimeInterval(60))
  }

  private func unavailable(_ id: String) {
    if declined.insert(id).inserted { record("unavailable") }
  }
}
