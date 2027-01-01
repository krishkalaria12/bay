import BayCore
import UIKit
import WebKit

/// What is installed in one WKUserContentController. A new controller starts with no lists or scripts.
struct AppliedPageContent {
  private var identifiers: [String] = []
  private var scriptlets: String?

  mutating func updateRules(_ next: [String]) -> Bool {
    guard identifiers != next else { return false }
    identifiers = next
    return true
  }

  mutating func updateScriptlets(_ next: String?) -> Bool {
    // An empty payload still installs the static scripts once. Compare the exact JavaScript bytes.
    let payload = next ?? ""
    if let scriptlets, scriptlets.utf8.elementsEqual(payload.utf8) { return false }
    scriptlets = payload
    return true
  }
}

/// One page view: a `WKWebView` with Bay's navigation policy, content blocking, page requests, swipes, snapshots and
/// saved tab state. Keep it in the view tree while a tab is open; navigate through its methods. Everything it reports
/// arrives through `onEvent`.
public final class EngineView: UIView, WKNavigationDelegate, WKUIDelegate, UIScrollViewDelegate, UIGestureRecognizerDelegate {
  public private(set) var webView: WKWebView
  /// Everything the view reports, on the main thread.
  public var onEvent: ((EngineEvent) -> Void)?

  func emit(_ event: EngineEvent) {
    onEvent?(event)
  }

  /// Swipe to navigate (C5): anywhere on the page, the edges (WebKit's own edge swipe), or off.
  public var swipeMode: SwipeMode = .edges {
    didSet { webView.allowsBackForwardNavigationGestures = swipeMode != .off }
  }
  /// Open app links in (C12): the app first offers a tapped link to another site to the app that claims it as a
  /// universal link; the browser keeps every link here.
  public var appLinks: AppLinks = .app
  /// Bay's own swipe across the page (C5, C6), beside WebKit's edge swipe.
  lazy var swipePan = UIPanGestureRecognizer(target: self, action: #selector(swipe(_:)))
  /// Requests the blocker stopped on this page, each counted once (C2).
  var blockedRequests = Set<String>()
  lazy var blockedProxy = BayBlockedMessageProxy(view: self)
  /// The page on screen, offered to the user's other Apple devices (C14). Never a private page.
  var handoff: NSUserActivity?
  lazy var messageProxy = BayPageMessageProxy(view: self)
  let refreshControl = UIRefreshControl()
  let refreshDrop = RefreshDrop()
  /// When the current pull to refresh started: the spinner stays at least briefly, so a cached reload doesn't flash it.
  var refreshStartedAt: CFTimeInterval = 0
  var observations: [NSKeyValueObservation] = []
  /// The page's offset at the last scroll.
  var seenScrollOffset: CGFloat = 0
  /// Told of every scroll as it happens, on the frame it happens: the bar moves with the finger.
  public var onScroll: ((PageScroll) -> Void)?
  var snapshotURL: URL?
  var startedLoading = false
  var pendingInitialURL: String?
  private var pendingRestore: UUID?
  public var isLinkPreview = false
  /// The sheet owns this press until it closes. WebKit can also deliver a link tap on finger-up.
  public var presentedLink: String?

  /// One pending dialog, unified as (accepted, prompt value). Alert ignores both, confirm uses accepted, prompt uses both.
  var pendingPageRequests: [String: (Bool, String?) -> Void] = [:]
  /// HTTP Basic/Digest challenges held until the shared sheet answers; a nil credential cancels the challenge.
  var pendingAuthRequests: [String: (URLCredential?) -> Void] = [:]
  let recovery = RendererRecovery()
  var recoveryNavigation: WKNavigation?
  var recoveryToken: Int64?
  var recoveryTimer: Task<Void, Never>?
  var drawCheck: Task<Void, Never>?
  var deferredLoss = false
  var needsReload = false
  var safeToRetry = false
  var nextRequestSafe = false

  /// The tab's saved state (B6), restored before its first load; the tab id, or nil for private tabs.
  public var stateKey: String? {
    didSet {
      if stateKey != oldValue { restoreState() }
    }
  }
  /// A saved page came back, so `initialUrl` must not load over it.
  var restoredState = false
  /// The page's image long-press watcher (B13) reports `{ type: "image" }`: `ready` once armed, then one report per
  /// bare-image press, so WebKit's own image menu can be kept down while Bay's menu answers.
  var imageMenuReady = false
  var imagePressAt: Date?
  /// The tab's first navigation became a download, so it has no page; reported as `blank` while that's still so.
  var firstNavigationBecameDownload = false
  /// Only the provisional navigation started by our HTTP upgrade may fall back.
  private var upgrade: (navigation: WKNavigation, url: URL)?

  /// Private pages use the shared non-persistent store. Set before the first load (React sets props on creation).
  public var isPrivate = false {
    didSet {
      guard isPrivate != oldValue, !startedLoading else { return }
      replaceWebView()
      loadInitial(pendingInitialURL)
    }
  }

  /// The space whose website data the page uses (BaySpaceProfiles). A page that has loaded moves to the new space's
  /// store and opens its address again there, as a tab moved to another desktop space does.
  public var profile = BaySpaceProfiles.personal {
    didSet {
      guard profile != oldValue else { return }
      let address = webView.url?.absoluteString ?? pendingInitialURL
      pendingInitialURL = nil
      startedLoading = false
      replaceWebView()
      if let address { try? load(address) }
    }
  }

  /// What the app's floating bar covers of the page's bottom.
  public struct Cover: Equatable, Sendable {
    /// What a page pins to its bottom sits above this much. Changing it lays the page out again.
    public var pinned: CGFloat
    /// How far past its end the page scrolls, so its last lines come clear of the bar.
    public var end: CGFloat

    public init(pinned: CGFloat, end: CGFloat) {
      self.pinned = pinned
      self.end = end
    }

    public static let none = Cover(pinned: 0, end: 0)
  }

  /// On iOS 26+ WebKit shrinks the layout viewport by the pinned part, while content still scrolls under the glass;
  /// earlier, only the scroll view's inset keeps the end of the page clear of the bar.
  public var cover = Cover.none {
    didSet {
      if cover != oldValue { applyCover() }
    }
  }

  func applyCover() {
    if #available(iOS 26, *) {
      webView.obscuredContentInsets = UIEdgeInsets(top: 0, left: 0, bottom: cover.pinned, right: 0)
    }
    webView.scrollView.contentInset.bottom = cover.end
    webView.scrollView.verticalScrollIndicatorInsets.bottom = cover.end
  }

  /// Both split views are visible to WebKit. Only the focused one can publish Handoff.
  public var handoffFocused = true {
    didSet { if handoffFocused != oldValue { updateHandoff() } }
  }

  /// Hidden tabs stay mounted; keep them out of VoiceOver. Leaving the screen is also a good moment to save (B6):
  /// the tab may be the next one unmounted for memory.
  public var isActive = true {
    didSet {
      webView.accessibilityElementsHidden = !isActive
      if !isActive { saveState() }
      if isActive && deferredLoss {
        DispatchQueue.main.async { [weak self] in
          guard let self, self.isActive, self.deferredLoss else { return }
          self.rendererLost()
        }
      }
      updateHandoff()
    }
  }

  /// Hidden tabs that aren't playing media are hidden from WebKit too, which then throttles their timers and animations.
  public var isSuspended = false {
    didSet { webView.isHidden = isSuspended }
  }

  /// A temporary page can keep its document, but cannot continue playing or capturing behind another tab.
  public func parkPreview() {
    guard isLinkPreview, !isSuspended else { return }
    cancelPageRequests()
    isActive = false
    isSuspended = true
    webView.pauseAllMediaPlayback(completionHandler: nil)
    webView.setAllMediaPlaybackSuspended(true, completionHandler: nil)
    webView.setCameraCaptureState(.none, completionHandler: nil)
    webView.setMicrophoneCaptureState(.none, completionHandler: nil)
    removeFromSuperview()
  }

  public func resumePreview() {
    guard isLinkPreview else { return }
    isSuspended = false
    isActive = true
    webView.setAllMediaPlaybackSuspended(false, completionHandler: nil)
  }

  public var pullToRefreshEnabled = true {
    didSet {
      webView.scrollView.refreshControl = pullToRefreshEnabled ? refreshControl : nil
      if !pullToRefreshEnabled { endRefresh() }
    }
  }

  /// Desktop site (B12): the page asks its site again with a desktop browser's agent, so the server answers with
  /// the desktop layout, and WebKit lays it out as a desktop page (the navigation policy). The page reloads when this
  /// changes.
  public var desktopMode = false {
    didSet {
      guard desktopMode != oldValue else { return }
      // A custom agent replaces WebKit's own wholesale (the `applicationNameForUserAgent` suffix lives inside it).
      webView.customUserAgent = desktopMode ? Self.macOSUserAgent : nil
      if startedLoading { webView.reload() }
    }
  }

  /// A view in a private session or a space's store, set from the start so the first page loads there.
  public init(isPrivate: Bool = false, profile: String = "personal") {
    self.isPrivate = isPrivate
    self.profile = profile
    webView = Self.makeWebView(isPrivate: isPrivate, profile: profile, desktopMode: false)
    super.init(frame: .zero)
    refreshControl.tintColor = .clear
    refreshControl.addTarget(self, action: #selector(refresh), for: .valueChanged)
    setUpWebView()
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) {
    fatalError("EngineView is made in code")
  }

  static func makeWebView(isPrivate: Bool, profile: String, desktopMode: Bool) -> WKWebView {
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = isPrivate ? BayPrivateBrowsing.dataStore() : BaySpaceProfiles.dataStore(for: profile)
    // Video plays in the page when it asks to (playsinline), as in Safari.
    configuration.allowsInlineMediaPlayback = true
    // Videos can leave the page into picture in picture (B17), as in Safari.
    configuration.allowsPictureInPictureMediaPlayback = true
    // Google won't sign anyone in from what it can tell is an app's embedded web view ("This browser or app may not be
    // secure", OAuth's disallowed_useragent): WKWebView's user agent ends at "Mobile/15E148", without Safari's
    // "Version/… Safari/…" tokens. Bay is a browser, so it presents as Safari does (Android drops `; wv` likewise).
    configuration.applicationNameForUserAgent = safariUserAgentSuffix
    let webView = WKWebView(frame: .zero, configuration: configuration)
    webView.customUserAgent = desktopMode ? Self.macOSUserAgent : nil

    return webView
  }

  /// Safari on macOS, at the version this device's Safari shows: what a desktop browser presents (B12).
  static let macOSUserAgent: String = {
    let parts = UIDevice.current.systemVersion.split(separator: ".")
    let version = "\(parts.first ?? "26").\(parts.count > 1 ? parts[1] : "0")"
    return "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/\(version) Safari/605.1.15"
  }()

  /// "Version/26.0 Mobile/15E148 Safari/604.1", with this iOS's major and minor version, as Safari sends.
  static let safariUserAgentSuffix: String = {
    let parts = UIDevice.current.systemVersion.split(separator: ".")
    let version = "\(parts.first ?? "26").\(parts.count > 1 ? parts[1] : "0")"
    return "Version/\(version) Mobile/15E148 Safari/604.1"
  }()

  private var applied = AppliedPageContent()

  /// Set scriptlets before WebKit creates its document so they run ahead of the page's own scripts.
  func applyScriptlets(for url: URL) {
    let script = BayContentBlocker.shared.scriptlets(for: url)
    guard applied.updateScriptlets(script) else { return }
    let controller = webView.configuration.userContentController
    controller.removeAllUserScripts()
    if let activity = try? PageScript.watchActivity.source() {
      controller.addUserScript(WKUserScript(source: "(async () => {\n\(activity)\n})();",
        injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .defaultClient))
    }
    controller.addUserScript(WKUserScript(source: Self.failedLoadScript, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .defaultClient))
    if let backdrop = try? PageScript.imageBackdrop.source() {
      controller.addUserScript(WKUserScript(source: backdrop, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: .defaultClient))
    }
    guard let script else { return }
    NSLog("BayContentBlocker: scriptlets for %@: %d chars", url.host ?? "", script.count)
    controller.addUserScript(WKUserScript(source: "try{\(script)}catch(e){}", injectionTime: .atDocumentStart, forMainFrameOnly: true, in: .page))
  }

  func setUpWebView() {
    applied = AppliedPageContent()
    webView.navigationDelegate = self
    webView.uiDelegate = self
    webView.allowsBackForwardNavigationGestures = swipeMode != .off
    swipePan.delegate = self
    swipePan.maximumNumberOfTouches = 1
    webView.addGestureRecognizer(swipePan)
    // Sites' custom players call `element.requestFullscreen()`, which WebKit only honours when this is on
    // (native `<video>` fullscreen already works with `allowsInlineMediaPlayback`). Android gets the same
    // behaviour from `onShowCustomView` in its WebChromeClient.
    if #available(iOS 15.4, *) { webView.configuration.preferences.isElementFullscreenEnabled = true }
    webView.accessibilityElementsHidden = !isActive
    webView.isHidden = isSuspended
    webView.scrollView.delegate = self
    webView.scrollView.contentInsetAdjustmentBehavior = .never
    applyCover()
    webView.scrollView.alwaysBounceVertical = true
    webView.scrollView.refreshControl = pullToRefreshEnabled ? refreshControl : nil
    // Page scripts run in this isolated world (see evaluate), so only they can post to the app.
    webView.configuration.userContentController.add(messageProxy, contentWorld: .defaultClient, name: "bay")
    webView.configuration.userContentController.add(messageProxy, contentWorld: .defaultClient, name: "bayActivity")
    // What failed to load on the page, for the blocked count (C2); from every frame.
    webView.configuration.userContentController.add(blockedProxy, contentWorld: .defaultClient, name: "bayBlocked")
    // Clip page contents at the viewport, leaving the refresh drop free to reach the status strip.
    webView.clipsToBounds = true
    addSubview(webView)
    addSubview(refreshDrop)
    observations = [
      webView.observe(\.cameraCaptureState, options: [.new]) { [weak self] _, _ in self?.emit(.activityChanged) },
      webView.observe(\.microphoneCaptureState, options: [.new]) { [weak self] _, _ in self?.emit(.activityChanged) },
      webView.observe(\.url, options: [.new]) { [weak self] _, _ in self?.emitState() },
      webView.observe(\.title, options: [.new]) { [weak self] _, _ in self?.emitState() },
      webView.observe(\.estimatedProgress, options: [.new]) { [weak self] _, _ in self?.emitState() },
      webView.observe(\.isLoading, options: [.new]) { [weak self] _, _ in self?.emitState() },
      webView.observe(\.canGoBack, options: [.new]) { [weak self] _, _ in self?.emitState() },
      webView.observe(\.canGoForward, options: [.new]) { [weak self] _, _ in self?.emitState() }
    ]
    BayContentBlocker.shared.register(self)
  }

  func replaceWebView() {
    pendingRestore = nil
    restoredState = false
    cancelRecovery()
    upgrade = nil
    frames.removeAll()
    safeToRetry = false
    nextRequestSafe = false
    webView.configuration.userContentController.removeScriptMessageHandler(forName: "bayActivity", contentWorld: .defaultClient)
    cancelPageRequests()
    endRefresh()
    observations = []
    webView.configuration.userContentController.removeScriptMessageHandler(forName: "bay", contentWorld: .defaultClient)
    webView.configuration.userContentController.removeScriptMessageHandler(forName: "bayBlocked", contentWorld: .defaultClient)
    webView.removeGestureRecognizer(swipePan)
    webView.navigationDelegate = nil
    webView.uiDelegate = nil
    webView.scrollView.delegate = nil
    webView.removeFromSuperview()
    webView = Self.makeWebView(isPrivate: isPrivate, profile: profile, desktopMode: desktopMode)
    setUpWebView()
    setNeedsLayout()
  }

  func applyContentRules(for url: URL?) {
    let lists = BayContentBlocker.shared.rules(for: url)
    guard applied.updateRules(lists.map(\.identifier)) else { return }
    let controller = webView.configuration.userContentController
    controller.removeAllContentRuleLists()
    for list in lists { controller.add(list) }
  }

  deinit {
    recoveryTimer?.cancel()
    drawCheck?.cancel()
    cancelPageRequests()
  }

  override public func layoutSubviews() {
    super.layoutSubviews()
    webView.frame = bounds
    refreshDrop.frame = bounds
  }

  /// Opens an HTTP(S) address; completion and failures arrive as events.
  public func load(_ address: String) throws {
    guard let url = URL(string: address), isWebURL(url) else { throw EngineError.invalidAddress }
    pendingRestore = nil
    pendingInitialURL = nil
    cancelRecovery()
    cancelPageRequests()
    startedLoading = true
    webView.load(URLRequest(url: url))
  }

  /// Loads once, when the view is created, unless a navigation already started. Invalid addresses are ignored.
  /// Waits a turn of the run loop so the other initial props (`private` in particular) apply first.
  public func loadInitial(_ address: String?) {
    guard !startedLoading, let address, !address.isEmpty else { return }
    pendingInitialURL = address
    if pendingRestore == nil {
      DispatchQueue.main.async { [weak self] in self?.openInitialURL() }
    }
  }

  private func openInitialURL() {
    guard pendingRestore == nil, !startedLoading, let address = pendingInitialURL else { return }
    // A restored page supplies its own address and history. Only fall back if WebKit drops it.
    if restoredState {
      DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self, weak page = webView] in
        guard let self, self.webView === page, !self.startedLoading, self.pendingInitialURL == address,
              self.webView.url == nil, self.webView.backForwardList.currentItem == nil else { return }
        try? self.load(address)
      }
    } else {
      try? load(address)
    }
  }

  /// Restores the tab's back/forward history, scroll position and form text saved by a previous view (B6).
  func restoreState() {
    pendingRestore = nil
    guard !isPrivate, !startedLoading, let key = stateKey else { return }
    let request = UUID()
    pendingRestore = request
    BayEngineTabStates.shared.load(key: key, profile: profile) { [weak self] state in
      guard let self, self.pendingRestore == request else { return }
      self.pendingRestore = nil
      if let state {
        self.webView.interactionState = state
        self.restoredState = true
      }
      self.openInitialURL()
    }
  }

  /// An in-memory handoff from a sleeping private tab in this same session.
  public func restorePrivateHistory(_ state: Any) {
    guard isPrivate, !startedLoading else { return }
    webView.interactionState = state
    restoredState = true
  }

  /// Saves the page state for `stateKey` now (B6); private tabs leave nothing behind.
  public func saveState() {
    guard pendingRestore == nil, startedLoading || restoredState, !isPrivate, recoveryToken == nil, !needsReload, !deferredLoss,
          let key = stateKey, let state = webView.interactionState else { return }
    BayEngineTabStates.shared.save(state, key: key, profile: profile)
  }

  /// Runs a page script (the body of an async function) in Bay's isolated world and answers with its result as JSON
  /// text. `post(message)` in the script sends a `pageMessage` event.
  public func evaluate(_ script: String) async throws -> String {
    try await withCheckedThrowingContinuation { continuation in
      evaluate(script) { continuation.resume(with: $0) }
    }
  }

  func evaluate(_ script: String, completion: @escaping (Result<String, Error>) -> Void) {
    let body = """
      const post = (message) => window.webkit.messageHandlers.bay.postMessage(JSON.stringify(message));
      const value = await (async () => {
      \(script)
      })();
      return JSON.stringify(value === undefined ? null : value);
      """
    webView.callAsyncJavaScript(body, arguments: [:], in: nil, in: .defaultClient) { result in
      switch result {
      case .success(let value): completion(.success(value as? String ?? "null"))
      case .failure(let error): completion(.failure(EngineError.pageScript(error.localizedDescription)))
      }
    }
  }

  fileprivate func receive(_ message: WKScriptMessage) {
    if message.name == "bayActivity" { return reportActivity(message) }
    guard message.frameInfo.isMainFrame, let text = message.body as? String else { return }
    if let image = imageMessage(text) {
      // `ready` says the watcher is armed on this document; anything with a source is one long press.
      if image["src"] == nil { imageMenuReady = true } else { imagePressAt = Date() }
    }
    emit(.pageMessage(text))
  }

  /// Parses a page message as an image-watcher report (B13); nil for anything else.
  func imageMessage(_ text: String) -> [String: Any]? {
    guard
      let data = text.data(using: .utf8),
      let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
      (object["type"] as? String) == "image"
    else { return nil }

    return object
  }

  public func stop() {
    pendingRestore = nil
    pendingInitialURL = nil
    if recoveryToken != nil || deferredLoss {
      deferredLoss = false
      applyRecovery(recovery.lost(safe: false, now: uptime))
    }
    webView.stopLoading()
    endRefresh()
  }

  public func goBack() {
    cancelRecovery()
    webView.goBack()
  }

  public func goForward() {
    cancelRecovery()
    webView.goForward()
  }

  public func reload() {
    if needsReload, let address = webView.url?.absoluteString {
      try? load(address)
      return
    }
    cancelRecovery()
    webView.reload()
  }

  @objc func refresh() {
    guard pullToRefreshEnabled, webView.url != nil else {
      endRefresh()
      return
    }
    // A tick as the pull crosses the trigger point, as on Android.
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
    refreshStartedAt = CACurrentMediaTime()
    refreshDrop.update(pull: -webView.scrollView.contentOffset.y, refreshing: true)
    webView.reload()
  }

  func endRefresh(completed: Bool = false) {
    refreshStartedAt = 0
    refreshDrop.finish(completed: completed)
    refreshControl.endRefreshing()
  }

  /// Ends a pull to refresh once the reload has run, after the spinner has shown for at least 0.45 s (Android's minimum).
  func endRefreshingWhenLoaded() {
    let started = refreshStartedAt
    guard started > 0, refreshControl.isRefreshing, !webView.isLoading else { return }
    let remaining = 0.45 - (CACurrentMediaTime() - started)
    guard remaining > 0 else {
      endRefresh(completed: true)
      return
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + remaining) { [weak self] in
      // The reload may have started in the meantime; its own finish ends the spinner then.
      guard let self, self.refreshStartedAt == started, !self.webView.isLoading else { return }
      self.endRefresh(completed: true)
    }
  }

  /// The colours the page shows along its top and bottom edges, as drawn ([r, g, b] each), or nil before it has drawn.
  /// Read from a thumbnail of the page rather than its styles: a video, a picture or a canvas under the edge has no
  /// background colour to read, and Shorts' white page behind a dark video read as white. The page runs on under the
  /// bar, so the bottom edge is what the bar sits on.
  public func edgeColors() async -> (top: [Double], bottom: [Double])? {
    guard !isSuspended, bounds.width > 0, bounds.height > 0, webView.url != nil else { return nil }
    let configuration = WKSnapshotConfiguration()
    configuration.rect = webView.bounds
    configuration.snapshotWidth = NSNumber(value: Self.edgeSampleWidth)
    let image: UIImage? = await withCheckedContinuation { continuation in
      webView.takeSnapshot(with: configuration) { image, _ in continuation.resume(returning: image) }
    }
    guard let picture = image?.cgImage else { return nil }
    let width = Int(Self.edgeSampleWidth)
    let height = max(4, Int((Double(picture.height) * Double(width) / Double(max(1, picture.width))).rounded()))
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
      guard
        let context = CGContext(
          data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
          space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
      else { return false }
      context.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
      return true
    }
    guard drawn else { return nil }
    return (Self.edgeColor(pixels, width: width, row: 0), Self.edgeColor(pixels, width: width, row: height - 2))
  }

  /// How wide the thumbnail is that the page's edge colours are read from, in points.
  static let edgeSampleWidth: CGFloat = 48

  /// The colour most of two rows of RGBX pixels show, from `row` (the top row first): the pixels are put in coarse bins
  /// and the fullest bin's average is the answer, so a line of text or an icon along the edge doesn't tint it.
  static func edgeColor(_ pixels: [UInt8], width: Int, row: Int) -> [Double] {
    var bins: [Int: (count: Int, red: Int, green: Int, blue: Int)] = [:]
    for y in row..<(row + 2) {
      for x in 0..<width {
        let at = (y * width + x) * 4
        let (red, green, blue) = (Int(pixels[at]), Int(pixels[at + 1]), Int(pixels[at + 2]))
        let key = (red >> 4) << 8 | (green >> 4) << 4 | blue >> 4
        let bin = bins[key] ?? (0, 0, 0, 0)
        bins[key] = (bin.count + 1, bin.red + red, bin.green + green, bin.blue + blue)
      }
    }
    guard let fullest = bins.values.max(by: { $0.count < $1.count }) else { return [255, 255, 255] }
    let count = Double(fullest.count)
    return [Double(fullest.red) / count, Double(fullest.green) / count, Double(fullest.blue) / count]
  }

  /// WebKit draws on the main thread; the resize, JPEG encoding and file write run in the background. A suspended
  /// (hidden) page resolves nil: WebKit may not have drawn it.
  public func snapshot() async throws -> String? {
    try await withCheckedThrowingContinuation { continuation in
      snapshot { continuation.resume(with: $0) }
    }
  }

  func snapshot(_ done: @escaping (Result<String?, Error>) -> Void) {
    guard !isSuspended, bounds.width > 0, bounds.height > 0, webView.url != nil else {
      done(.success(nil))
      return
    }
    let configuration = WKSnapshotConfiguration()
    configuration.rect = webView.bounds
    webView.takeSnapshot(with: configuration) { [weak self, weak page = webView] image, error in
      if let error { done(.failure(error)); return }
      guard let image, image.size.width > 0, image.size.height > 0, let directory = BayEngineSnapshots.directory else {
        done(.success(nil))
        return
      }
      DispatchQueue.global(qos: .utility).async {
        let width = min(image.size.width, 640)
        let size = CGSize(width: width, height: image.size.height * width / image.size.width)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let thumbnail = UIGraphicsImageRenderer(size: size, format: format).image { _ in
          image.draw(in: CGRect(origin: .zero, size: size))
        }
        guard let data = thumbnail.jpegData(compressionQuality: 0.75) else {
          DispatchQueue.main.async { done(.success(nil)) }
          return
        }
        let url = directory.appendingPathComponent("\(UUID().uuidString).jpg")
        do {
          try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
          try data.write(to: url, options: .atomic)
        } catch {
          DispatchQueue.main.async { done(.failure(error)) }
          return
        }
        // snapshotURL is only read and swapped on the main thread, so overlapping snapshots can't race.
        DispatchQueue.main.async {
          // Encoding can finish after a Space move. Never replace the new page's picture with the old one.
          guard let self, self.webView === page else {
            try? FileManager.default.removeItem(at: url)
            done(.success(nil))
            return
          }
          if let previous = self.snapshotURL { try? FileManager.default.removeItem(at: previous) }
          self.snapshotURL = url
          done(.success(url.absoluteString))
        }
      }
    }
  }

  func isWebURL(_ url: URL) -> Bool {
    ["http", "https"].contains(url.scheme?.lowercased() ?? "") && url.host?.isEmpty == false
  }

  /// A scheme that belongs to another app: tel:, mailto:, maps, an app's own scheme. Web and data schemes stay here.
  func isExternalURL(_ url: URL) -> Bool {
    guard let scheme = url.scheme?.lowercased(), !scheme.isEmpty else { return false }
    let inPage: Set<String> = ["http", "https", "about", "javascript", "data", "blob", "file", "ws", "wss", "chrome", "chrome-extension"]
    return !inPage.contains(scheme) && scheme.range(of: "^[a-z][a-z0-9+.-]*$", options: .regularExpression) != nil
  }

  /// Asks whether to hand a link to another app, then cancels the page's navigation either way.
  func requestExternal(_ url: URL) {
    let id = UUID().uuidString
    pendingPageRequests[id] = { accepted, _ in
      guard accepted else { return }
      DispatchQueue.main.async { UIApplication.shared.open(url) }
    }
    emitPageRequest(id: id, kind: .external, message: "", defaultValue: nil, externalUrl: url.absoluteString)
  }

  func emitState() {
    endRefreshingWhenLoaded()
    updateHandoff()
    // A tab with no page yet whose navigation became a download (a download link typed into a new tab) says so, so it
    // goes back to the start page instead of keeping the file's address and downloading it again when restored.
    let blank = firstNavigationBecameDownload && webView.backForwardList.currentItem == nil
    emit(.navigation(NavigationState(
      url: blank ? "" : webView.url?.absoluteString ?? "",
      title: blank ? "" : webView.title ?? "",
      progress: blank ? 0 : webView.estimatedProgress,
      isLoading: blank ? false : webView.isLoading,
      canGoBack: webView.canGoBack,
      canGoForward: webView.canGoForward,
      blank: blank
    )))
  }

  public func scrollViewDidScroll(_ scrollView: UIScrollView) {
    if pullToRefreshEnabled && (refreshDrop.showingDrop || (scrollView.isDragging && scrollView.contentOffset.y < 0)) {
      refreshDrop.update(pull: -scrollView.contentOffset.y, refreshing: refreshControl.isRefreshing)
    }
    // Under a finger, or its fling; anything else is the page moving itself (a load, a resize, a jump to an anchor).
    // Ignore the rubber-band return at the bottom, including any inset released by the bar.
    let travel = max(0, scrollView.contentSize.height - scrollView.bounds.height)
    let offset = min(travel, max(0, scrollView.contentOffset.y))
    let moved = scrollView.isTracking || scrollView.isDragging || scrollView.isDecelerating
    onScroll?(PageScroll(offset: offset, delta: moved ? offset - min(travel, seenScrollOffset) : 0, travel: travel, resting: false))
    seenScrollOffset = offset
  }

  public func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
    if !decelerate { scrollRested(scrollView) }
  }

  public func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
    scrollRested(scrollView)
  }

  private func scrollRested(_ scrollView: UIScrollView) {
    let travel = max(0, scrollView.contentSize.height - scrollView.bounds.height)
    onScroll?(PageScroll(offset: min(travel, max(0, scrollView.contentOffset.y)), delta: 0, travel: travel, resting: true))
  }

  /// A field in the page has the keyboard, rather than one of Bay's.
  public var ownsKeyboard: Bool {
    webView.scrollView.subviews.contains(where: \.isFirstResponder)
  }

  public func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
               preferences: WKWebpagePreferences,
               decisionHandler: @escaping (WKNavigationActionPolicy, WKWebpagePreferences) -> Void) {
    // Desktop site (B12) lays the page out as a desktop browser would, wide and shrunk to fit, as Safari's "Request
    // Desktop Website" does; the agent stays the macOS one (`customUserAgent`), which has no "Mobile" token.
    preferences.preferredContentMode = desktopMode ? .desktop : .mobile
    // A link to another app asks first (B5), then stays cancelled here; the web page it came from stays open.
    guard let url = navigationAction.request.url else {
      decisionHandler(.cancel, preferences)
      return
    }
    if navigationAction.navigationType == .linkActivated, url.absoluteString == presentedLink {
      decisionHandler(.cancel, preferences)
      return
    }
    if !isWebURL(url) {
      if navigationAction.targetFrame?.isMainFrame != false, isExternalURL(url) { requestExternal(url) }
      decisionHandler(.cancel, preferences)
      return
    }
    if navigationAction.shouldPerformDownload {
      decisionHandler(isLinkPreview ? .cancel : .download, preferences)
      return
    }
    // Open app links in (C12): a link tapped in the page to another site goes to the app that claims it, when one
    // does; otherwise it loads here. Typed addresses, redirects and links within the site always stay.
    if appLinks == .app, navigationAction.navigationType == .linkActivated, navigationAction.targetFrame?.isMainFrame == true,
       Self.isAnotherSite(url, from: webView.url) {
      var answered = false
      let answer: (Bool) -> Void = { [weak self] opened in
        guard !answered else { return }
        answered = true
        if opened {
          decisionHandler(.cancel, preferences)
        } else if let self {
          self.allowNavigation(navigationAction, to: url, preferences: preferences, decisionHandler: decisionHandler)
        } else {
          decisionHandler(.allow, preferences)
        }
      }
      UIApplication.shared.open(url, options: [.universalLinksOnly: true]) { opened in DispatchQueue.main.async { answer(opened) } }
      DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { answer(false) }
      return
    }
    allowNavigation(navigationAction, to: url, preferences: preferences, decisionHandler: decisionHandler)
  }

  /// The rest of a web navigation's policy: tracking parameters and HTTPS first, then the page's blocking rules.
  func allowNavigation(_ navigationAction: WKNavigationAction, to url: URL, preferences: WKWebpagePreferences,
                               decisionHandler: @escaping (WKNavigationActionPolicy, WKWebpagePreferences) -> Void) {
    if navigationAction.targetFrame?.isMainFrame == true {
      if (navigationAction.request.httpMethod ?? "GET") == "GET" {
        if let clean = BayTracking.clean(url) {
          decisionHandler(.cancel, preferences)
          webView.load(URLRequest(url: clean))
          return
        }
        if let secure = httpsUpgrade(url) {
          decisionHandler(.cancel, preferences)
          upgrade = webView.load(URLRequest(url: secure)).map { ($0, secure) }
          return
        }
      }
      let request = navigationAction.request
      nextRequestSafe = request.httpMethod == "GET" && request.httpBody == nil && request.httpBodyStream == nil
        && navigationAction.navigationType != .formSubmitted && navigationAction.navigationType != .formResubmitted
      if !nextRequestSafe { safeToRetry = false }
      applyContentRules(for: url)
      applyScriptlets(for: url)
    }
    decisionHandler(.allow, preferences)
  }

  /// Attachments and types WebKit can't show become downloads. An HTTP error never does: it is the server's answer
  /// to show as a page, as Safari and Chrome do. A cancelled sign-in's 401, which often has no body and no
  /// Content-Type, would otherwise count as a type WebKit can't show and come back as a refused download.
  public func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse,
               decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
    let http = navigationResponse.response as? HTTPURLResponse
    // No public iOS path status distinguishes a hotspot from an offline network. Only
    // an explicit challenge on this main-frame GET qualifies. Never replay a form.
    if navigationResponse.isForMainFrame, !isLinkPreview, nextRequestSafe, http?.statusCode == 511,
       let url = http?.url?.absoluteString, networkSignIn(url: url, code: "HTTP_511", captive: false) {
      decisionHandler(.cancel)
      emit(.failure(NavigationFailure(url: url, code: "HTTP_511", message: "HTTP 511")))
      return
    }
    if navigationResponse.isForMainFrame && navigationResponse.canShowMIMEType {
      // The generated viewer can appear a frame after the main response, especially on a slow image.
      let image = navigationResponse.response.mimeType?.lowercased().hasPrefix("image/") == true
      webView.underPageBackgroundColor = image ? UIColor(white: 36 / 255, alpha: 1) : nil
    }
    if let status = http?.statusCode, status >= 400 {
      decisionHandler(.allow)
      return
    }
    let disposition = http?.value(forHTTPHeaderField: "Content-Disposition") ?? ""
    let attachment = disposition.trimmingCharacters(in: .whitespaces).lowercased().hasPrefix("attachment")
    let downloads = attachment || !navigationResponse.canShowMIMEType
    decisionHandler(downloads ? (isLinkPreview ? .cancel : .download) : .allow)
  }

  public func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
    BayDownloads.shared.track(download, url: navigationAction.request.url, profile: profile, isPrivate: isPrivate, webView: webView)
    navigationBecameDownload()
  }

  public func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
    BayDownloads.shared.track(download, url: navigationResponse.response.url, profile: profile, isPrivate: isPrivate, webView: webView)
    navigationBecameDownload()
  }

  /// The navigation never finishes as a page: the view stays on the page it started from, or none.
  func navigationBecameDownload() {
    emit(.activityChanged)
    if webView.backForwardList.currentItem == nil { firstNavigationBecameDownload = true }
    emitState()
  }

  func httpsUpgrade(_ url: URL) -> URL? {
    guard url.scheme?.lowercased() == "http", let host = url.host?.lowercased(), !BayHTTPS.isLocal(host),
          !BayHTTPS.httpOnlyHosts.contains(host) else { return nil }
    if upgrade?.url.host?.lowercased() == host {
      // The HTTPS page redirected back to HTTP: the site doesn't serve HTTPS properly, so keep HTTP.
      BayHTTPS.httpOnlyHosts.insert(host)
      return nil
    }
    var components = URLComponents(url: url, resolvingAgainstBaseURL: false)
    components?.scheme = "https"
    if components?.port == 80 { components?.port = nil }
    return components?.url
  }

  /// Falls back to HTTP when an upgraded HTTPS load can't connect; returns true when it did.
  private func fallBackToHTTP(_ navigation: WKNavigation?, after error: NSError) -> Bool {
    guard let upgrade, navigation === upgrade.navigation else { return false }
    self.upgrade = nil
    let failing = (error.userInfo[NSURLErrorFailingURLErrorKey] as? URL) ?? webView.url
    let insecureErrors = [NSURLErrorSecureConnectionFailed, NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateUntrusted,
                          NSURLErrorServerCertificateHasUnknownRoot, NSURLErrorServerCertificateNotYetValid, NSURLErrorCannotConnectToHost,
                          NSURLErrorTimedOut, NSURLErrorNetworkConnectionLost]
    guard let failing, failing == upgrade.url, let host = failing.host?.lowercased(),
          insecureErrors.contains(error.code) else { return false }
    BayHTTPS.httpOnlyHosts.insert(host)
    var components = URLComponents(url: failing, resolvingAgainstBaseURL: false)
    components?.scheme = "http"
    guard let insecure = components?.url else { return false }
    webView.load(URLRequest(url: insecure))
    return true
  }

  public func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
               for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
    if navigationAction.targetFrame == nil, let url = navigationAction.request.url {
      if url.absoluteString == presentedLink { return nil }
      if isWebURL(url) {
        // New windows (B19): a real tab, in this view's own session, that keeps this page as its opener. Loading it
        // here replaced the opener's page, which is how popup sign-ins lost it.
        emit(.newWindow(url: url.absoluteString, isPrivate: isPrivate, directLink: navigationAction.navigationType == .linkActivated))
      } else if isExternalURL(url) {
        requestExternal(url)
      }
    }
    return nil
  }

  // Links: WebKit's context-menu delegate covers every frame and shadow DOM, so Bay's link menu fires for iframe
  // links too (Android's hit test already covers them). Bay's own link sheet is the one design; the native menu is
  // suppressed with an empty configuration after emitting onLinkPress. Text selection outside links is untouched.
  public func webView(_ webView: WKWebView, contextMenuConfigurationForElement elementInfo: WKContextMenuElementInfo,
               completionHandler: @escaping (UIContextMenuConfiguration?) -> Void) {
    guard let linkURL = elementInfo.linkURL, isWebURL(linkURL) else {
      // A bare image (B13): when the page's watcher reported this same press a moment ago, the menu is Bay's own and
      // WebKit's default image menu is kept down. Otherwise (text selection, or the watcher missed it) WebKit's
      // default handling stays (selection, image menu).
      if imageMenuReady, let pressed = imagePressAt, Date().timeIntervalSince(pressed) < 3 {
        completionHandler(UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in UIMenu(children: []) })
      } else {
        completionHandler(nil)
      }
      return
    }
    let address = linkURL.absoluteString
    emit(.linkPress(LinkPress(url: address, title: address, x: nil, y: nil, image: false)))
    // The shared sheet is the menu, so the native one is empty rather than default.
    completionHandler(UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in UIMenu(children: []) })
  }

  public func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
    if webView === self.webView, fallBackToHTTP(navigation, after: error as NSError) { return }
    emitError(error)
  }

  public func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
    emitError(error)
  }

  /// A finished load is worth keeping: history, scroll position and form text go to the tab's state file (B6).
  public func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    guard webView === self.webView else { return }
    saveState()
  }

  public func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
    guard webView === self.webView, navigation !== recoveryNavigation else { return }
    if navigation !== upgrade?.navigation { upgrade = nil }
    cancelRecovery()
  }

  /// A new page: nothing blocked on it yet (C2).
  public func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
    guard webView === self.webView else { return }
    upgrade = nil
    frames.removeAll()
    safeToRetry = nextRequestSafe
    if let navigation { verifyDraw(navigation) }
    emit(.activityChanged)
    blockedRequests = []
    emit(.blockedCount(0))
  }

  func emitError(_ error: Error) {
    endRefresh()
    let nativeError = error as NSError
    guard recoveryToken == nil, !needsReload, !deferredLoss, nativeError.code != NSURLErrorCancelled else { return }
    // 102: the response became a download. 204: a media file is playing in its own document. Neither is a failure.
    if nativeError.domain == "WebKitErrorDomain" && [102, 204].contains(nativeError.code) { return }
    emit(.failure(NavigationFailure(
      url: ((nativeError.userInfo[NSURLErrorFailingURLErrorKey] as? URL) ?? webView.url)?.absoluteString ?? "",
      code: "\(nativeError.domain):\(nativeError.code)",
      message: nativeError.localizedDescription
    )))
  }

  // MARK: Document activity

  /// Only flags from Bay's isolated world cross the bridge. Each frame owns its
  /// report, so an idle child frame cannot clear an edit in another document.
  struct Activity: OptionSet {
    let rawValue: Int
    static let draft = Activity(rawValue: 1)
    static let transfer = Activity(rawValue: 2)
    static let call = Activity(rawValue: 4)
    static let pip = Activity(rawValue: 8)
    static let media = Activity(rawValue: 16)
  }

  var frames: [String: Activity] = [:]
  public var hasDraft: Bool { frames.values.contains { $0.contains(.draft) } }
  public var hasTransfer: Bool { frames.values.contains { $0.contains(.transfer) } || BayDownloads.shared.hasTransfer(in: webView) }
  public var hasCall: Bool {
    webView.cameraCaptureState != .none || webView.microphoneCaptureState != .none || frames.values.contains { $0.contains(.call) }
  }
  public var hasPlayingMedia: Bool { frames.values.contains { $0.contains(.media) } }
  public var hasPictureInPicture: Bool { frames.values.contains { $0.contains(.pip) } }

  func reportActivity(_ message: WKScriptMessage) {
    guard message.webView === webView, let report = message.body as? [String: Any],
          let frame = report["frame"] as? String else { return }
    var flags: Activity = []
    if report["draft"] as? Bool == true { flags.insert(.draft) }
    if report["transfer"] as? Bool == true { flags.insert(.transfer) }
    if report["call"] as? Bool == true { flags.insert(.call) }
    if report["pip"] as? Bool == true { flags.insert(.pip) }
    if report["media"] as? Bool == true { flags.insert(.media) }
    if report["submit"] as? Bool == true { safeToRetry = false }
    guard frames[frame, default: []] != flags else { return }
    frames[frame] = flags.isEmpty ? nil : flags
    emit(.activityChanged)
  }
}

/// Holds the view weakly: WebKit's user content controller keeps its message handlers alive.
final class BayPageMessageProxy: NSObject, WKScriptMessageHandler {
  weak var view: EngineView?

  init(view: EngineView) {
    self.view = view
  }

  func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
    view?.receive(message)
  }
}
