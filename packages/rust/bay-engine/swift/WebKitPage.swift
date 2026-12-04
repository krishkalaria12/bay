import AppKit
import WebKit

/// A tab's page shown by WebKit, as the shell holds Chromium's (include/bay_page.h): WebKitTab in a view, with the props
/// and commands WebKitModule.swift gives the React Native app, its events sent on by name with their payload.
@objc(BayWebKitPage)
final class WebKitPage: NSView, BayPage, WebKitTabDelegate {
  private let tab = WebKitTab(frame: .zero)
  private let onEvent: (String, [String: Any]) -> Void
  private var placed = false

  @objc(initWithProfile:url:adoptId:transferKey:onEvent:)
  init(profile: String, url: String?, adoptId: String?, transferKey: String?, onEvent: @escaping (String, [String: Any]) -> Void) {
    self.onEvent = onEvent
    super.init(frame: .zero)
    wantsLayer = true
    tab.delegate = self
    tab.profile = profile
    tab.initialURL = url
    tab.adoptId = adoptId
    tab.transferKey = transferKey
    tab.visible = false
  }

  required init?(coder: NSCoder) { nil }

  deinit { tab.close() }

  @objc static func prepareTransfer(_ key: String) { WebKitHub.shared.prepareTransfer(key) }
  @objc static func releaseTransfer(_ key: String) { WebKitHub.shared.releaseTransfer(key) }

  func webKitTab(_ tab: WebKitTab, event name: String, payload: [String: Any]) { onEvent(name, payload) }

  // MARK: The view

  override var isFlipped: Bool { true }

  override func setFrameSize(_ newSize: NSSize) {
    super.setFrameSize(newSize)
    tab.frame = bounds
  }

  // The page is made once it's in a window, as a Chromium page's tab is.
  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    guard window != nil, !placed else { return }
    placed = true
    tab.frame = bounds
    addSubview(tab)
    tab.start()
    paintWhenCovered()
  }

  // A test instance shares the screen with the owner's windows, and WebKit stops painting a page whose window is
  // covered, as Chrome would without NNCoreHost.mm's switch: the run's pages paint whatever covers them.
  private func paintWhenCovered() {
    let env = ProcessInfo.processInfo.environment
    let setter = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
    guard WebKitHub.background, env["BAY_ALLOW_OCCLUSION"] == nil, let view = tab.webView, view.responds(to: setter), let method = view.method(for: setter) else { return }
    typealias Set = @convention(c) (AnyObject, Selector, Bool) -> Void
    unsafeBitCast(method, to: Set.self)(view, setter, false)
  }

  // The keyboard given to this view is the web view's.
  override var acceptsFirstResponder: Bool { tab.webView != nil }

  override func becomeFirstResponder() -> Bool {
    guard let page = tab.webView, let window else { return false }
    return window.makeFirstResponder(page)
  }

  // MARK: What the app sets

  var transferKey: String? { tab.transferKey }
  var visible: Bool {
    get { tab.visible }
    set { tab.visible = newValue }
  }
  var warm: Bool {
    get { tab.warm }
    set { tab.warm = newValue }
  }
  var autoPictureInPicture: Bool {
    get { tab.autoPictureInPicture }
    set { tab.autoPictureInPicture = newValue }
  }
  var browserId: Int32 { tab.browserId }

  // Chromium's only: a WebKit page follows its links itself, and isn't frozen or put to sleep.
  var peekLinks = false
  var frozen = false
  var discarded: Bool { false }
  var mediaCaptureSourceId: String? { nil }

  // MARK: Going places

  func loadURL(_ url: String, userInitiated: Bool) { tab.loadURL(url, userInitiated: userInitiated) }
  func goBack() { tab.goBack() }
  func goForward() { tab.goForward() }
  func goToOffset(_ offset: Int) { tab.go(toHistoryOffset: offset) }
  func reload() { tab.reload() }
  func reloadIgnoringCache() { tab.reloadIgnoringCache() }
  func stopLoading() { tab.stopLoading() }
  func navigationEntries(_ completion: @escaping ([[String: Any]]) -> Void) { completion(tab.navigationEntries()) }
  func closeBrowser() { tab.close() }

  // MARK: The page

  func focusPage() { tab.focusPage() }
  func setMuted(_ muted: Bool) { tab.setMuted(muted) }
  func zoomStep(_ direction: Int) { tab.zoomStep(direction) }
  func setZoomFactor(_ factor: Double) { tab.setZoom(factor) }
  func find(_ text: String, forward: Bool, findNext: Bool) { tab.find(text, forward: forward, findNext: findNext) }
  func stopFinding(_ clearSelection: Bool) { tab.stopFinding(clearSelection) }
  func print() { tab.print() }
  func runPageCommand(_ name: String) { tab.runPageCommand(name) }
  func executeJavaScript(_ code: String) { tab.executeJavaScript(code) }
  func evaluate(_ code: String, completion: @escaping (String?) -> Void) { tab.evaluate(code, completion: completion) }
  func capturePicture(_ scale: Double, completion: @escaping ([String: Any]?) -> Void) { tab.capturePicture(scale, completion: completion) }
  func captureScreenshot(_ completion: @escaping (String?) -> Void) { tab.captureScreenshot(completion) }
  func captureImage(_ options: [String: Any], completion: @escaping ([String: Any]?) -> Void) {
    WebKitCapture.capture(tab.webView, options: options, completion: completion)
  }
  func downloadImage(_ url: String, maxPixels: Int, completion: @escaping ([String: Any]?) -> Void) {
    tab.downloadFavicon(url, completion: completion)
  }
  func securityInfo(_ completion: @escaping ([String: Any]) -> Void) { completion(tab.securityInfo()) }
  func clearSiteData(_ completion: @escaping ([String: Any]) -> Void) { tab.clearSiteData(completion) }

  // MARK: Media

  func mediaCommand(_ action: String, seconds: Double) { tab.mediaCommand(action, seconds: seconds) }
  func requestPictureInPicture(_ completion: @escaping (Bool) -> Void) { tab.setPictureInPicture(true, completion: completion) }
  func exitPictureInPicture() { tab.setPictureInPicture(false) { _ in } }

  // MARK: What only Chromium's page has

  func showDevTools() {}
  func showDevToolsPanel(_ panel: String?) {}
  func resolveDisplayMedia(_ requestId: String, sourceId: String?) {}
  func openBlockedPopup(_ popupId: String, always: Bool) {}
  func resolvePasswordPrompt(_ action: String, username: String?, password: String?) {}
  func resolveAutofillPrompt(_ promptId: Int, action: String) {}
  func executeExtensionAction(_ extensionId: String) -> String? { nil }
  func resolveUnresponsive(_ terminate: Bool) {}
  func discard(_ unload: Bool) -> String { "unsupported" }
}
