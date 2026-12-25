import BayCore
import BayEngine
import UIKit

/// Downloads: the check before one starts, the message above the bar, and opening what came.
extension BrowserModel {
  func checkDownload(_ address: String, profile: String, isPrivate: Bool, decide: @escaping (Bool) -> Void) {
    let matches = app.store.downloadMatches(address: address, profile: profile, isPrivate: isPrivate)
    guard !matches.isEmpty else { return decide(true) }
    guard let tab = activeTab, tab.private == isPrivate,
          isPrivate ? profile.hasPrefix(tab.spaceId + "/") : profile == tab.spaceId
    else { return decide(false) }
    if let active = matches.first, active.state == .downloading {
      if !isPrivate { app.telemetry.browserAction(action: .downloadActive, nowMs: AppModel.now()) }
      downloadToastTimer?.cancel()
      downloadCue = nil
      downloadToastId = active.id
      showDownload(active.id)
      UIAccessibility.post(notification: .announcement, argument: strings.t("downloads.inProgress", ["filename": active.filename]))
      return decide(false)
    }
    guard let saved = matches.first(where: { $0.path.map(Engine.downloadExists) == true }) else { return decide(true) }
    guard let presenter = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .flatMap(\.windows).first(where: \.isKeyWindow)?.rootViewController, presenter.presentedViewController == nil
    else { return decide(false) }
    let alert = UIAlertController(title: strings.t("downloads.alreadySaved"), message: saved.filename, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: strings.t("downloadToast.open"), style: .default) { [weak self] _ in
      guard self?.activeTab?.id == tab.id else { return decide(false) }
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadOpen, nowMs: AppModel.now()) }
      decide(false)
      // Quick Look must present from the browser after the alert has dismissed.
      if let transition = presenter.transitionCoordinator {
        transition.animate(alongsideTransition: nil) { _ in self?.openDownload(saved) }
      } else {
        self?.openDownload(saved)
      }
    })
    alert.addAction(UIAlertAction(title: strings.t("downloads.again"), style: .default) { [weak self] _ in
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadAgain, nowMs: AppModel.now()) }
      decide(true)
    })
    alert.addAction(UIAlertAction(title: strings.t("downloads.cancel"), style: .cancel) { [weak self] _ in
      if !isPrivate { self?.app.telemetry.browserAction(action: .downloadCancel, nowMs: AppModel.now()) }
      decide(false)
    })
    presenter.present(alert, animated: true)
  }

  /// What ••• says about downloads: one coming in, with how much of it when its size is known, or one that came and
  /// hasn't been seen yet.
  enum DownloadMark: Equatable {
    case coming(Double?)
    case came
  }

  var downloadMark: DownloadMark? {
    let coming = app.downloads.filter { $0.state == .downloading && !(locked && $0.private) }
    guard !coming.isEmpty else { return unseenDownloads.isEmpty ? nil : .came }
    guard coming.allSatisfy({ $0.total > 0 }) else { return .coming(nil) }
    let total = coming.reduce(0) { $0 + $1.total }
    return .coming(min(1, Double(coming.reduce(0) { $0 + $1.received }) / Double(total)))
  }

  /// The download toast's item, while it has one.
  var downloadToast: DownloadItem? {
    downloadToastId.flatMap { id in app.downloads.first { $0.id == id && !(locked && $0.private) } }
  }

  /// Shows the toast for a download's update; a Wallet pass or a calendar invitation opens itself once saved.
  func downloadUpdated(_ update: DownloadEvent) {
    // Progress is already observed through the store. Older transfers must not steal the latest toast.
    guard update.state != .progress else { return }
    scheduleRefresh()
    if update.state == .started { downloadCue = update.id }
    if !(locked && update.private) {
      let status: String
      switch update.state {
      case .started: status = strings.t("downloadToast.started", ["filename": update.filename])
      case .finished: status = strings.t("downloadToast.downloaded", ["filename": update.filename])
      case .failed: status = "\(update.filename), \(strings.t("downloads.status.failed"))"
      case .cancelled: status = "\(update.filename), \(strings.t("downloads.status.cancelled"))"
      case .progress: return
      }
      UIAccessibility.post(notification: .announcement, argument: status)
    }
    if update.state == .finished { unseenDownloads.insert(update.id) }
    downloadToastId = update.id
    downloadToastTimer?.cancel()
    if update.state == .finished, opensWhenFinished(filename: update.filename), let item = app.downloads.first(where: { $0.id == update.id }) {
      openDownload(item)
    }
    guard update.state != .started else { return }
    downloadToastTimer = Task { [weak self] in
      try? await Task.sleep(nanoseconds: 6_000_000_000)
      guard !Task.isCancelled else { return }
      self?.downloadToastId = nil
    }
  }

  func dismissDownloadToast() {
    downloadToastTimer?.cancel()
    downloadToastId = nil
  }

  /// Opens a finished download in the phone's viewer for its kind.
  func openDownload(_ item: DownloadItem) {
    guard item.state == .finished, let path = item.path else { return }
    unseenDownloads.remove(item.id)
    do {
      try Engine.openDownload(path)
    } catch {
      showToast(strings.t("downloads.status.failed"))
    }
  }
}
