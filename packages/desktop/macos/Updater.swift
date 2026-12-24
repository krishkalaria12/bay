import AppKit
#if canImport(Sparkle)
import Sparkle
#endif

public final class AppUpdater: NSObject {
  public static let shared = AppUpdater()

  // Two channels in one feed: a nightly's appcast item carries <sparkle:channel>nightly</sparkle:channel>, which
  // Sparkle skips unless allowedChannels(for:) lists it. A copy follows the channel of the build it first ran
  // (BayUpdateChannel, set by release.sh --channel) until the user picks one in Settings › General.
  private static let channels = ["stable", "nightly"]
  private static let channelDefaultsKey = "NNUpdateChannel"

  static var buildChannel: String {
    Bundle.main.object(forInfoDictionaryKey: "BayUpdateChannel") as? String == "nightly" ? "nightly" : "stable"
  }

  public var channel: String {
    let chosen = UserDefaults.standard.string(forKey: Self.channelDefaultsKey) ?? ""
    return Self.channels.contains(chosen) ? chosen : Self.buildChannel
  }

  /// Switching to Stable never downgrades: Sparkle only offers a higher build, so a nightly copy waits for the next
  /// stable release.
  public func setChannel(_ channel: String) {
    guard Self.channels.contains(channel) else { return }
    #if canImport(Sparkle)
    // Channel filtering only applies to new checks; Sparkle can still install an update already in progress.
    guard !controller.updater.sessionInProgress, installNow == nil else { return }
    #endif
    UserDefaults.standard.set(channel, forKey: Self.channelDefaultsKey)
    setPending(nil)
  }

  // Written at the first start, so a nightly copy stays on Nightly after it updates to a stable build.
  private func rememberChannel() {
    guard !Self.channels.contains(UserDefaults.standard.string(forKey: Self.channelDefaultsKey) ?? "") else { return }
    UserDefaults.standard.set(Self.buildChannel, forKey: Self.channelDefaultsKey)
  }

  /// The feed this copy checks, or nil for none. Only a test copy with its own data folder (NNIsolation.h) can be given
  /// a feed, over plain http from this Mac alone, and it checks no other. The rest read Bay's own feed over https.
  static func feed(environment: String?, preference: String?, isolated: Bool, background: Bool, plist: String?) -> String? {
    // SUFeedURL (baybrowser.in) counts checks as copies in use; background instances go straight to the same file.
    let own = background ? "https://github.com/krishkalaria12/bay/releases/latest/download/appcast.xml" : plist
    guard let feed = (isolated ? environment ?? preference : own)?.trimmingCharacters(in: .whitespacesAndNewlines),
      let url = URL(string: feed), let host = url.host?.lowercased(), !host.isEmpty
    else { return nil }
    switch url.scheme?.lowercased() {
    case "https": return feed
    case "http": return isolated && ["localhost", "127.0.0.1", "::1", "[::1]"].contains(host) ? feed : nil
    default: return nil
    }
  }

  private static var feed: String? {
    let env = ProcessInfo.processInfo.environment
    return feed(
      environment: env["BAY_UPDATE_FEED_URL"],
      preference: UserDefaults.standard.string(forKey: "NNUpdateFeedURL"),
      isolated: NNIsolatedDataDirectory() != nil,
      background: env["BAY_BACKGROUND"] == "1",
      plist: Bundle.main.object(forInfoDictionaryKey: "SUFeedURL") as? String)
  }

  #if canImport(Sparkle)
  private lazy var controller = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: self, userDriverDelegate: self)
  private var deferredUpdate = false
  // The feed counts update checks by version and day; this one bit (no ID) tells a copy's first check
  // from the ones after, so first launches can be told from copies still running.
  private var firstCheckPending = false
  #endif
  private var started = false
  private var stateObservers: [NSKeyValueObservation] = []
  /// An update found but not shown in Sparkle's window (its gentle reminder, or put off with Remind Me Later),
  /// downloading, or downloaded and waiting for a restart: the sidebar shows an Update button while there's one.
  /// ["version": String, "ready": Bool, "downloading": Bool]
  public private(set) var pending: [String: Any]?
  public var onPendingChange: (([String: Any]?) -> Void)?
  private var installNow: (() -> Void)?
  private var isDownloading: Bool { pending?["downloading"] as? Bool == true }

  public var isAvailable: Bool {
    #if canImport(Sparkle)
    true
    #else
    false
    #endif
  }

  public var isConfigured: Bool {
    guard isAvailable, Self.feed != nil else { return false }
    let key = Bundle.main.object(forInfoDictionaryKey: "SUPublicEDKey") as? String ?? ""
    return !key.trimmingCharacters(in: .whitespaces).isEmpty
  }

  public func start() {
    #if canImport(Sparkle)
    guard !started, isConfigured else { return }
    started = true
    rememberChannel()
    // Sparkle stamps the check date before it builds the feed URL, so read it before the first check.
    firstCheckPending = controller.updater.lastUpdateCheckDate == nil
    do {
      try controller.updater.start()
    } catch {
      NSLog("Bay: couldn't start the updater: \(error.localizedDescription)")
    }
    NotificationCenter.default.addObserver(self, selector: #selector(fullScreenChanged), name: NSWindow.didExitFullScreenNotification, object: nil)
    #endif
  }

  @objc public func checkForUpdates(_ sender: Any?) {
    #if canImport(Sparkle)
    guard isConfigured else {
      // A hidden instance never blocks on an alert.
      if ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1" {
        return NSLog("Bay: update checks are off in this instance")
      }
      return showNotSetUp()
    }
    start()
    controller.checkForUpdates(sender)
    #endif
  }

  public var state: [String: Any] {
    #if canImport(Sparkle)
    let updater = controller.updater
    return [
      "available": true,
      "configured": isConfigured,
      "automaticChecks": updater.automaticallyChecksForUpdates,
      "automaticDownloads": updater.automaticallyDownloadsUpdates,
      "canCheck": updater.canCheckForUpdates,
      "sessionInProgress": updater.sessionInProgress,
      "feedURL": updater.feedURL?.absoluteString as Any,
      "lastCheck": updater.lastUpdateCheckDate.map { $0.timeIntervalSince1970 * 1000 } as Any,
      "version": Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as Any,
      "channel": channel,
      "pending": pending as Any,
    ]
    #else
    return ["available": false]
    #endif
  }

  /// Hosts redraw update controls when Sparkle's session or preferences change.
  public func observeState(_ changed: @escaping () -> Void) {
    #if canImport(Sparkle)
    guard stateObservers.isEmpty else { return }
    let updater = controller.updater
    stateObservers = [
      updater.observe(\.automaticallyChecksForUpdates) { _, _ in changed() },
      updater.observe(\.automaticallyDownloadsUpdates) { _, _ in changed() },
      updater.observe(\.canCheckForUpdates) { _, _ in changed() },
      updater.observe(\.sessionInProgress) { _, _ in changed() },
      updater.observe(\.lastUpdateCheckDate) { _, _ in changed() },
    ]
    #endif
  }

  /// The sidebar's Update button: a downloaded update installs and relaunches; otherwise Sparkle shows the update.
  public func installPendingUpdate() {
    #if canImport(Sparkle)
    if let install = installNow { return install() }
    // Sparkle's own session is downloading it, and checkForUpdates does nothing until that ends.
    if isDownloading { return }
    checkForUpdates(nil)
    #endif
  }

  private func setPending(_ value: [String: Any]?) {
    pending = value
    onPendingChange?(value)
  }

  public func setAutomaticChecks(_ on: Bool) {
    #if canImport(Sparkle)
    controller.updater.automaticallyChecksForUpdates = on
    #endif
  }

  public func setAutomaticDownloads(_ on: Bool) {
    #if canImport(Sparkle)
    controller.updater.automaticallyDownloadsUpdates = on
    #endif
  }

  private func showNotSetUp() {
    let alert = NSAlert()
    let name = ProcessInfo.processInfo.processName
    alert.messageText = "Updates aren’t set up for this build"
    alert.informativeText = "This copy of \(name) doesn’t have an update feed, so it can’t check for new versions. Get newer versions from wherever you got this one."
    alert.addButton(withTitle: "OK")
    if let window = NSApp.keyWindow, window.attachedSheet == nil {
      alert.beginSheetModal(for: window)
    } else {
      alert.runModal()
    }
  }

  static var isPresentingFullScreen: Bool {
    NSApp.windows.contains { $0.isVisible && $0.styleMask.contains(.fullScreen) }
  }

  #if canImport(Sparkle)
  @objc private func fullScreenChanged() {
    DispatchQueue.main.async { [self] in
      guard !Self.isPresentingFullScreen, deferredUpdate else { return }
      deferredUpdate = false
      controller.checkForUpdates(nil)
    }
  }
  #endif
}

#if canImport(Sparkle)
extension AppUpdater: SPUUpdaterDelegate {
  // Always answered: without it Sparkle prefers an SUFeedURL in the app's defaults to the one in Info.plist.
  public func feedURLString(for updater: SPUUpdater) -> String? { Self.feed }

  public func allowedChannels(for updater: SPUUpdater) -> Set<String> {
    channel == "nightly" ? ["nightly"] : []
  }

  // Sparkle calls this only when it's about to fetch the feed (the permission prompt, which also asks,
  // never shows: SUEnableAutomaticChecks is in Info.plist). No system profile is ever sent.
  public func feedParameters(for updater: SPUUpdater, sendingSystemProfile sendingProfile: Bool) -> [[String: String]] {
    guard firstCheckPending else { return [] }
    firstCheckPending = false
    return [["key": "first", "value": "1"]]
  }

  public func updaterDidNotFindUpdate(_ updater: SPUUpdater) {
    installNow = nil
    setPending(nil)
  }

  public func updater(_ updater: SPUUpdater, userDidMake choice: SPUUserUpdateChoice, forUpdate updateItem: SUAppcastItem, state: SPUUserUpdateState) {
    switch choice {
    case .skip: setPending(nil)
    case .dismiss: setPending(["version": updateItem.displayVersionString, "ready": false])
    default: break
    }
  }

  public func updater(_ updater: SPUUpdater, willDownloadUpdate item: SUAppcastItem, with request: NSMutableURLRequest) {
    setPending(["version": item.displayVersionString, "ready": false, "downloading": true])
  }

  // A download that didn't end in an update waiting to install (it failed, was cancelled, or needs the user's say,
  // which Sparkle asks for next): the button goes.
  public func updater(_ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: Error?) {
    if isDownloading { setPending(nil) }
  }

  // Downloaded in the background: it installs as Bay quits, or now from the sidebar's button.
  public func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem, immediateInstallationBlock immediateInstallHandler: @escaping () -> Void) -> Bool {
    installNow = immediateInstallHandler
    setPending(["version": item.displayVersionString, "ready": true])
    return true
  }
}

extension AppUpdater: SPUStandardUserDriverDelegate {
  public var supportsGentleScheduledUpdateReminders: Bool { true }

  // A scheduled check finding an update while the user is busy shows it gently, as the sidebar's Update button;
  // Sparkle's window comes up only when it would have the user's attention anyway (just launched, back from idle).
  public func standardUserDriverShouldHandleShowingScheduledUpdate(_ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool) -> Bool {
    immediateFocus && !Self.isPresentingFullScreen
  }

  public func standardUserDriverWillHandleShowingUpdate(_ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState) {
    guard !handleShowingUpdate else { return }
    setPending(["version": update.displayVersionString, "ready": false])
    if Self.isPresentingFullScreen { deferredUpdate = true }
  }

  public func standardUserDriverWillFinishUpdateSession() {
    deferredUpdate = false
  }

  @objc(standardUserDriverShowVersionHistoryForAppcastItem:)
  public func standardUserDriverShowVersionHistory(for item: SUAppcastItem) {
    guard let page = item.fullReleaseNotesURL else { return }
    var components = URLComponents(url: page, resolvingAgainstBaseURL: false)
    components?.fragment = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
    OpenURLInbox.receive([components?.url ?? page])
  }
}
#endif
