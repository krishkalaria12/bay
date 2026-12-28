import AppKit
import AuthenticationServices
import CryptoKit
import WebKit

final class WebKitHub: NSObject, WKScriptMessageHandler {
  static let shared = WebKitHub()
  static let world = WKContentWorld.world(name: "bay")
  static let background = ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1"
  static let silenced = background && ProcessInfo.processInfo.environment["BAY_ALLOW_AUDIO"] != "1"

  var events: ((String, [String: Any]) -> Void)?
  let downloads = WebKitDownloads()

  private final class WeakTab {
    weak var tab: WebKitTab?
    init(_ tab: WebKitTab) { self.tab = tab }
  }

  private struct PrivateSession {
    let store: WKWebsiteDataStore
    let token: String
  }

  private struct PendingPermission {
    let browserId: Int32
    let keys: [String]
    let store: WKWebsiteDataStore
    let decide: (Bool) -> Void
  }

  private struct PendingExternal {
    let url: URL
    let app: URL
    let allowance: String?
    let grant: ExternalGrant?
  }

  private struct ExternalGrant {
    let origin: String
    let scheme: String
    let app: String
    let appPath: String
  }

  private var lastBrowserId: Int32 = -1000
  private var persistentStores: [String: WKWebsiteDataStore] = [:]
  private var privateSessions: [String: PrivateSession] = [:]
  private var owners: [ObjectIdentifier: WeakTab] = [:]
  private var liveByKey: [String: WeakTab] = [:]
  private let transferLock = NSLock()
  private var prepared = Set<String>()
  private var parked: [String: WKWebView] = [:]
  private var offered: [String: WKWebView] = [:]
  private var lastOffer = 0
  private var pendingPermissions: [String: PendingPermission] = [:]
  private var rememberedPermissions: [String: Bool] = [:]
  private var lastPermission = 0
  private var zoomByHost: [String: Double] = [:]
  private var pendingExternal: [String: PendingExternal] = [:]
  private var externalAllowances: [String: ExternalGrant] = [:]
  private var lastExternal = 0
  private var resumeHosts: [String: WKWebView] = [:]

  func nextBrowserId() -> Int32 {
    lastBrowserId -= 1
    return lastBrowserId
  }

  // A private window's profile ("incognito:<window>", NNCoreHost IsIncognito) is its own session: its WebKit store
  // lives in memory and goes when the window closes (endPrivateSession).
  static func isPrivate(_ profile: String) -> Bool { profile.hasPrefix("incognito") }

  static func privateSession(_ profile: String) -> String { profile }

  /// Whether what a page did may still be remembered: not once its private window closed.
  func remembers(_ profile: String) -> Bool { !Self.isPrivate(profile) || privateSessions[Self.privateSession(profile)] != nil }

  private func session(_ name: String) -> PrivateSession {
    if let live = privateSessions[name] { return live }
    let made = PrivateSession(store: .nonPersistent(), token: UUID().uuidString)
    privateSessions[name] = made
    return made
  }

  func storeKey(_ profile: String) -> String {
    guard Self.isPrivate(profile) else { return profile }
    let name = Self.privateSession(profile)
    return "private@\(name)#\(session(name).token)"
  }

  static func storeIdentifier(_ profile: String) -> UUID {
    let scope = ProcessInfo.processInfo.environment["BAY_DATA_DIR"] ?? ""
    var bytes = Array(SHA256.hash(data: Data("bay.webkit|\(scope)|\(profile)".utf8)).prefix(16))
    bytes[6] = (bytes[6] & 0x0F) | 0x50
    bytes[8] = (bytes[8] & 0x3F) | 0x80
    return bytes.withUnsafeBufferPointer { NSUUID(uuidBytes: $0.baseAddress!) as UUID }
  }

  func dataStore(for profile: String) -> WKWebsiteDataStore {
    if Self.isPrivate(profile) { return session(Self.privateSession(profile)).store }
    if let store = persistentStores[profile] { return store }
    let store = WKWebsiteDataStore(forIdentifier: Self.storeIdentifier(profile))
    persistentStores[profile] = store
    return store
  }

  func liveDataStore(for profile: String, storeKey key: String) -> WKWebsiteDataStore? {
    guard Self.isPrivate(profile) else { return key == profile ? dataStore(for: profile) : nil }
    let name = Self.privateSession(profile)
    guard let live = privateSessions[name], key == "private@\(name)#\(live.token)" else { return nil }
    return live.store
  }

  func endPrivateSession(_ name: String) {
    guard let ended = privateSessions.removeValue(forKey: name) else { return }
    let prefix = "private@\(name)#\(ended.token)|"
    rememberedPermissions = rememberedPermissions.filter { !$0.key.hasPrefix(prefix) }
    zoomByHost = zoomByHost.filter { !$0.key.hasPrefix(prefix) }
    externalAllowances = externalAllowances.filter { !$0.key.hasPrefix(prefix) }
    downloads.forget(name)
    let uses = { (view: WKWebView) in view.configuration.websiteDataStore === ended.store }
    for (key, view) in parked where uses(view) {
      parked.removeValue(forKey: key)
      Self.close(view)
    }
    for (id, view) in offered where uses(view) {
      offered.removeValue(forKey: id)
      Self.close(view)
    }
    for (key, view) in resumeHosts where uses(view) {
      resumeHosts.removeValue(forKey: key)
      Self.close(view)
    }
    for (id, pending) in pendingPermissions where pending.store === ended.store {
      pendingPermissions.removeValue(forKey: id)
      pending.decide(false)
      events?("onPermissionDismissed", ["id": id])
    }
    for tab in owners.values.compactMap(\.tab) where tab.webView.map(uses) == true { tab.close() }
    ended.store.removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast) {}
  }

  static let safariVersion: String = {
    let paths = ["/Applications/Safari.app", "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app"]
    for path in paths {
      if let version = Bundle(path: path)?.infoDictionary?["CFBundleShortVersionString"] as? String {
        return version.split(separator: ".").prefix(2).joined(separator: ".")
      }
    }
    return "18.6"
  }()

  static let inspectable: Bool = {
    if !(ProcessInfo.processInfo.environment["BAY_DATA_DIR"] ?? "").isEmpty { return true }
    var code: SecCode?
    guard SecCodeCopySelf([], &code) == errSecSuccess, let code else { return true }
    var info: CFDictionary?
    guard SecCodeCopySigningInformation(code as! SecStaticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
      let info = info as? [String: Any]
    else { return true }
    return info[kSecCodeInfoTeamIdentifier as String] == nil
  }()

  static let passkeysEntitled: Bool = {
    guard let task = SecTaskCreateFromSelf(nil) else { return false }
    let value = SecTaskCopyValueForEntitlement(task, "com.apple.developer.web-browser.public-key-credential" as CFString, nil)
    return value.map { CFEqual($0, kCFBooleanTrue) } ?? false
  }()

  static let hidePasskeys = """
    (() => {
      try { delete window.PublicKeyCredential; } catch (e) {}
      const container = window.CredentialsContainer && CredentialsContainer.prototype;
      if (!container) return;
      for (const name of ["create", "get"]) {
        const original = container[name];
        if (typeof original !== "function") continue;
        Object.defineProperty(container, name, {
          configurable: true, writable: true,
          value: {
            [name](options) {
              if (options && typeof options === "object" && "publicKey" in options) {
                return Promise.reject(new DOMException("Passkeys aren't available in this browser.", "NotSupportedError"));
              }
              return original.apply(this, arguments);
            },
          }[name],
        });
      }
    })();
    """

  static var fraudWarnings = true

  /// Settings › Privacy & Passwords › Warn about deceptive sites, for new pages and the open ones: a page's configuration shares
  /// its preferences with the page, which follows a change at its next navigation.
  func setFraudWarnings(_ on: Bool) {
    Self.fraudWarnings = on
    for tab in liveTabs() { tab.webView?.configuration.preferences.isFraudulentWebsiteWarningEnabled = on }
  }

  func configuration(profile: String) -> WKWebViewConfiguration {
    let config = WKWebViewConfiguration()
    config.websiteDataStore = dataStore(for: profile)
    let controller = WKUserContentController()
    controller.addUserScript(WKUserScript(source: WebKitPageScript.source, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: Self.world))
    controller.add(self, contentWorld: Self.world, name: "bay")
    controller.addUserScript(WKUserScript(source: WebKitPageScript.mediaBridge, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    if !Self.passkeysEntitled {
      controller.addUserScript(WKUserScript(source: Self.hidePasskeys, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    }
    config.userContentController = controller
    config.applicationNameForUserAgent = "Version/\(Self.safariVersion) Safari/605.1.15"
    config.mediaTypesRequiringUserActionForPlayback = []
    config.allowsAirPlayForMediaPlayback = true
    config.preferences.isElementFullscreenEnabled = !Self.background
    Self.allowPictureInPicture(config.preferences)
    config.preferences.javaScriptCanOpenWindowsAutomatically = false
    // Settings › Privacy & Passwords › Warn about deceptive sites (WebKitModule setFraudWarnings, which also reaches open pages).
    config.preferences.isFraudulentWebsiteWarningEnabled = Self.fraudWarnings
    config.defaultWebpagePreferences.preferredContentMode = .desktop
    return config
  }

  // Off by default in a Mac app's WKWebView (Safari turns it on): every video then says it can't go into Picture in
  // Picture, so neither the app's PiP nor the player's own button worked.
  private static func allowPictureInPicture(_ preferences: WKPreferences) {
    let setter = NSSelectorFromString("_setAllowsPictureInPictureMediaPlayback:")
    guard preferences.responds(to: setter) else { return NSLog("[webkit] Picture in Picture can't be turned on") }
    typealias SetFlag = @convention(c) (AnyObject, Selector, Bool) -> Void
    unsafeBitCast(preferences.method(for: setter), to: SetFlag.self)(preferences, setter, true)
  }

  func register(_ webView: WKWebView, tab: WebKitTab) { owners[ObjectIdentifier(webView)] = WeakTab(tab) }

  func unregister(_ webView: WKWebView) { owners.removeValue(forKey: ObjectIdentifier(webView)) }

  func owner(of webView: WKWebView) -> WebKitTab? { owners[ObjectIdentifier(webView)]?.tab }

  /// The tabs with a page now (WebKitContentRules reapplies its rules to them).
  func liveTabs() -> [WebKitTab] { owners.values.compactMap(\.tab) }

  func noteLive(_ tab: WebKitTab, key: String) { liveByKey[key] = WeakTab(tab) }

  func forgetLive(_ tab: WebKitTab, key: String) {
    if liveByKey[key]?.tab === tab || liveByKey[key]?.tab == nil { liveByKey.removeValue(forKey: key) }
  }

  func liveTab(_ key: String) -> WebKitTab? { liveByKey[key]?.tab }

  func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
    guard let webView = message.webView, let tab = owner(of: webView), let body = message.body as? [String: Any],
      let kind = body["kind"] as? String
    else { return }
    tab.pageMessage(kind, data: body["data"], frame: body["frame"] as? String ?? "", frameInfo: message.frameInfo)
  }

  func prepareTransfer(_ key: String) {
    transferLock.lock()
    prepared.insert(key)
    transferLock.unlock()
  }

  func releaseTransfer(_ key: String) {
    transferLock.lock()
    prepared.remove(key)
    transferLock.unlock()
    DispatchQueue.main.async {
      if let webView = self.parked.removeValue(forKey: key) { Self.close(webView) }
    }
  }

  func isPrepared(_ key: String) -> Bool {
    transferLock.lock()
    defer { transferLock.unlock() }
    return prepared.contains(key)
  }

  func park(_ webView: WKWebView, key: String) {
    if let old = parked[key], old !== webView { Self.close(old) }
    parked[key] = webView
  }

  func claimParked(_ key: String) -> WKWebView? {
    transferLock.lock()
    prepared.remove(key)
    transferLock.unlock()
    return parked.removeValue(forKey: key)
  }

  func offer(_ webView: WKWebView) -> String {
    lastOffer += 1
    let id = "webkit:\(lastOffer)"
    offered[id] = webView
    DispatchQueue.main.asyncAfter(deadline: .now() + 60) { [weak self] in
      if let left = self?.offered.removeValue(forKey: id) { Self.close(left) }
    }
    return id
  }

  func claimOffered(_ id: String) -> WKWebView? { offered.removeValue(forKey: id) }

  static func close(_ webView: WKWebView) {
    WebKitHub.shared.unregister(webView)
    webView.navigationDelegate = nil
    webView.uiDelegate = nil
    webView.stopLoading()
    webView.pauseAllMediaPlayback(completionHandler: nil)
    webView.closeAllMediaPresentations(completionHandler: nil)
    webView.removeFromSuperview()
  }

  func resumeHost(for profile: String) -> WKWebView {
    let key = storeKey(profile)
    if let host = resumeHosts[key] { return host }
    let host = WKWebView(frame: .zero, configuration: configuration(profile: profile))
    resumeHosts[key] = host
    return host
  }

  func zoom(profile: String, host: String) -> Double { zoomByHost[storeKey(profile) + "|" + host] ?? 1 }

  func setZoom(_ zoom: Double, profile: String, host: String) {
    let key = storeKey(profile) + "|" + host
    if zoom == 1 { zoomByHost.removeValue(forKey: key) } else { zoomByHost[key] = zoom }
  }

  static let permissionKinds = ["camera", "microphone"]

  private func permissionKey(_ profile: String, _ origin: String, _ kind: String) -> String { storeKey(profile) + "|" + origin + "|" + kind }

  func requestPermission(browserId: Int32, profile: String, origin: String, kinds: [String], decide: @escaping (Bool) -> Void) {
    let keys = kinds.map { permissionKey(profile, origin, $0) }
    let answers = keys.map { rememberedPermissions[$0] }
    if answers.contains(false) { return decide(false) }
    if answers.allSatisfy({ $0 == true }) { return decide(true) }
    lastPermission += 1
    let id = "wk-permission-\(lastPermission)"
    pendingPermissions[id] = PendingPermission(browserId: browserId, keys: keys, store: dataStore(for: profile), decide: decide)
    events?("onPermission", ["id": id, "browserId": Int(browserId), "origin": origin, "permissions": kinds])
  }

  func resolvePermission(_ id: String, result: String, remember: Bool) {
    guard let pending = pendingPermissions.removeValue(forKey: id) else { return }
    let allowed = result == "accept"
    if remember && result != "dismiss" { for key in pending.keys { rememberedPermissions[key] = allowed } }
    pending.decide(allowed)
  }

  func dropPermissions(browserId: Int32) {
    for (id, pending) in pendingPermissions where pending.browserId == browserId {
      pendingPermissions.removeValue(forKey: id)
      pending.decide(false)
      events?("onPermissionDismissed", ["id": id])
    }
  }

  func sitePermissions(profile: String, origin: String) -> [String: [String: Any]] {
    var settings: [String: [String: Any]] = [:]
    for kind in Self.permissionKinds {
      let answer = rememberedPermissions[permissionKey(profile, origin, kind)]
      settings[kind] = ["value": answer.map { $0 ? "allow" : "block" } ?? "ask", "isDefault": answer == nil]
    }
    return settings
  }

  func setSitePermission(profile: String, origin: String, kind: String, value: String) {
    guard Self.permissionKinds.contains(kind) else { return }
    let key = permissionKey(profile, origin, kind)
    switch value {
    case "allow": rememberedPermissions[key] = true
    case "block": rememberedPermissions[key] = false
    default: rememberedPermissions.removeValue(forKey: key)
    }
    guard value == "block" else { return }
    let store = dataStore(for: profile)
    let views = owners.values.compactMap(\.tab?.webView) + parked.values.compactMap { $0 as? BayWKWebView } + offered.values.compactMap { $0 as? BayWKWebView }
    for view in views where view.configuration.websiteDataStore === store && view.captureOrigins[kind]?.contains(origin) == true {
      view.stopCapture(kind)
    }
  }

  func reconcileCapture(_ view: BayWKWebView, profile: String) {
    for (kind, origins) in view.captureOrigins where origins.contains(where: { rememberedPermissions[permissionKey(profile, $0, kind)] == false }) {
      view.stopCapture(kind)
    }
  }

  static let blockedSchemes: Set<String> = [
    "afp", "cifs", "disk", "disks", "hcp", "ms-help", "nfs", "res", "shell", "smb", "vbscript", "view-source", "vnc",
    "x-man-page", "x-apple.systempreferences",
  ]

  func externalAppRequest(url: URL, origin: String?, profile: String) -> [String: Any]? {
    let scheme = url.scheme?.lowercased() ?? ""
    if scheme.isEmpty || Self.blockedSchemes.contains(scheme) {
      NSLog("[webkit] refused a link to the %@: scheme", scheme)
      return nil
    }
    let app = NSWorkspace.shared.urlForApplication(toOpen: url)
    let name = app.map { (FileManager.default.displayName(atPath: $0.path) as NSString).deletingPathExtension }
    let trusted = origin.map(Self.isTrustworthy) ?? false
    let allowance = app != nil && trusted && !Self.isPrivate(profile) ? storeKey(profile) + "|" + origin! + "|" + scheme : nil
    let grant = allowance != nil ? ExternalGrant(origin: origin!, scheme: scheme, app: name!, appPath: app!.path) : nil
    // Allowed for the app the prompt named: with another set to open these links since, it's asked again.
    if let app, let allowance, externalAllowances[allowance]?.appPath == app.path {
      open(url, in: app)
      return nil
    }
    lastExternal += 1
    let id = "wk-external-\(lastExternal)"
    if let app {
      if pendingExternal.count >= 50 { pendingExternal.removeAll() }
      pendingExternal[id] = PendingExternal(url: url, app: app, allowance: allowance, grant: grant)
    }
    let title = name.map { "Open “\($0)”?" } ?? "No application is set to open this link"
    let message = app == nil
      ? "Your Mac doesn’t have an app for “\(scheme):” links."
      : origin.map { "\($0) wants to open this application." } ?? "This page wants to open this application."
    let remember = allowance != nil ? "Always allow \(origin!) to open links of this type in \(name!)" : nil
    return [
      "id": id, "url": url.absoluteString, "scheme": scheme, "origin": origin ?? NSNull(), "app": name ?? NSNull(),
      "appPath": app?.path ?? NSNull(), "icon": app.flatMap(Self.iconURI) ?? NSNull(), "title": title,
      "message": message, "remember": remember ?? NSNull(),
    ]
  }

  func resolveExternalApp(_ id: String, open: Bool, remember: Bool) {
    guard let pending = pendingExternal.removeValue(forKey: id), open else { return }
    if remember, let allowance = pending.allowance, let grant = pending.grant { externalAllowances[allowance] = grant }
    self.open(pending.url, in: pending.app)
  }

  static func isTrustworthy(_ origin: String) -> Bool {
    guard let url = URL(string: origin), let scheme = url.scheme?.lowercased(), let host = url.host?.lowercased() else { return false }
    if scheme == "https" { return true }
    let loopback = host == "localhost" || host.hasSuffix(".localhost") || host == "127.0.0.1" || host == "::1" || host == "[::1]"
    return scheme == "http" && loopback
  }

  func externalAppAllowances(profile: String) -> [[String: Any]] {
    let prefix = storeKey(profile) + "|"
    return externalAllowances.filter { $0.key.hasPrefix(prefix) }.values.map { grant in
      ["origin": grant.origin, "scheme": grant.scheme, "app": grant.app, "icon": Self.iconURI(URL(fileURLWithPath: grant.appPath)) ?? NSNull()]
    }
  }

  func removeExternalAppAllowance(profile: String, origin: String, scheme: String) {
    externalAllowances.removeValue(forKey: storeKey(profile) + "|" + origin + "|" + scheme)
  }

  private func open(_ url: URL, in app: URL) {
    if Self.background { return NSLog("[webkit] external URL (background mode, not opened): %@", url.absoluteString) }
    NSWorkspace.shared.open([url], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration())
  }

  static func iconURI(_ app: URL) -> String? {
    let icon = NSWorkspace.shared.icon(forFile: app.path)
    let size = NSSize(width: 64, height: 64)
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 64, pixelsHigh: 64, bitsPerSample: 8, samplesPerPixel: 4,
                                     hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
    else { return nil }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    icon.draw(in: NSRect(origin: .zero, size: size))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:]).map { "data:image/png;base64," + $0.base64EncodedString() }
  }

  static let siteDataTypes: Set<String> = WKWebsiteDataStore.allWebsiteDataTypes().subtracting([
    WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeFetchCache,
  ])

  func clearBrowsingData(profile: String, types: [String], since: Double, completion: @escaping () -> Void) {
    var kinds = Set<String>()
    if types.contains("siteData") { kinds.formUnion(Self.siteDataTypes) }
    if types.contains("cache") { kinds.formUnion([WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeFetchCache]) }
    if types.contains("siteData") {
      let prefix = storeKey(profile) + "|"
      rememberedPermissions = rememberedPermissions.filter { !$0.key.hasPrefix(prefix) }
      externalAllowances = externalAllowances.filter { !$0.key.hasPrefix(prefix) }
    }
    guard !kinds.isEmpty else { return completion() }
    dataStore(for: profile).removeData(ofTypes: kinds, modifiedSince: Date(timeIntervalSince1970: since / 1000), completionHandler: completion)
  }

  static func covers(_ domain: String, host: String) -> Bool {
    let name = domain.trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
    return !name.isEmpty && (host == name || host.hasSuffix("." + name))
  }

  func clearSiteData(profile: String, host rawHost: String, completion: @escaping ([String: Any]) -> Void) {
    let store = dataStore(for: profile)
    let host = rawHost.lowercased()
    store.fetchDataRecords(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes()) { records in
      let matching = records.filter { Self.covers($0.displayName, host: host) }
      store.httpCookieStore.getAllCookies { cookies in
        let count = cookies.filter { Self.covers($0.domain, host: host) }.count
        store.removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), for: matching) {
          completion(["cookies": count, "storage": true])
        }
      }
    }
  }

  // MARK: Sign-ins carried between engines

  /// Whether a cookie's domain is `site` (a registrable domain) or one of its subdomains.
  static func ofSite(_ domain: String, site: String) -> Bool {
    let name = domain.trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
    return !site.isEmpty && (name == site || name.hasSuffix("." + site))
  }

  /// A site's cookies in the profile's WebKit store, in the engine's nn_cookies_site shape. None for a private window.
  func siteCookies(profile: String, site rawSite: String, completion: @escaping ([[String: Any]]) -> Void) {
    let site = rawSite.lowercased()
    guard !Self.isPrivate(profile) else { return completion([]) }
    dataStore(for: profile).httpCookieStore.getAllCookies { cookies in
      completion(cookies.filter { Self.ofSite($0.domain, site: site) }.map(Self.cookieDictionary))
    }
  }

  static func cookieDictionary(_ cookie: HTTPCookie) -> [String: Any] {
    var sameSite = "unspecified"
    if cookie.sameSitePolicy == .sameSiteLax { sameSite = "lax" }
    if cookie.sameSitePolicy == .sameSiteStrict { sameSite = "strict" }
    return [
      "name": cookie.name, "value": cookie.value, "domain": cookie.domain, "path": cookie.path,
      "expires": (cookie.expiresDate?.timeIntervalSince1970 ?? 0) * 1000, "secure": cookie.isSecure, "httpOnly": cookie.isHTTPOnly,
      "sameSite": sameSite, "sourceScheme": cookie.isSecure ? "secure" : "unset", "sourcePort": -1,
    ]
  }

  /// Writes `set` and deletes the cookies `remove` names (name, domain, path) in the profile's WebKit store, touching
  /// nothing else of the site's. Replies with the counts, as nn_cookies_apply.
  func applySiteCookies(profile: String, set: [[String: Any]], remove: [[String: Any]], completion: @escaping ([String: Any]) -> Void) {
    guard !Self.isPrivate(profile) else { return completion(["error": "private profile"]) }
    let store = dataStore(for: profile).httpCookieStore
    let group = DispatchGroup()
    var written = 0, rejected = 0, removed = 0
    let names = Set(remove.compactMap { r -> String? in
      guard let name = r["name"] as? String, let domain = r["domain"] as? String, let path = r["path"] as? String else { return nil }
      return "\(name)|\(domain.lowercased())|\(path)"
    })
    group.enter()
    store.getAllCookies { cookies in
      for cookie in cookies where names.contains("\(cookie.name)|\(cookie.domain.lowercased())|\(cookie.path)") {
        group.enter()
        removed += 1
        store.delete(cookie) { group.leave() }
      }
      for entry in set {
        guard let cookie = Self.cookie(entry) else {
          rejected += 1
          continue
        }
        group.enter()
        written += 1
        store.setCookie(cookie) { group.leave() }
      }
      group.leave()
    }
    group.notify(queue: .main) { completion(["set": written, "rejected": rejected, "removed": removed]) }
  }

  static func cookie(_ entry: [String: Any]) -> HTTPCookie? {
    guard let name = entry["name"] as? String, let value = entry["value"] as? String, let domain = entry["domain"] as? String,
      let path = entry["path"] as? String, !domain.isEmpty
    else { return nil }
    var properties: [HTTPCookiePropertyKey: Any] = [.name: name, .value: value, .domain: domain, .path: path]
    if entry["secure"] as? Bool == true { properties[.secure] = "TRUE" }
    if entry["httpOnly"] as? Bool == true { properties[HTTPCookiePropertyKey("HttpOnly")] = "TRUE" }
    if let expires = entry["expires"] as? Double, expires > 0 { properties[.expires] = Date(timeIntervalSince1970: expires / 1000) }
    switch entry["sameSite"] as? String {
    case "lax": properties[.sameSitePolicy] = HTTPCookieStringPolicy.sameSiteLax
    case "strict": properties[.sameSitePolicy] = HTTPCookieStringPolicy.sameSiteStrict
    default: break
    }
    return HTTPCookie(properties: properties)
  }

  func deleteProfileData(_ profile: String, completion: @escaping (Bool) -> Void) {
    guard !Self.isPrivate(profile) else { return completion(true) }
    let identifier = Self.storeIdentifier(profile)
    // WebKit refuses to remove a store while anything holds it: the removal waits until this one has been let go.
    let remove = {
      removeWebKitProfileStore(identifier) { error in
        if let error { NSLog("[Bay] WebKit kept profile %@'s data: %@", profile, error.localizedDescription) }
        completion(error == nil)
      }
    }
    // A store this launch never opened is its folder alone: opening it only to empty it would keep it in use.
    guard let store = persistentStores.removeValue(forKey: profile) else { return remove() }
    if let host = resumeHosts.removeValue(forKey: profile) { Self.close(host) }
    store.removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast) {
      DispatchQueue.main.async(execute: remove)
    }
  }
}

enum WebKitPasskeys {
  // Settings can close and reopen while macOS is still asking. All callers
  // share one prompt, and each receives the current state on the main thread.
  private static var pending: [([String: Any]) -> Void] = []

  static func access() -> [String: Any] {
    guard WebKitHub.passkeysEntitled else { return ["entitled": false, "status": "entitlementRequired"] }
    let manager = ASAuthorizationWebBrowserPublicKeyCredentialManager()
    return [
      "entitled": true,
      "status": status(manager.authorizationStateForPlatformCredentials),
      "applePasswords": BayApplePasswordsHostInstalled(),
    ]
  }

  static func requestAccess(_ completion: @escaping ([String: Any]) -> Void) {
    if !pending.isEmpty {
      pending.append(completion)
      return
    }
    let current = access()
    guard current["status"] as? String == "notDetermined" else { return completion(current) }
    pending.append(completion)
    ASAuthorizationWebBrowserPublicKeyCredentialManager().requestAuthorizationForPublicKeyCredentials { _ in
      DispatchQueue.main.async {
        let callbacks = pending
        pending.removeAll()
        let result = access()
        callbacks.forEach { $0(result) }
      }
    }
  }

  private static func deviceConfigured() -> Bool {
    if #available(macOS 26.2, *) { return ASAuthorizationWebBrowserPublicKeyCredentialManager.isDeviceConfiguredForPasskeys }
    return true
  }

  private static func status(_ state: ASAuthorizationWebBrowserPublicKeyCredentialManager.AuthorizationState) -> String {
    guard deviceConfigured() else { return "deviceNotConfigured" }
    switch state {
    case .authorized: return "authorized"
    case .denied: return "denied"
    case .notDetermined: return "notDetermined"
    @unknown default: return "notDetermined"
    }
  }
}

final class WebKitDownloads: NSObject, WKDownloadDelegate {
  private enum Phase { case running, pausing, paused, resuming, done }

  private struct FileIdentity: Equatable {
    let device: dev_t
    let inode: ino_t
  }

  private final class Item {
    let uuid = UUID().uuidString
    var id: String { "wk-download-" + uuid }
    var download: WKDownload?
    weak var webView: WKWebView?
    let url: String
    let profile: String
    /// The page it started from and the request's Referer, as Chromium reports them (for Tidy naming and the Library).
    var tabURL: String?
    var referrer: String?
    var suggestedFilename: String?
    var request: URLRequest?
    var repeatable: Bool {
      request?.httpMethod == "GET" && request?.httpBody == nil && request?.httpBodyStream == nil
        && ["http", "https"].contains(request?.url?.scheme ?? "")
    }
    var pending: ((Bool) -> Void)?
    var phase = Phase.running
    var filename = ""
    var path = ""
    var final: URL?
    var replaces: FileIdentity?
    var staging: URL?
    var state = "downloading"
    var received: Int64 = 0
    var total: Int64 = 0
    var speed: Double = 0
    var mimeType = ""
    var resumeData: Data?
    var progress: NSKeyValueObservation?
    var sampledAt = Date()
    var sampledBytes: Int64 = 0
    var reportedAt = Date.distantPast

    init(url: String, profile: String) {
      self.url = url
      self.profile = profile
    }

    var stagingFile: URL? { staging.map { $0.appendingPathComponent(filename.isEmpty ? "download" : filename) } }
  }

  /// The downloads under way.
  private var items: [String: Item] = [:]
  /// The addresses each profile finished downloading, to ask before downloading one again.
  private var finished: [String: Set<String>] = [:]
  private var byDownload: [ObjectIdentifier: String] = [:]
  // BAY_DOWNLOADS_DIR: a check's own folder.
  private let fallbackFolder: URL = ProcessInfo.processInfo.environment["BAY_DOWNLOADS_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    ?? FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
    ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Downloads")

  // Where Chromium saves too: the Downloads folder, without asking (Bay has no download settings).
  private func resolveDestination(for profile: String, completion: @escaping (URL, Bool) -> Void) {
    completion(fallbackFolder, false)
  }

  func adopt(_ download: WKDownload, profile: String, webView: WKWebView?) {
    let item = Item(url: download.originalRequest?.url?.absoluteString ?? "", profile: profile)
    // A download never commits a navigation, so the web view still shows the page it came from.
    item.tabURL = (webView?.backForwardList.currentItem?.url ?? webView?.url)?.absoluteString
    item.referrer = download.originalRequest?.value(forHTTPHeaderField: "Referer")
    item.webView = webView
    item.request = download.originalRequest
    attach(download, to: item)
    items[item.id] = item
  }

  private func attach(_ download: WKDownload, to item: Item) {
    item.download = download
    byDownload[ObjectIdentifier(download)] = item.id
    download.delegate = self
    item.progress = download.progress.observe(\.completedUnitCount, options: [.new]) { [weak self, weak item] progress, _ in
      DispatchQueue.main.async {
        guard let self, let item, item.phase == .running, item.pending == nil, item.staging != nil else { return }
        item.received = progress.completedUnitCount
        item.total = max(0, progress.totalUnitCount)
        let now = Date()
        let elapsed = now.timeIntervalSince(item.sampledAt)
        if elapsed >= 0.5 {
          item.speed = Double(item.received - item.sampledBytes) / elapsed
          item.sampledAt = now
          item.sampledBytes = item.received
        }
        if now.timeIntervalSince(item.reportedAt) >= 0.25 {
          item.reportedAt = now
          self.report(item)
        }
      }
    }
  }

  private func detach(_ item: Item) {
    if let download = item.download { byDownload.removeValue(forKey: ObjectIdentifier(download)) }
    item.progress = nil
    item.download = nil
  }

  /// Nothing more comes of a download: its request, page and progress go with it.
  private func end(_ item: Item, _ state: String) {
    item.phase = .done
    item.state = state
    let waiting = item.pending
    item.pending = nil
    waiting?(false)
    detach(item)
    items.removeValue(forKey: item.id)
    if state == "finished", item.repeatable, WebKitHub.shared.remembers(item.profile) {
      finished[item.profile, default: []].insert(Self.address(item))
    }
    report(item)
  }

  func forget(_ profile: String) { finished.removeValue(forKey: profile) }

  private static func address(_ item: Item) -> String { String(item.url.prefix { $0 != "#" }) }

  private func item(for download: WKDownload) -> Item? { byDownload[ObjectIdentifier(download)].flatMap { items[$0] } }

  private func report(_ item: Item) {
    WebKitHub.shared.events?("onDownload", [
      "id": item.id, "url": item.url, "filename": item.filename, "path": item.path, "state": item.state,
      "repeatable": item.repeatable, "checkDuplicate": item.pending != nil,
      "paused": item.phase == .pausing || item.phase == .paused || item.phase == .resuming,
      "received": Double(item.received), "total": Double(item.total), "speed": item.speed, "mimeType": item.mimeType,
      "profile": item.profile, "offTheRecord": false, "staging": item.staging?.path ?? NSNull(),
      "destination": item.final?.path ?? NSNull(), "tabUrl": item.tabURL ?? NSNull(), "referrer": item.referrer ?? NSNull(),
      "suggestedFilename": item.suggestedFilename ?? NSNull(),
    ])
  }

  static let stagingPrefix = ".bay-download-"

  static func makeStaging(in folder: URL, uuid: String) -> URL? {
    let staging = folder.appendingPathComponent(stagingPrefix + uuid, isDirectory: true)
    return mkdir(staging.path, 0o700) == 0 ? staging : nil
  }

  /// Staging folders a crash or a forced quit left in the Downloads folder: a day old or more and not a running
  /// download's. Their partial files go with them.
  static func removeLeftoverStaging(in folder: URL, active: Set<String>, now: Date = Date()) {
    guard let names = try? FileManager.default.contentsOfDirectory(atPath: folder.path) else { return }
    for name in names where name.hasPrefix(stagingPrefix) {
      let uuid = String(name.dropFirst(stagingPrefix.count))
      let path = folder.appendingPathComponent(name).path
      guard UUID(uuidString: uuid) != nil, !active.contains(path),
        let modified = (try? FileManager.default.attributesOfItem(atPath: path))?[.modificationDate] as? Date,
        now.timeIntervalSince(modified) > 24 * 60 * 60
      else { continue }
      _ = removeStaging(path, uuid: uuid, folder: folder.path)
    }
  }

  /// Once a launch: the Downloads folder's leftover staging folders.
  func removeLeftoverStaging() {
    let active = Set(items.values.compactMap { $0.staging?.path })
    let folder = fallbackFolder
    DispatchQueue.global(qos: .utility).async { Self.removeLeftoverStaging(in: folder, active: active) }
  }

  static func plainAbsolute(_ path: String) -> Bool {
    let parts = path.split(separator: "/", omittingEmptySubsequences: false)
    return parts.count > 1 && parts[0].isEmpty && parts.dropFirst().allSatisfy { !$0.isEmpty && $0 != "." && $0 != ".." }
  }

  static func removeStaging(_ path: String, uuid: String, folder: String) -> Bool {
    guard UUID(uuidString: uuid) != nil, plainAbsolute(path), plainAbsolute(folder),
      (path as NSString).deletingLastPathComponent == folder, (path as NSString).lastPathComponent == stagingPrefix + uuid
    else { return false }
    var info = stat()
    guard lstat(folder, &info) == 0, info.st_mode & S_IFMT == S_IFDIR else { return false }
    guard lstat(path, &info) == 0 else { return errno == ENOENT }
    guard info.st_mode & S_IFMT == S_IFDIR else { return false }
    return (try? FileManager.default.removeItem(atPath: path)) != nil
  }

  private static func identity(_ path: String) -> FileIdentity? {
    var info = stat()
    guard lstat(path, &info) == 0 else { return nil }
    return FileIdentity(device: info.st_dev, inode: info.st_ino)
  }

  private static func dropStaging(_ item: Item) {
    guard let staging = item.staging else { return }
    item.staging = nil
    try? FileManager.default.removeItem(at: staging)
  }

  private static func place(_ file: URL, at final: URL, replacing: FileIdentity?) -> URL? {
    if let replacing, identity(final.path) == replacing, rename(file.path, final.path) == 0 { return final }
    let base = final.deletingPathExtension().lastPathComponent
    let ext = final.pathExtension
    for n in 0...9999 {
      let name = n == 0 ? final.lastPathComponent : ext.isEmpty ? "\(base) (\(n))" : "\(base) (\(n)).\(ext)"
      let candidate = final.deletingLastPathComponent().appendingPathComponent(name)
      if renamex_np(file.path, candidate.path, UInt32(RENAME_EXCL)) == 0 { return candidate }
      if errno != EEXIST { return nil }
    }
    return nil
  }

  func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String,
                completionHandler: @escaping (URL?) -> Void) {
    guard let item = item(for: download) else { return completionHandler(nil) }
    if let file = item.stagingFile {
      try? FileManager.default.removeItem(at: file)
      item.path = file.path
      report(item)
      return completionHandler(file)
    }
    let name = Self.safeName(suggestedFilename.isEmpty ? (response.suggestedFilename ?? "download") : suggestedFilename)
    item.suggestedFilename = name
    item.mimeType = response.mimeType ?? ""
    item.total = max(0, response.expectedContentLength)
    let accept = { (target: URL?, replacing: Bool) in
      guard let target, let staging = Self.makeStaging(in: target.deletingLastPathComponent(), uuid: item.uuid) else {
        self.end(item, target == nil ? "cancelled" : "failed")
        completionHandler(nil)
        return
      }
      item.final = target
      item.replaces = replacing ? Self.identity(target.path) : nil
      item.staging = staging
      item.filename = target.lastPathComponent
      let file = staging.appendingPathComponent(item.filename)
      item.path = file.path
      self.report(item)
      completionHandler(file)
    }
    let proceed = { (allowed: Bool) in
      guard allowed else {
        self.detach(item)
        self.items.removeValue(forKey: item.id)
        return completionHandler(nil)
      }
      self.resolveDestination(for: item.profile) { folder, ask in
        guard ask, !WebKitHub.background else { return accept(folder.appendingPathComponent(name), false) }
        let panel = NSSavePanel()
        panel.directoryURL = folder
        panel.nameFieldStringValue = name
        panel.begin { response in accept(response == .OK ? panel.url : nil, true) }
      }
    }
    let address = Self.address(item)
    if item.repeatable, !WebKitHub.background, finished[item.profile]?.contains(address) == true || items.values.contains(where: {
      $0 !== item && $0.profile == item.profile && $0.repeatable && $0.staging != nil && Self.address($0) == address
    }) {
      item.pending = proceed
      report(item)
    } else {
      proceed(true)
    }
  }

  func downloadDidFinish(_ download: WKDownload) {
    guard let item = item(for: download) else { return }
    var state = "failed"
    if let file = item.stagingFile, let final = item.final, let placed = Self.place(file, at: final, replacing: item.replaces) {
      item.path = placed.path
      item.filename = placed.lastPathComponent
      state = "finished"
      let size = ((try? FileManager.default.attributesOfItem(atPath: placed.path))?[.size] as? NSNumber)?.int64Value
      if let size {
        item.received = size
        item.total = size
      }
    }
    Self.dropStaging(item)
    end(item, state)
  }

  func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
    guard let item = item(for: download) else { return }
    switch item.phase {
    case .pausing, .paused:
      detach(item)
      if let resumeData { item.resumeData = resumeData }
      item.phase = .paused
      report(item)
    case .running, .resuming, .done:
      Self.dropStaging(item)
      end(item, (error as NSError).code == NSURLErrorCancelled ? "cancelled" : "failed")
    }
  }

  func handles(_ id: String) -> Bool { id.hasPrefix("wk-download-") }

  func command(_ action: String, id: String) {
    guard let item = items[id] else { return }
    if let decide = item.pending {
      item.pending = nil
      decide(action == "resume")
      return
    }
    switch action {
    case "cancel":
      guard item.phase != .done else { return }
      let download = item.download
      end(item, "cancelled")
      if let download {
        download.cancel { _ in DispatchQueue.main.async { Self.dropStaging(item) } }
      } else {
        Self.dropStaging(item)
      }
    case "pause":
      guard item.phase == .running, let download = item.download else { return }
      item.phase = .pausing
      report(item)
      download.cancel { [weak self] data in
        DispatchQueue.main.async {
          if let data { item.resumeData = data }
          if item.download === download { self?.detach(item) }
          if item.phase == .pausing { item.phase = .paused }
        }
      }
    case "resume":
      guard item.phase == .paused else { return }
      let data = item.resumeData
      let saved = item.request ?? URL(string: item.url).map { URLRequest(url: $0) }
      let request = saved.flatMap { ["GET", "HEAD"].contains(($0.httpMethod ?? "GET").uppercased()) ? $0 : nil }
      guard data != nil || request != nil else {
        Self.dropStaging(item)
        return end(item, "failed")
      }
      item.phase = .resuming
      item.resumeData = nil
      let host = item.webView ?? WebKitHub.shared.resumeHost(for: item.profile)
      let resumed: (WKDownload) -> Void = { [weak self] download in
        DispatchQueue.main.async {
          guard let self else { return }
          guard item.phase == .resuming else { return download.cancel(nil) }
          item.phase = .running
          if data == nil { item.received = 0 }
          item.sampledAt = Date()
          item.sampledBytes = item.received
          self.attach(download, to: item)
          self.report(item)
        }
      }
      if let data { host.resumeDownload(fromResumeData: data, completionHandler: resumed) } else if let request { host.startDownload(using: request, completionHandler: resumed) }
    default: break
    }
  }

  static func safeName(_ name: String) -> String {
    let cleaned = name.replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: ":", with: "_")
    let trimmed = cleaned.trimmingCharacters(in: CharacterSet(charactersIn: ". ").union(.whitespacesAndNewlines))
    return trimmed.isEmpty ? "download" : trimmed
  }
}
