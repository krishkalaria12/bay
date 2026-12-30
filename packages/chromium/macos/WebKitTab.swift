import AppKit
import CryptoKit
import WebKit

protocol WebKitTabDelegate: AnyObject {
  func webKitTab(_ tab: WebKitTab, event name: String, payload: [String: Any])
}

final class BayWKWebView: WKWebView {
  var onFocus: (() -> Void)?
  var contextLink: URL?

  @objc private func openLinkInPeek(_ sender: NSMenuItem) {
    guard let url = sender.representedObject as? URL else { return }
    WebKitHub.shared.owner(of: self)?.openLinkInPeek(url)
  }
  var mediaFrames: [String: WKFrameInfo] = [:]
  var playingFrames = Set<String>()
  var nowPlayingFrame: String?
  var nowPlaying: [String: Any]?
  var pictureInPictureFrame: String?
  var captureOrigins: [String: Set<String>] = [:]

  override init(frame: CGRect, configuration: WKWebViewConfiguration) {
    super.init(frame: frame, configuration: configuration)
    if WebKitHub.silenced { mutePageAudio() }
  }

  required init?(coder: NSCoder) {
    super.init(coder: coder)
  }

  private func mutePageAudio() {
    let setPageMuted = NSSelectorFromString("_setPageMuted:")
    guard responds(to: setPageMuted) else { return NSLog("[webkit] page audio can't be muted in background mode") }
    typealias SetPageMuted = @convention(c) (AnyObject, Selector, UInt) -> Void
    let audioMuted: UInt = 1
    unsafeBitCast(method(for: setPageMuted), to: SetPageMuted.self)(self, setPageMuted, audioMuted)
  }

  func stopCapture(_ kind: String) {
    if kind == "camera" { setCameraCaptureState(.none, completionHandler: nil) }
    if kind == "microphone" { setMicrophoneCaptureState(.none, completionHandler: nil) }
  }

  override func becomeFirstResponder() -> Bool {
    let became = super.becomeFirstResponder()
    if became { onFocus?() }
    return became
  }

  // The app's menu shortcuts go to the menu before the page: a streaming player takes its own keys whatever the
  // modifiers (Netflix's S skips the intro, its F goes full screen), and WebKit hands the menu only the keys a page let
  // through, so ⌘S never reached Bay there. Text editing keeps its keys (copy, paste, select all, undo), and so
  // do arrows and the other function keys, which move the caret in a field.
  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    if event.type == .keyDown, Self.isAppShortcut(event), let responder = window?.firstResponder as? NSView, responder.isDescendant(of: self),
       NSApp.mainMenu?.performKeyEquivalent(with: event) == true {
      return true
    }
    return super.performKeyEquivalent(with: event)
  }

  static func isAppShortcut(_ event: NSEvent) -> Bool {
    let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
    if mods.contains(.control) { return event.keyCode == 48 }  // ⌃Tab, ⌃⇧Tab
    guard mods.contains(.command), let key = event.charactersIgnoringModifiers?.lowercased(), let scalar = key.unicodeScalars.first,
      key.unicodeScalars.count == 1
    else { return false }
    let printable = scalar.value > 0x20 && scalar.value != 0x7f && !(0xF700...0xF8FF).contains(scalar.value)
    return printable && !["a", "c", "v", "x", "z"].contains(key)
  }

  override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
    super.willOpenMenu(menu, with: event)
    if WebKitHub.background {
      NSLog("[webkit] context menu (background mode, not shown): %@", menu.items.map(\.title).joined(separator: ", "))
      menu.removeAllItems()
      return
    }
    if let contextLink, let index = menu.items.firstIndex(where: { $0.identifier?.rawValue == "WKMenuItemIdentifierOpenLinkInNewWindow" }) {
      let peek = NSMenuItem(title: "Open Link in Peek", action: #selector(openLinkInPeek(_:)), keyEquivalent: "")
      peek.representedObject = contextLink
      peek.target = self
      menu.insertItem(peek, at: index + 1)
    }
    contextLink = nil
    let renames = [
      "WKMenuItemIdentifierOpenLinkInNewWindow": "Open Link in New Tab",
      "WKMenuItemIdentifierOpenImageInNewWindow": "Open Image in New Tab",
      "WKMenuItemIdentifierOpenMediaInNewWindow": "Open Video in New Tab",
      "WKMenuItemIdentifierOpenFrameInNewWindow": "Open Frame in New Tab",
    ]
    for item in menu.items {
      if let id = item.identifier?.rawValue, let title = renames[id] { item.title = title }
    }
  }
}

final class WebKitTab: NSView, WKNavigationDelegate, WKUIDelegate {
  static let zoomLevels: [Double] = [0.25, 0.333, 0.5, 0.667, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5]

  weak var delegate: WebKitTabDelegate?
  var profile = ""
  var initialURL: String?
  var adoptId: String?
  var transferKey: String?
  var visible = true {
    didSet {
      if !visible { leaveFullscreen() }
      userSightChanged()
      updateHidden()
    }
  }
  // Whether the video goes into Picture in Picture once the user leaves the page (TabPageCard: the setting, the site, and
  // whether the page plays audio).
  var autoPictureInPicture = false
  private var seenByUser = true
  private var autoPictureInPictureActive = false
  private var inPictureInPicture = false
  private var sightObserver: NSObjectProtocol?
  var warm = false { didSet { updateHidden() } }
  var pageBackgroundColor: NSColor? { didSet { if let color = pageBackgroundColor { webView?.underPageBackgroundColor = color } } }
  let browserId = WebKitHub.shared.nextBrowserId()

  private(set) var webView: BayWKWebView?
  private var observations: [NSKeyValueObservation] = []
  private var started = false
  private var closed = false
  private var navigationQueued = false
  private var networkAuthenticationURL: URL?
  // The app asks for the tab's page again once its view mounts (ContentCard's navigation effect): the page this view
  // was created with, or the one a transfer brought, isn't loaded twice (as NNCoreWebView loadURL:).
  private var transferredURL: String?
  private var createdURL: String?
  private var createdAt: CFTimeInterval = 0
  private var pendingLoad: (url: String, userInitiated: Bool)?
  private var mediaFrames: [String: WKFrameInfo] {
    get { webView?.mediaFrames ?? [:] }
    set { webView?.mediaFrames = newValue }
  }
  private var playingFrames: Set<String> {
    get { webView?.playingFrames ?? [] }
    set { webView?.playingFrames = newValue }
  }
  private var nowPlayingFrame: String? {
    get { webView?.nowPlayingFrame }
    set { webView?.nowPlayingFrame = newValue }
  }
  private var nowPlaying: [String: Any]? {
    get { webView?.nowPlaying }
    set { webView?.nowPlaying = newValue }
  }
  private var pictureInPictureFrame: String? {
    get { webView?.pictureInPictureFrame }
    set { webView?.pictureInPictureFrame = newValue }
  }
  private var muted = false
  private var errorURL: URL?
  private var showingError = false
  private var warningNavigation: WKNavigation?
  private var pendingGet: URL?
  private var committedGet: URL?
  private var findText = ""
  private var findCount = 0
  private var findActive = 0
  private weak var fullscreenHidden: NSWindow?
  private var fullscreenKeyObserver: NSObjectProtocol?

  override var isFlipped: Bool { true }

  override func setFrameSize(_ newSize: NSSize) {
    super.setFrameSize(newSize)
    // Not while the web view is in WebKit's full-screen window: the page shrank to the card's size there.
    if let view = webView, view.superview === self { view.frame = bounds }
  }

  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    stopWatchingSight()
    guard let window else { return }
    sightObserver = NotificationCenter.default.addObserver(forName: Notification.Name("NNCoreWindowSeenDidChange"), object: window, queue: .main) {
      [weak self] _ in self?.userSightChanged()
    }
    userSightChanged()
  }

  private func stopWatchingSight() {
    if let observer = sightObserver { NotificationCenter.default.removeObserver(observer) }
    sightObserver = nil
  }

  // As a Chromium page's (NNCoreWebView seenByUser): the app shows the page, and the user sees its window.
  private func userSightChanged() {
    let seen = visible && NNChromeWindowHost.userSees(window)
    guard seen != seenByUser else { return }
    seenByUser = seen
    updateAutoPictureInPicture()
  }

  // Only return a window this departure opened. Manual and scroll windows have their own lifetimes.
  private func updateAutoPictureInPicture() {
    let playingVideo = nowPlaying?["hasVideo"] as? Bool == true && nowPlaying?["playbackState"] as? String == "playing"
    if !seenByUser, autoPictureInPicture, playingVideo, !inPictureInPicture {
      autoPictureInPictureActive = true
      setPictureInPicture(true) { [weak self] ok in
        guard let self else { return }
        guard ok else { self.autoPictureInPictureActive = false; return }
        guard self.seenByUser, self.autoPictureInPictureActive else { return }
        self.autoPictureInPictureActive = false
        self.setPictureInPicture(false) { _ in }
      }
    } else if seenByUser, autoPictureInPictureActive {
      autoPictureInPictureActive = false
      setPictureInPicture(false) { _ in }
    }
  }

  private func emit(_ name: String, _ payload: [String: Any] = [:]) {
    delegate?.webKitTab(self, event: name, payload: payload)
  }

  func start() {
    guard !started else { return }
    started = true
    begin()
  }

  private func begin() {
    guard !closed else { return }
    WebKitContentRules.shared.start()
    if let key = transferKey {
      let handedOver = WebKitHub.shared.isPrepared(key) ? WebKitHub.shared.liveTab(key).flatMap { $0 === self ? nil : $0.relinquish() } : nil
      let parked = WebKitHub.shared.claimParked(key) as? BayWKWebView
      WebKitHub.shared.noteLive(self, key: key)
      if let view = handedOver ?? parked {
        if let parked, parked !== view { WebKitHub.close(parked) }
        attach(view)
        transferredURL = view.url?.absoluteString
        emitEverything()
        return
      }
    }
    if let id = adoptId, id.hasPrefix("webkit:"), let offered = WebKitHub.shared.claimOffered(id) as? BayWKWebView {
      attach(offered)
      transferredURL = offered.url?.absoluteString
      emitEverything()
      return
    }
    let created = BayWKWebView(frame: bounds, configuration: WebKitHub.shared.configuration(profile: profile))
    attach(created)
    emit("ready", ["browserId": Int(browserId), "tabId": 0])
    if let pending = pendingLoad {
      pendingLoad = nil
      return loadURL(pending.url, userInitiated: pending.userInitiated)
    }
    guard let url = initialURL, !url.isEmpty else { return }
    loadURL(url, userInitiated: false)
    createdURL = url
    createdAt = CACurrentMediaTime()
  }

  static func samePage(_ a: String, _ b: String) -> Bool {
    let strip = { (url: String) in url.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? url }
    return strip(a) == strip(b)
  }

  func relinquish() -> BayWKWebView? {
    guard !closed, let view = webView else { return nil }
    closed = true
    observations = []
    showWindowAfterFullscreen()
    WebKitHub.shared.dropPermissions(browserId: browserId)
    if let key = transferKey { WebKitHub.shared.forgetLive(self, key: key) }
    webView = nil
    view.onFocus = nil
    WebKitHub.shared.unregister(view)
    view.navigationDelegate = nil
    view.uiDelegate = nil
    view.removeFromSuperview()
    return view
  }

  private func emitEverything() {
    emit("ready", ["browserId": Int(browserId), "tabId": 0])
    queueNavigation()
    emit("progress", ["progress": webView?.estimatedProgress ?? 0])
    emitSecurity()
    emitZoom()
  }

  private func attach(_ view: BayWKWebView) {
    webView = view
    WebKitHub.shared.register(view, tab: self)
    view.navigationDelegate = self
    view.uiDelegate = self
    view.allowsBackForwardNavigationGestures = true
    view.allowsMagnification = true
    view.isInspectable = WebKitHub.inspectable && !WebKitHub.isPrivate(profile)
    if let color = pageBackgroundColor { view.underPageBackgroundColor = color }
    view.onFocus = { [weak self] in self?.emit("focus") }
    view.frame = bounds
    view.autoresizingMask = [.width, .height]
    addSubview(view)
    updateHidden()
    observe(view)
    WebKitHub.shared.reconcileCapture(view, profile: profile)
  }

  private func observe(_ view: WKWebView) {
    let navigation: (WKWebView) -> Void = { [weak self] _ in self?.queueNavigation() }
    observations = [
      view.observe(\.url) { _, _ in navigation(view) },
      view.observe(\.title) { _, _ in navigation(view) },
      view.observe(\.canGoBack) { _, _ in navigation(view) },
      view.observe(\.canGoForward) { _, _ in navigation(view) },
      view.observe(\.isLoading) { _, _ in navigation(view) },
      view.observe(\.themeColor) { _, _ in navigation(view) },
      view.observe(\.estimatedProgress) { [weak self] v, _ in self?.emit("progress", ["progress": v.estimatedProgress]) },
      view.observe(\.hasOnlySecureContent) { [weak self] _, _ in self?.emitSecurity() },
      view.observe(\.serverTrust) { [weak self] _, _ in self?.emitSecurity() },
      view.observe(\.cameraCaptureState) { [weak self] _, _ in self?.emitMediaAccess() },
      view.observe(\.microphoneCaptureState) { [weak self] _, _ in self?.emitMediaAccess() },
      view.observe(\.magnification) { [weak self] _, _ in self?.emitZoom() },
      view.observe(\.fullscreenState) { [weak self] v, _ in self?.fullscreenChanged(v.fullscreenState) },
    ]
  }

  // A page's element full screen: WebKit moves the web view into a window of its own, on a Space of its own, and leaves
  // a "Click to Exit Full Screen" placeholder in the tab. A Chromium page takes its window into full screen instead
  // (NNWindowFullScreen), so nothing of Bay stays behind: the window this page came from is taken off the screen once
  // the page fills it, and put back once the page has left, so the way back lands on it. Off the screen, not transparent:
  // a transparent window stayed on its desktop and became key when the user swiped there, which took the page out of
  // full screen. Showing the window again (a link opened from another app) or another tab in it takes the page out,
  // as it does a Chromium page. A window in full screen itself stays: taking it off the screen would end its Space.
  private func fullscreenChanged(_ state: WKWebView.FullscreenState) {
    switch state {
    case .inFullscreen: hideWindowForFullscreen()
    // Not as the page starts leaving: put back during the transition, the window joined the full-screen Space and
    // took the screen's size.
    case .notInFullscreen:
      showWindowAfterFullscreen()
      // WebKit leaves the web view out of any window when full screen ends some ways (closing its media
      // presentations did): it comes back to the tab. Either way at the card's size now, which may have changed.
      if let view = webView {
        if view.superview == nil { addSubview(view) }
        if view.superview === self { view.frame = bounds }
      }
      updateHidden()
    default: break
    }
  }

  private func hideWindowForFullscreen() {
    guard fullscreenHidden == nil, let window, !window.styleMask.contains(.fullScreen), let view = webView, view.window !== window
    else { return }
    fullscreenHidden = window
    window.orderOut(nil)
    fullscreenKeyObserver = NotificationCenter.default.addObserver(
      forName: NSWindow.didBecomeKeyNotification, object: window, queue: .main
    ) { [weak self] _ in self?.leaveFullscreen() }
  }

  private func showWindowAfterFullscreen() {
    if let observer = fullscreenKeyObserver { NotificationCenter.default.removeObserver(observer) }
    fullscreenKeyObserver = nil
    guard let window = fullscreenHidden else { return }
    fullscreenHidden = nil
    window.orderFront(nil)
  }

  // As the page itself leaves: WebKit puts the web view back in the tab (closeAllMediaPresentations left it out).
  private func leaveFullscreen() {
    guard let view = webView, view.fullscreenState == .inFullscreen else { return }
    view.evaluateJavaScript("document.fullscreenElement && document.exitFullscreen()", in: nil, in: WebKitHub.world)
  }

  // A warm page (the active tab of a neighbouring space, kept painting for a swipe) paints unseen, at alpha 0, as
  // NNCoreWebView's does: shown, it covered the tab on screen. A web view in WebKit's full-screen window is hidden once
  // back: hiding it there left it stuck at the screen's size, hidden, when the page left full screen.
  private func updateHidden() {
    alphaValue = visible || !warm ? 1 : 0
    guard let view = webView, view.fullscreenState == .notInFullscreen else { return }
    view.isHidden = !(visible || warm)
  }

  func close() {
    guard !closed else { return }
    closed = true
    stopWatchingSight()
    observations = []
    showWindowAfterFullscreen()
    WebKitHub.shared.dropPermissions(browserId: browserId)
    if let key = transferKey { WebKitHub.shared.forgetLive(self, key: key) }
    guard let view = webView else { return }
    webView = nil
    view.onFocus = nil
    if let key = transferKey, WebKitHub.shared.isPrepared(key) {
      WebKitHub.shared.unregister(view)
      view.navigationDelegate = nil
      view.uiDelegate = nil
      view.removeFromSuperview()
      WebKitHub.shared.park(view, key: key)
      return
    }
    WebKitHub.close(view)
  }

  private func queueNavigation() {
    guard !navigationQueued else { return }
    navigationQueued = true
    DispatchQueue.main.async { [weak self] in
      guard let self else { return }
      self.navigationQueued = false
      self.emitNavigation()
    }
  }

  private func emitNavigation() {
    guard let view = webView else { return }
    let theme = view.themeColor.flatMap(Self.hex)
    emit("navigation", [
      "url": (showingError ? errorURL : view.url)?.absoluteString ?? "",
      "committedUrl": showingError ? "" : (view.backForwardList.currentItem?.url.absoluteString ?? ""),
      "title": showingError ? "Can’t open this page" : (view.title ?? ""),
      "canGoBack": view.canGoBack,
      "canGoForward": view.canGoForward,
      "isLoading": view.isLoading,
      "networkAuthentication": networkAuthenticationURL != nil && networkAuthenticationURL == view.url && !showingError,
      "themeColor": theme ?? NSNull(),
      "themeColorSource": theme == nil ? NSNull() : "meta",
    ])
  }

  static func hex(_ color: NSColor) -> String? {
    guard let rgb = color.usingColorSpace(.sRGB) else { return nil }
    let r = Int((rgb.redComponent * 255).rounded()), g = Int((rgb.greenComponent * 255).rounded()), b = Int((rgb.blueComponent * 255).rounded())
    return String(format: "#%02X%02X%02X", max(0, min(255, r)), max(0, min(255, g)), max(0, min(255, b)))
  }

  private func emitMediaAccess() {
    guard let view = webView else { return }
    emit("mediaAccess", [
      "camera": view.cameraCaptureState == .active, "microphone": view.microphoneCaptureState == .active, "screen": false,
    ])
  }

  func loadURL(_ url: String, userInitiated: Bool) {
    let transferred = transferredURL
    transferredURL = nil
    let created = createdURL
    createdURL = nil
    if let transferred, webView != nil, Self.samePage(url, transferred) { return }
    if url == created && CACurrentMediaTime() - createdAt < 2 { return }
    guard let view = webView else {
      if !closed && !started { pendingLoad = (url, userInitiated) }
      return
    }
    guard let target = URL(string: url) else { return }
    showingError = false
    if target.isFileURL {
      view.loadFileURL(target, allowingReadAccessTo: target.deletingLastPathComponent())
    } else {
      view.load(URLRequest(url: target))
    }
  }

  func goBack() { webView?.goBack() }
  func goForward() { webView?.goForward() }

  func go(toHistoryOffset offset: Int) {
    guard let view = webView, let item = view.backForwardList.item(at: offset) else { return }
    view.go(to: item)
  }

  func reload() {
    if showingError, let url = errorURL { return loadURL(url.absoluteString, userInitiated: true) }
    webView?.reload()
  }

  func reloadIgnoringCache() {
    if showingError, let url = errorURL { return loadURL(url.absoluteString, userInitiated: true) }
    webView?.reloadFromOrigin()
  }

  func stopLoading() { webView?.stopLoading() }

  func focusPage() {
    guard let view = webView else { return }
    window?.makeFirstResponder(view)
  }

  func setMuted(_ on: Bool) {
    muted = on
    let code = muteScript
    runInWorld(code)
    for frame in mediaFrames.values where !frame.isMainFrame { runInWorld(code, frame: frame) }
  }

  private var muteScript: String { "window.__bay && window.__bay.mute(\(muted ? "true" : "false"))" }

  var origin: String? {
    guard let url = webView?.url, let scheme = url.scheme?.lowercased(), let host = url.host, scheme == "http" || scheme == "https" else { return nil }
    return "\(scheme)://\(host.lowercased())" + (url.port.map { ":\($0)" } ?? "")
  }


  private func runInWorld(_ code: String, frame: WKFrameInfo? = nil, completion: ((Any?) -> Void)? = nil) {
    guard let view = webView else {
      completion?(nil)
      return
    }
    view.evaluateJavaScript(code, in: frame, in: WebKitHub.world) { result in
      if case .success(let value) = result { completion?(value) } else { completion?(nil) }
    }
  }

  private var host: String { webView?.url?.host?.lowercased() ?? "" }

  func zoomStep(_ direction: Int) {
    guard let view = webView else { return }
    let current = view.pageZoom
    var next = 1.0
    if direction > 0 { next = Self.zoomLevels.first { $0 > current + 0.001 } ?? current }
    if direction < 0 { next = Self.zoomLevels.last { $0 < current - 0.001 } ?? current }
    setZoom(next)
  }

  func setZoom(_ zoom: Double) {
    guard let view = webView else { return }
    view.pageZoom = zoom
    if !host.isEmpty { WebKitHub.shared.setZoom(zoom, profile: profile, host: host) }
    emitZoom()
  }

  private func emitZoom() {
    guard let view = webView else { return }
    emit("zoom", ["zoom": view.pageZoom, "host": host, "isDefault": abs(view.pageZoom - 1) < 0.001, "pinchScale": view.magnification])
  }

  func find(_ text: String, forward: Bool, findNext: Bool) {
    guard let view = webView else { return }
    if text.isEmpty {
      findText = ""
      return emit("find", ["count": 0, "active": 0, "final": true])
    }
    let fresh = text != findText
    findText = text
    let configuration = WKFindConfiguration()
    configuration.backwards = !forward
    configuration.caseSensitive = false
    configuration.wraps = true
    let quoted = Self.jsString(text)
    runInWorld("window.__bay ? window.__bay.count(\(quoted)) : 0") { [weak self] value in
      guard let self, self.findText == text else { return }
      self.findCount = (value as? NSNumber)?.intValue ?? 0
      view.find(text, configuration: configuration) { [weak self] result in
        guard let self, self.findText == text else { return }
        if !result.matchFound {
          self.findActive = 0
        } else if fresh || self.findActive == 0 {
          self.findActive = 1
        } else if findNext && self.findCount > 0 {
          self.findActive = forward ? self.findActive % self.findCount + 1 : (self.findActive + self.findCount - 2) % self.findCount + 1
        }
        let count = result.matchFound ? max(self.findCount, 1) : 0
        self.emit("find", ["count": count, "active": min(self.findActive, count), "final": true])
      }
    }
  }

  func stopFinding(_ clearSelection: Bool) {
    findText = ""
    findActive = 0
    if clearSelection { runInWorld("getSelection().removeAllRanges()") }
  }

  static func jsString(_ text: String) -> String {
    guard let data = try? JSONSerialization.data(withJSONObject: [text]), let json = String(data: data, encoding: .utf8) else { return "\"\"" }
    return String(json.dropFirst().dropLast())
  }

  func print() {
    guard let view = webView, let window else { return }
    if WebKitHub.background { return NSLog("[webkit] print panel (background mode, not shown)") }
    let operation = view.printOperation(with: NSPrintInfo.shared)
    operation.view?.frame = view.bounds
    operation.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
  }

  func runPageCommand(_ name: String) {
    if name == "systemPrint" { print() }
  }

  func executeJavaScript(_ code: String) {
    webView?.evaluateJavaScript(code, in: nil, in: .page) { _ in }
  }

  func evaluate(_ code: String, completion: @escaping (String?) -> Void) {
    guard let view = webView else { return completion(nil) }
    let body = "return await new Promise((resolve) => { const bayHistoryIndex = \(view.backForwardList.backList.count); const post = (kind, json) => { if (kind === \"result\") return resolve(json); try { window.webkit.messageHandlers.bay.postMessage({ kind, data: JSON.parse(json), frame: \"\" }); } catch (e) {} }; setTimeout(() => resolve(null), 3000); try {\n\(code)\n} catch (e) { resolve(null); } });"
    view.callAsyncJavaScript(body, arguments: [:], in: nil, in: WebKitHub.world) { result in
      if case .success(let value) = result { completion(value as? String) } else { completion(nil) }
    }
  }

  func capturePicture(_ scale: Double, completion: @escaping ([String: Any]?) -> Void) {
    guard let view = webView, let window, !view.isHidden else { return completion(nil) }
    let inWindow = convert(bounds, to: nil)
    let top = window.contentView?.frame.height ?? 0
    let frame: [Double] = [inWindow.minX, top - inWindow.maxY, inWindow.width, inWindow.height]
    let configuration = WKSnapshotConfiguration()
    configuration.snapshotWidth = NSNumber(value: Double(view.bounds.width) * max(0.1, min(scale, 2)))
    view.takeSnapshot(with: configuration) { image, _ in
      guard let image, let tiff = image.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff),
        let jpeg = bitmap.representation(using: .jpeg, properties: [.compressionFactor: scale < 0.5 ? 0.55 : 0.75])
      else { return completion(nil) }
      completion(["data": jpeg.base64EncodedString(), "frame": frame])
    }
  }

  func captureScreenshot(_ completion: @escaping (String?) -> Void) {
    guard let view = webView, !view.isHidden else { return completion(nil) }
    view.takeSnapshot(with: nil) { image, _ in
      guard let image, let tiff = image.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff),
        let png = bitmap.representation(using: .png, properties: [:])
      else { return completion(nil) }
      completion(png.base64EncodedString())
    }
  }

  func navigationEntries() -> [[String: Any]] {
    guard let list = webView?.backForwardList else { return [] }
    let entry = { (item: WKBackForwardListItem, current: Bool) -> [String: Any] in
      ["url": item.url.absoluteString, "title": item.title ?? "", "current": current]
    }
    var entries = list.backList.map { entry($0, false) }
    if let current = list.currentItem { entries.append(entry(current, true)) }
    entries += list.forwardList.map { entry($0, false) }
    return entries
  }

  func downloadFavicon(_ url: String, completion: @escaping ([String: Any]?) -> Void) {
    NNCoreFavicons.fetch(url, profile: profile, name: nil) { completion($0) }
  }

  func mediaCommand(_ action: String, seconds: Double) {
    if action == "parkPreview" {
      webView?.pauseAllMediaPlayback(completionHandler: nil)
      webView?.stopCapture("camera")
      webView?.stopCapture("microphone")
      return
    }
    let frame = nowPlayingFrame.flatMap { mediaFrames[$0] }
    runInWorld("window.__bay && window.__bay.media(\(Self.jsString(action)), \(seconds.isFinite ? seconds : 0))", frame: frame?.isMainFrame == true ? nil : frame)
  }

  // In the frame playing the video, which on many streaming sites is a player's iframe; else the page's.
  func setPictureInPicture(_ on: Bool, completion: @escaping (Bool) -> Void) {
    let code = "window.__bay ? window.__bay.pictureInPicture(\(on ? "true" : "false")) : false"
    let frame = (on ? nowPlayingFrame : pictureInPictureFrame ?? nowPlayingFrame).flatMap { mediaFrames[$0] }
    guard let sub = frame, !sub.isMainFrame else { return runInWorld(code) { completion(Self.isTrue($0)) } }
    runInWorld(code, frame: sub) { [weak self] value in
      let ok = Self.isTrue(value)
      // Entering stops at the first frame that could; leaving goes through the page's frame too.
      if on && ok { return completion(true) }
      guard let self else { return completion(ok) }
      self.runInWorld(code) { completion(ok || Self.isTrue($0)) }
    }
  }

  private static func isTrue(_ value: Any?) -> Bool { (value as? NSNumber)?.boolValue ?? false }

  func securityInfo() -> [String: Any] {
    guard let view = webView, let url = view.url, !showingError else {
      return ["level": "none", "url": webView?.url?.absoluteString ?? "", "origin": NSNull()]
    }
    let scheme = url.scheme?.lowercased() ?? ""
    var origin: Any = NSNull()
    if let host = url.host, scheme == "http" || scheme == "https" {
      origin = "\(scheme)://\(host)" + (url.port.map { ":\($0)" } ?? "")
    }
    var info: [String: Any] = ["url": url.absoluteString, "origin": origin]
    switch scheme {
    case "https":
      info["level"] = view.hasOnlySecureContent ? "secure" : "mixed"
      if let trust = view.serverTrust, let certificate = Self.certificate(trust) { info["certificate"] = certificate }
    case "http": info["level"] = "insecure"
    case "file": info["level"] = "local"
    default: info["level"] = "none"
    }
    return info
  }

  private func emitSecurity() {
    guard webView != nil else { return }
    emit("security", securityInfo())
  }

  static func certificate(_ trust: SecTrust) -> [String: Any]? {
    guard let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate], let leaf = chain.first else { return nil }
    let keys = [kSecOIDX509V1SubjectName, kSecOIDX509V1IssuerName, kSecOIDX509V1ValidityNotBefore, kSecOIDX509V1ValidityNotAfter] as CFArray
    let values = SecCertificateCopyValues(leaf, keys, nil) as? [String: [String: Any]] ?? [:]
    func principal(_ oid: CFString) -> [String: Any] {
      let entries = values[oid as String]?[kSecPropertyKeyValue as String] as? [[String: Any]] ?? []
      func field(_ name: CFString) -> [String] {
        entries.filter { ($0[kSecPropertyKeyLabel as String] as? String) == name as String }.compactMap { $0[kSecPropertyKeyValue as String] as? String }
      }
      let common = field(kSecOIDCommonName).first ?? ""
      return ["commonName": common, "displayName": common, "organizations": field(kSecOIDOrganizationName), "country": field(kSecOIDCountryName).first ?? ""]
    }
    func date(_ oid: CFString) -> Double {
      guard let value = values[oid as String]?[kSecPropertyKeyValue as String] as? NSNumber else { return 0 }
      return (value.doubleValue + Date.timeIntervalBetween1970AndReferenceDate) * 1000
    }
    let der = SecCertificateCopyData(leaf) as Data
    let sha = SHA256.hash(data: der).map { String(format: "%02X", $0) }.joined(separator: " ")
    return [
      "subject": principal(kSecOIDX509V1SubjectName), "issuer": principal(kSecOIDX509V1IssuerName),
      "validFrom": date(kSecOIDX509V1ValidityNotBefore), "validUntil": date(kSecOIDX509V1ValidityNotAfter),
      "sha256": sha, "chainLength": chain.count,
    ]
  }

  func clearSiteData(_ completion: @escaping ([String: Any]) -> Void) {
    guard !host.isEmpty else { return completion(["cookies": false, "storage": false]) }
    WebKitHub.shared.clearSiteData(profile: profile, host: host, completion: completion)
  }

  func pageMessage(_ kind: String, data: Any?, frame: String, frameInfo: WKFrameInfo) {
    let dict = data as? [String: Any]
    let main = frameInfo.isMainFrame
    switch kind {
    case "media":
      guard let dict else { return }
      mediaFrames[frame] = frameInfo
      if (dict["muted"] as? Bool ?? false) != muted { runInWorld(muteScript, frame: main ? nil : frameInfo) }
      if dict["playing"] as? Bool == true { playingFrames.insert(frame) } else { playingFrames.remove(frame) }
      emit("media", ["playing": !playingFrames.isEmpty, "muted": muted])
    case "nowPlaying":
      if let dict, !dict.isEmpty {
        mediaFrames[frame] = frameInfo
        nowPlayingFrame = frame
        nowPlaying = dict
        emit("nowPlaying", ["state": dict])
      } else if nowPlayingFrame == frame || nowPlayingFrame == nil {
        nowPlayingFrame = nil
        nowPlaying = nil
        emit("nowPlaying", ["state": NSNull()])
      }
    case "pip":
      let active = dict?["active"] as? Bool ?? false
      mediaFrames[frame] = frameInfo
      inPictureInPicture = active
      if active { pictureInPictureFrame = frame } else if pictureInPictureFrame == frame { pictureInPictureFrame = nil }
      if !active { autoPictureInPictureActive = false }
      emit("pictureInPicture", ["kind": "video", "active": active])
    case "contextLink":
      webView?.contextLink = (data as? String).flatMap { URL(string: $0) }.flatMap { url in
        ["http", "https"].contains(url.scheme?.lowercased() ?? "") ? url : nil
      }
    case "status":
      emit("status", ["text": data as? String ?? ""])
    case "icons":
      guard main, let urls = dict?["urls"] as? [String], let first = urls.first else { return }
      emit("favicon", ["url": first, "urls": urls])
    case "scroll":
      guard main, let state = dict?["state"] as? String, ["down", "up", "top"].contains(state) else { return }
      emit("pageMessage", ["kind": "scroll", "data": ["state": state]])
    case "capture", "reading", "pageInteractions":
      guard main, let dict else { return }
      emit("pageMessage", ["kind": kind, "data": dict])
    default: break
    }
  }

  func openLinkInPeek(_ url: URL) {
    emit("peekLink", ["url": url.absoluteString, "explicit": true])
  }

  func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
    guard let url = action.request.url else { return decisionHandler(.allow) }
    let scheme = url.scheme?.lowercased() ?? ""
    let webSchemes: Set<String> = ["http", "https", "file", "about", "data", "blob", "javascript", "webkit-pdfjs-viewer"]
    if !webSchemes.contains(scheme) {
      decisionHandler(.cancel)
      let fromMainFrame = action.sourceFrame.isMainFrame || action.targetFrame?.isMainFrame == true
      guard action.navigationType == .linkActivated || fromMainFrame else { return }
      let source = action.sourceFrame.securityOrigin
      let origin = source.host.isEmpty ? nil : "\(source.protocol)://\(source.host)" + (source.port > 0 ? ":\(source.port)" : "")
      if let request = WebKitHub.shared.externalAppRequest(url: url, origin: origin, profile: profile) { emit("externalApp", request) }
      return
    }
    if action.navigationType == .linkActivated, action.buttonNumber == 0, !action.shouldPerformDownload,
       action.modifierFlags.intersection([.shift, .command, .option, .control]) == .shift,
       scheme == "http" || scheme == "https" {
      decisionHandler(.cancel)
      return openLinkInPeek(url)
    }
    if action.navigationType == .linkActivated, action.targetFrame != nil {
      let flags = action.modifierFlags
      if flags.contains(.command) || action.buttonNumber == 2 {
        decisionHandler(.cancel)
        let disposition = flags.contains(.shift) ? "foreground" : "background"
        return emit("openWindow", ["url": url.absoluteString, "disposition": disposition, "userGesture": true])
      }
      if flags.contains(.option) { return decisionHandler(.download) }
    }
    if action.targetFrame?.isMainFrame == true {
      if (scheme == "http" || scheme == "https"),
         NNCoreContentBlocker.webKitBlocksPage(url.absoluteString, method: action.request.httpMethod ?? "GET") {
        decisionHandler(.cancel)
        return showSecurityWarning(webView, url)
      }
      networkAuthenticationURL = nil
      pendingGet = action.request.httpMethod == "GET" && !action.shouldPerformDownload ? url : nil
      committedGet = nil
      WebKitContentRules.shared.apply(to: webView.configuration.userContentController, url: url)
    }
    decisionHandler(action.shouldPerformDownload ? .download : .allow)
  }

  private func showSecurityWarning(_ webView: WKWebView, _ url: URL) {
    // Keep the blocked address for Visit Anyway and Reload. The blank document
    // behind Bay's warning must never load anything from that address.
    createdURL = nil
    errorURL = url
    showingError = true
    warningNavigation = webView.loadHTMLString("", baseURL: nil)
    emit("loadError", ["url": url.absoluteString, "code": -20, "text": "Blocked by Bay", "blockedPage": true])
    queueNavigation()
  }

  func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse, decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
    // WebKit can follow server redirects without another navigation action.
    if response.isForMainFrame, let url = response.response.url,
       url.scheme == "https" || url.scheme == "http",
       NNCoreContentBlocker.webKitBlocksPage(url.absoluteString, method: "GET") {
      decisionHandler(.cancel)
      return showSecurityWarning(webView, url)
    }
    if response.isForMainFrame, let http = response.response as? HTTPURLResponse,
       http.statusCode == 511, http.url?.scheme == "http", pendingGet == http.url {
      networkAuthenticationURL = http.url
    }
    let disposition = (response.response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Disposition")?.lowercased() ?? ""
    let attachment = disposition.hasPrefix("attachment")
    decisionHandler(!response.canShowMIMEType || (attachment && response.isForMainFrame) ? .download : .allow)
  }

  func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
    adoptDownload(download, from: webView)
  }

  func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
    adoptDownload(download, from: webView)
  }

  private func adoptDownload(_ download: WKDownload, from webView: WKWebView) {
    WebKitHub.shared.downloads.adopt(download, profile: profile, webView: webView)
    let url = download.originalRequest?.url?.absoluteString ?? ""
    emit("downloadNavigation", ["url": url, "committedUrl": webView.backForwardList.currentItem?.url.absoluteString ?? "", "skipped": false])
  }

  func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
    committedGet = !showingError && pendingGet == webView.url ? pendingGet : nil
    pendingGet = nil
    if !showingError { errorURL = nil }
    playingFrames.removeAll()
    mediaFrames.removeAll()
    nowPlayingFrame = nil
    nowPlaying = nil
    self.webView?.captureOrigins.removeAll()
    if !host.isEmpty {
      let zoom = WebKitHub.shared.zoom(profile: profile, host: host)
      if abs(webView.pageZoom - zoom) > 0.001 { webView.pageZoom = zoom }
    }
    if muted { setMuted(true) }
    emitZoom()
    emitSecurity()
    queueNavigation()
  }

  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    if muted { setMuted(true) }
    queueNavigation()
  }

  func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
    if navigation !== warningNavigation, showingError, webView.url != errorURL { showingError = false }
    warningNavigation = nil
    emit("status", ["text": ""])
  }

  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
    failed(webView, error)
  }

  func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
    failed(webView, error)
  }

  private func failed(_ webView: WKWebView, _ error: Error) {
    let nsError = error as NSError
    if nsError.code == NSURLErrorCancelled || (nsError.domain == "WebKitErrorDomain" && (nsError.code == 102 || nsError.code == 204)) {
      return queueNavigation()
    }
    let failing = (nsError.userInfo[NSURLErrorFailingURLErrorKey] as? URL) ?? webView.url
    emit("loadError", ["url": failing?.absoluteString ?? "", "code": nsError.code, "text": nsError.localizedDescription])
    guard let failing else { return queueNavigation() }
    errorURL = failing
    showingError = true
    webView.loadHTMLString(Self.errorPage(failing, nsError), baseURL: failing)
  }

  static func errorPage(_ url: URL, _ error: NSError) -> String {
    let escape = { (text: String) in
      text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;").replacingOccurrences(of: ">", with: "&gt;")
    }
    return """
      <!doctype html><html><head><meta charset="utf-8"><meta name="color-scheme" content="light dark"><title>Can’t open this page</title>
      <style>body{font:13px -apple-system,system-ui;display:flex;align-items:center;justify-content:center;height:90vh;margin:0;color:#555}
      @media (prefers-color-scheme: dark){body{color:#bbb;background:#1e1e1e}}main{max-width:460px;text-align:center}
      h1{font-size:20px;font-weight:600;color:CanvasText;margin:0 0 8px}p{margin:4px 0;word-break:break-word}</style></head>
      <body><main><h1>Can’t open this page</h1><p>\(escape(url.host ?? url.absoluteString))</p><p>\(escape(error.localizedDescription))</p></main></body></html>
      """
  }

  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    let retry = committedGet == webView.url ? committedGet?.absoluteString : nil
    emit("crashed", ["status": 0, "reason": "crashed", "code": 0, "retryUrl": retry ?? ""])
  }

  func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction,
               windowFeatures: WKWindowFeatures) -> WKWebView? {
    let child = BayWKWebView(frame: .zero, configuration: configuration)
    let id = WebKitHub.shared.offer(child)
    let flags = action.modifierFlags
    let popup = windowFeatures.width != nil || windowFeatures.height != nil
    let disposition = flags.contains(.command) || action.buttonNumber == 2 ? (flags.contains(.shift) ? "foreground" : "background") : popup ? "popup" : "foreground"
    emit("openWindow", ["url": action.request.url?.absoluteString ?? "", "disposition": disposition, "adoptId": id, "userGesture": true])
    return child
  }

  func webViewDidClose(_ webView: WKWebView) {
    emit("windowClose")
  }

  func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo,
               type: WKMediaCaptureType, decisionHandler: @escaping (WKPermissionDecision) -> Void) {
    let kinds: [String]
    switch type {
    case .camera: kinds = ["camera"]
    case .microphone: kinds = ["microphone"]
    default: kinds = ["camera", "microphone"]
    }
    let originString = "\(origin.protocol)://\(origin.host)" + (origin.port > 0 ? ":\(origin.port)" : "")
    WebKitHub.shared.requestPermission(browserId: browserId, profile: profile, origin: originString, kinds: kinds) { [weak webView] allowed in
      if allowed, let view = webView as? BayWKWebView {
        for kind in kinds { view.captureOrigins[kind, default: []].insert(originString) }
      }
      decisionHandler(allowed ? .grant : .deny)
    }
  }

  func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo,
               completionHandler: @escaping () -> Void) {
    guard let window, !WebKitHub.background else { return completionHandler() }
    let alert = NSAlert()
    alert.messageText = Self.sheetTitle(frame)
    alert.informativeText = message
    alert.addButton(withTitle: "OK")
    alert.beginSheetModal(for: window) { _ in completionHandler() }
  }

  func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo,
               completionHandler: @escaping (Bool) -> Void) {
    guard let window, !WebKitHub.background else { return completionHandler(false) }
    let alert = NSAlert()
    alert.messageText = Self.sheetTitle(frame)
    alert.informativeText = message
    alert.addButton(withTitle: "OK")
    alert.addButton(withTitle: "Cancel")
    alert.beginSheetModal(for: window) { completionHandler($0 == .alertFirstButtonReturn) }
  }

  func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?,
               initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (String?) -> Void) {
    guard let window, !WebKitHub.background else { return completionHandler(nil) }
    let alert = NSAlert()
    alert.messageText = Self.sheetTitle(frame)
    alert.informativeText = prompt
    let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 24))
    field.stringValue = defaultText ?? ""
    alert.accessoryView = field
    alert.addButton(withTitle: "OK")
    alert.addButton(withTitle: "Cancel")
    alert.beginSheetModal(for: window) { completionHandler($0 == .alertFirstButtonReturn ? field.stringValue : nil) }
  }

  static func sheetTitle(_ frame: WKFrameInfo) -> String {
    let host = frame.securityOrigin.host
    return host.isEmpty ? "This page says" : "\(host) says"
  }

  func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo,
               completionHandler: @escaping ([URL]?) -> Void) {
    guard let window else { return completionHandler(nil) }
    if WebKitHub.background {
      NSLog("[webkit] file panel (background mode, not shown)")
      return completionHandler(nil)
    }
    let panel = NSOpenPanel()
    panel.allowsMultipleSelection = parameters.allowsMultipleSelection
    panel.canChooseDirectories = parameters.allowsDirectories
    panel.canChooseFiles = true
    panel.beginSheetModal(for: window) { completionHandler($0 == .OK ? panel.urls : nil) }
  }
}
