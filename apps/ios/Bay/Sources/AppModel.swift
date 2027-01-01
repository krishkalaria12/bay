import BayCore
import BayEngine
import Foundation
import ImageIO
import UIKit

/// The app's view of the core: the browser store's slices screens read, and sync's view, refreshed whenever either
/// changes. Every change goes through the core; nothing here edits state of its own.
@MainActor
final class AppModel: ObservableObject {
  let store: BrowserStore
  let reading: ReadingProgress
  /// Fetches sites' icons from the sites themselves into the documents folder; `favicons` lists what it has kept.
  let iconFetcher: Favicons
  let sync: PhoneSync
  let http = URLSessionHttp()
  let telemetry: PhoneTelemetry
  /// The crashes kept for Settings › Report a problem.
  let crashLog: CrashLog
  private let crashWatch: CrashWatch?
  @Published private(set) var spaces: [BrowserSpace] = []
  @Published private(set) var activeSpaceId = ""
  /// The tab showing; empty while Private shows and has none open.
  @Published private(set) var activeTabId = ""
  /// Private is on screen in place of a space. `activeSpaceId` is then the space underneath, which leaving goes back to.
  @Published private(set) var showingPrivate = false
  @Published private(set) var privateTabCount = 0
  /// The tabs of the side showing, a space's or Private's, in list order.
  @Published private(set) var tabs: [BrowserTab] = []
  /// Every space's tabs, read once a change: decoding them from the store costs a pass over every tab, which code that
  /// asks often (a page's events, the mini player) shouldn't pay each time.
  private(set) var allTabs: [BrowserTab] = []
  @Published private(set) var preferences: BrowserPreferences
  @Published private(set) var wallpaperPhoto: WallpaperPhoto?

  var wallpaperDark: Bool? {
    preferences.wallpaper == .photo ? wallpaperPhoto?.contrast.darkSurface : nil
  }

  func selectWallpaper(_ photo: WallpaperPhoto) {
    wallpaperPhoto = photo
    dispatch(.wallpaper(id: .photo, photo: WallpaperPhoto.file.absoluteString))
  }
  @Published private(set) var syncView: SyncView
  /// Where the link check's link ended, while the stand-in screens prove the HTTP client.
  @Published private(set) var resolved: String?
  /// Downloads, newest first.
  @Published private(set) var downloads: [DownloadItem] = []
  /// The space's pinned pages: Essentials and rows.
  @Published private(set) var pinBadges: [String: PinBadge] = [:]
  @Published private(set) var pins: [PinnedSite] = []
  private(set) var tabPairs: [TabPair] = []
  private(set) var tabGroups: [TabGroup] = []
  private(set) var pinTabs: [String: String] = [:]
  /// The space's folders of pinned rows.
  @Published private(set) var folders: [BrowserFolder] = []
  /// Saved site icons (local file addresses) by host.
  @Published private(set) var favicons: [String: String] = [:]
  /// What the content blocker is doing, for Settings.
  @Published private(set) var blockerStatus: ContentBlocker.Status = .off
  private var blocker: ContentBlocker?
  /// Sign-ins saved from the HTTP sign-in sheet, in the keychain.
  let logins: SavedLogins
  let loginSecrets = KeychainSecrets()
  /// Whether the engine keeps the private session for tabs whose views are unloaded.
  private var privateSession = false
  /// The store's revision: sheets that read the store directly (history, the archive, bookmarks) redraw when it moves.
  @Published private(set) var revision: UInt64 = 0
  /// The revision each part of the store was last read at.
  private(set) var revisions = StoreRevisions(
    store: 0, spaces: 0, tabs: 0, pins: 0, preferences: 0, downloads: 0, favicons: 0, bookmarks: 0, history: 0, archive: 0)
  private var loaded = false
  /// Hears each download update once the store has it, for the download toast.
  var downloadUpdated: ((DownloadEvent) -> Void)?
  /// Hears the system's media controls (lock screen, Control Center): the screen showing the media sets it.
  var mediaControl: ((MediaControl) -> Void)?

  /// How often the phone syncs while Bay is in front, and how long after a change.
  private static let cycleInterval: UInt64 = 30_000_000_000
  private static let afterChange: UInt64 = 3_000_000_000
  private static let pairingPoll: UInt64 = 2_000_000_000

  private var cycles: Task<Void, Never>?
  private var kick: Task<Void, Never>?
  private var pairing: Task<Void, Never>?

  init(barTitle: String, isolatedDocuments: String? = nil) {
    let documents = isolatedDocuments ?? FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].path
    reading = ReadingProgress(documentsDir: documents)
    crashLog = CrashLog(documentsDir: documents)
    telemetry = PhoneTelemetry(
      documentsDir: documents, platform: .ios,
      version: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "",
      osVersion: UIDevice.current.systemVersion,
      production: Bundle.main.bundleIdentifier == "in.krishkalaria.bay.mobile", nowMs: Self.now())
    crashWatch = isolatedDocuments == nil ? CrashWatch(log: crashLog, telemetry: telemetry) : nil
    logins = SavedLogins(secrets: loginSecrets)
    store = BrowserStore.open(documentsDir: documents, newTabId: UUID().uuidString, now: Self.now())
    sync = PhoneSync(
      store: store, http: http, secrets: KeychainSecrets(), documentsDir: documents,
      deviceName: UIDevice.current.name, barTitle: barTitle, relayUrl: nil
    )
    preferences = store.preferences()
    syncView = sync.view()
    iconFetcher = Favicons(store: store, http: http, documentsDir: documents)
    store.observe(observer: StoreChanges(model: self))
    // A disposable lab store must not replace the running app's engine callbacks or start network work.
    if isolatedDocuments != nil {
      refresh()
      return
    }
    // Downloads keep reporting after their tab closes, so the store hears them here.
    Engine.start(
      downloads: { [weak self, store] update in
        _ = store.dispatch(action: .download(update: update, now: Self.now()))
        Task { @MainActor in self?.downloadUpdated?(update) }
      },
      media: { [weak self] control in self?.mediaControl?(control) }
    )
    sync.attachReading(reading: reading, telemetry: telemetry)
    sync.observe(observer: SyncChanges(model: self))
    blocker = ContentBlocker(lists: FilterListStore(documentsDir: documents), http: http) { [weak self] status in self?.blockerStatus = status }
    refresh()
    if preferences.wallpaperPhoto != nil {
      Task { [weak self] in
        let photo = await Task.detached(priority: .utility) { WallpaperPhoto.decode(WallpaperPhoto.file, save: false) }.value
        if self?.wallpaperPhoto == nil { self?.wallpaperPhoto = photo }
      }
    }
    // The icons of sites Bay shows without one, once a launch.
    Task { [iconFetcher, telemetry] in
      let requests = await iconFetcher.fillKnown()
      telemetry.iconFill(requests: requests, nowMs: Self.now())
    }
  }

  /// Milliseconds since 1970, as the store's timestamps are.
  static func now() -> Int64 {
    Int64(Date().timeIntervalSince1970 * 1000)
  }

  @discardableResult
  /// The model follows the change at once, so the code that dispatched it reads the new state: the store's own notice
  /// comes a turn later.
  func dispatch(_ action: Action) -> Bool {
    if case .clearHistory(let spaceId) = action { reading.clearSpace(space: spaceId) }
    let changed = store.dispatch(action: action)
    if changed { refresh() }
    return changed
  }

  func openHistoryTabs(_ urls: [String]) -> [String] {
    let opened = store.openHistoryTabs(spaceId: activeSpaceId, urls: urls, now: Self.now())
    if !opened.isEmpty { refresh() }
    return opened
  }

  func restoreTabs(_ ids: [String]) -> UInt32 {
    guard store.activeSpaceId() == activeSpaceId else { return 0 }
    let restored = store.restoreTabs(ids: ids, now: Self.now())
    if restored > 0 { refresh() }
    return restored
  }

  func moveBookmarks(_ ids: [String], to folder: String) {
    if store.moveBookmarks(ids, to: folder, spaceId: activeSpaceId) { refresh() }
  }

  func jumpTab(forward: Bool) -> Bool {
    guard store.jumpTab(forward: forward, now: Self.now()) else { return false }
    refresh()
    return true
  }

  func editTabs(_ action: Action) -> TabEdit? {
    guard let edit = store.editTabs(action: action) else { return nil }
    refresh()
    return edit
  }

  func undoTabEdit(_ edit: TabEdit) {
    guard store.undoTabEdit(edit: edit) else { return }
    refresh()
    if tabs.first(where: { $0.id == activeTabId })?.private == false {
      telemetry.browserAction(action: .editUndone, nowMs: Self.now())
    }
  }

  func closeTabs(_ ids: [String], fallback: BrowserTab, archive: Bool) -> TabClose? {
    let close = store.closeTabs(ids: ids, fallback: fallback, archive: archive, now: Self.now())
    refresh()
    return close
  }

  func archiveSpace() -> TabClose? {
    let close = store.archiveSpace(spaceId: activeSpaceId, newTabId: UUID().uuidString, now: Self.now())
    refresh()
    return close
  }

  /// The private tab last shown, or Private's empty tab view, in place of the space.
  func showPrivate() -> Bool { changed(store.showPrivate()) }

  /// Back to the space and the tab underneath. The private tabs stay open.
  func leavePrivate() -> Bool { changed(store.leavePrivate()) }

  /// Closes private tabs for good, and says how many there were: nothing is kept to bring them back.
  func closePrivateTabs(_ ids: [String]) -> Int {
    let count = Int(store.closePrivateTabs(ids: ids))
    if count > 0 { refresh() }
    return count
  }

  /// Opens `tab` on its own side, and closes the empty tab it was asked for from, in one change.
  func openAcross(_ tab: BrowserTab, leaving id: String) -> Bool { changed(store.openAcross(tab: tab, leaving: id)) }

  private func changed(_ done: Bool) -> Bool {
    if done { refresh() }
    return done
  }

  func undoClose(_ close: TabClose) {
    let count = store.undoClose(close: close)
    guard count > 0 else { return }
    refresh()
    telemetry.tabsReopened(count: count, nowMs: Self.now())
  }

  /// Follows a link's redirects without opening it, as the link menu will.
  func resolve(_ url: String) {
    Task { resolved = await resolveLink(http: http, url: url) ?? "no answer" }
  }

  /// Saves at once: as the app leaves the foreground.
  func flush() {
    try? store.flush()
  }

  // MARK: Bangs

  /// The bang list: the one saved here (or Bay's own), and a newer one once a day.
  private var bangs: BangList?

  /// Puts the saved bang list in use, and asks for a newer one when a day has gone by.
  func refreshBangs() {
    let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].path
    let known = bangs
    Task.detached(priority: .utility) { [http, weak self] in
      let list = known ?? BangList.open(documentsDir: documents)
      if known == nil { await MainActor.run { self?.bangs = list } }
      let now = { Int64(Date().timeIntervalSince1970 * 1000) }
      guard let request = list.request(now: now()), let response = try? await http.send(request: request) else { return }
      _ = list.answer(response: response, now: now())
    }
  }

  // MARK: Sync

  /// Syncs every half minute while Bay is in front.
  func startSyncing() {
    cycles?.cancel()
    cycles = Task { [sync, telemetry, http] in
      while !Task.isCancelled {
        // Let an in-flight delivery complete when the app leaves the foreground.
        Task { await telemetry.tick(http: http, nowMs: Self.now()) }
        await sync.syncNow()
        try? await Task.sleep(nanoseconds: Self.cycleInterval)
      }
    }
  }

  func stopSyncing() {
    cycles?.cancel()
    kick?.cancel()
  }

  func syncNow() {
    Task { [sync] in await sync.syncNow() }
  }

  /// Shows a code and asks every two seconds whether a computer has let this phone in.
  func pair() {
    pairing?.cancel()
    pairing = Task { [sync] in
      var state = await sync.startPairing()
      while !Task.isCancelled, case .waiting = state {
        try? await Task.sleep(nanoseconds: Self.pairingPoll)
        guard let next = await sync.pollPairing() else { return }
        state = next
      }
    }
  }

  func cancelPairing() {
    pairing?.cancel()
    sync.cancelPairing()
  }

  /// Joins with the recovery phrase; the problem with it when it doesn't read.
  func join(phrase: String) async -> String? {
    do {
      try await sync.joinWithPhrase(text: phrase)
      return nil
    } catch {
      return "\(error)"
    }
  }

  private(set) var leavingSync = false

  func leave() {
    guard !leavingSync else { return }
    leavingSync = true
    clearWidgetTabs()
    Task {
      await sync.leave()
      leavingSync = false
    }
  }

  /// Deletes the pictures and saved page states of tabs that are gone from the tabs and the archive both. When the tabs
  /// couldn't be read, everything stays.
  func sweepClosedTabs() {
    if case .unreadable = store.loadOutcome() { return }
    let kept = store.tabs() + spaces.flatMap { store.archive(spaceId: $0.id).map(\.tab) }
    let (pictures, states) = (kept.compactMap(\.snapshot), kept.map(\.id))
    Task.detached(priority: .utility) {
      Engine.pruneSnapshots(keeping: pictures)
      Engine.pruneTabStates(keeping: states)
    }
  }

  // MARK: Changes

  fileprivate func storeChanged() {
    // A change dispatched from here has been followed already.
    if store.revision() != revision { refresh() }
    // A change to what syncs: a cycle a moment later, once a burst of changes has settled.
    kick?.cancel()
    kick = Task { [sync] in
      try? await Task.sleep(nanoseconds: Self.afterChange)
      guard !Task.isCancelled else { return }
      await sync.syncNow()
    }
  }

  fileprivate func syncChanged(_ view: SyncView) {
    syncView = view
  }

  /// Reads back the parts of the store that moved since the last time, and publishes only those.
  private func refresh() {
    // Noted first: a change landing while this reads still moves the revision past it, so its notice reads again.
    let now = store.revisions()
    let (before, first) = (revisions, !loaded)
    func moved(_ part: KeyPath<StoreRevisions, UInt64>) -> Bool { first || before[keyPath: part] != now[keyPath: part] }
    (revisions, loaded) = (now, true)
    if moved(\.spaces) { spaces = store.spaces() }
    let (oldSpace, wasPrivate) = (activeSpaceId, showingPrivate)
    if moved(\.tabs) { readTabs(at: now.store) }
    let elsewhere = oldSpace != activeSpaceId || wasPrivate != showingPrivate
    if moved(\.preferences) {
      preferences = store.preferences()
      blocker?.follow(preferences)
    }
    if moved(\.downloads) { downloads = store.downloads() }
    // Private shows nothing of the space underneath.
    let space = showingPrivate ? nil : activeSpaceId
    if moved(\.pins) || elsewhere {
      pins = space.map(store.pinnedSites) ?? []
      tabPairs = space.map(store.tabPairs) ?? []
      tabGroups = space.map(store.tabGroups) ?? []
      pinTabs = pins.isEmpty ? [:] : store.pinTabs(spaceId: activeSpaceId)
      folders = space.map(store.folders) ?? []
    }
    // The badges come from the titles of the tabs on the pins' pages, and a site's setting hides them.
    if moved(\.pins) || moved(\.tabs) || moved(\.preferences) {
      let badges = pins.isEmpty ? [:] : store.pinBadges(spaceId: activeSpaceId)
      if badges != pinBadges { pinBadges = badges }
    }
    if moved(\.favicons) {
      let icons = store.favicons()
      // Clearing history or browsing data drops icons: their files go too.
      if icons.count < favicons.count { iconFetcher.forgetDropped() }
      favicons = icons
    }
    revision = now.store
  }

  private func readTabs(at seen: UInt64) {
    let space = store.activeSpaceId()
    if space != activeSpaceId { activeSpaceId = space }
    let hidden = store.showingPrivate()
    let (side, updatedTabs) = store.tabsForRefresh(
      spaceCount: spaces.count, activeSpaceId: activeSpaceId, showingPrivate: hidden, revision: seen)
    // An empty Private has no tab. The store then still names the space's, whose page has no place on this side.
    let active = store.activeTabId()
    let shown = hidden && !side.contains { $0.id == active } ? "" : active
    if shown != activeTabId { activeTabId = shown }
    tabs = side
    if hidden != showingPrivate { showingPrivate = hidden }
    // A move (including Undo) can change the profile of a sleeping page with no EngineView.
    if !allTabs.elementsEqual(updatedTabs, by: { $0.id == $1.id && $0.spaceId == $1.spaceId }) {
      let previous = allTabs.reduce(into: [String: String]()) { $0[$1.id] = $1.spaceId }
      for tab in updatedTabs {
        if let space = previous[tab.id], space != tab.spaceId { Engine.discardTabState(tab.id) }
      }
    }
    allTabs = updatedTabs
    let count = Int(store.privateTabCount())
    if count != privateTabCount { privateTabCount = count }
    let hasPrivate = count > 0
    if hasPrivate != privateSession {
      privateSession = hasPrivate
      Engine.setPrivateSessionActive(hasPrivate)
    }
  }
}

extension BrowserStore {
  /// In a single space the two lists often coincide. Share the decoded array only if every row belongs
  /// to that space and the store hasn't changed since refresh began. Rust compares space IDs byte for byte.
  func tabsForRefresh(spaceCount: Int, activeSpaceId: String, showingPrivate: Bool, revision seen: UInt64)
    -> (side: [BrowserTab], all: [BrowserTab])
  {
    guard !showingPrivate, spaceCount == 1 else { return (sideTabs(), tabs()) }
    let all = tabs()
    // The core appends private tabs last, so check that end first.
    guard all.reversed().allSatisfy({ !$0.private && $0.spaceId.utf8.elementsEqual(activeSpaceId.utf8) }),
      revision() == seen else { return (sideTabs(), all) }
    return (all, all)
  }
}

/// Hears the store's changes on whatever thread made them and refreshes the model on the main one.
private final class StoreChanges: StoreObserver, @unchecked Sendable {
  private weak var model: AppModel?

  init(model: AppModel) {
    self.model = model
  }

  func changed(revision _: UInt64) {
    Task { @MainActor [weak model] in model?.storeChanged() }
  }
}

private final class SyncChanges: SyncObserver, @unchecked Sendable {
  private weak var model: AppModel?

  init(model: AppModel) {
    self.model = model
  }

  func changed(view: SyncView) {
    Task { @MainActor [weak model] in model?.syncChanged(view) }
  }
}

/// One bounded local image shared by every card. Never read an arbitrary file URL supplied by preferences.
struct WallpaperPhoto: Sendable {
  let image: UIImage
  let contrast: WallpaperContrast

  static var file: URL {
    FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("BayWallpaper.png")
  }

  /// ImageIO applies EXIF orientation and downsamples before decoding. The PNG copy contains no source metadata.
  static func decode(_ url: URL, save: Bool) -> WallpaperPhoto? {
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceThumbnailMaxPixelSize: 2048, kCGImageSourceShouldCacheImmediately: true,
    ]
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
    let side = 32
    var pixels = [UInt32](repeating: 0, count: side * side)
    let drawn = pixels.withUnsafeMutableBytes { bytes -> Bool in
      let layout = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
      guard let context = CGContext(data: bytes.baseAddress, width: side, height: side, bitsPerComponent: 8,
        bytesPerRow: side * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: layout) else { return false }
      context.interpolationQuality = .none
      context.draw(image, in: CGRect(x: 0, y: 0, width: side, height: side))
      return true
    }
    guard drawn else { return nil }
    // Core Graphics emits premultiplied ARGB. Android's getPixel and the shared sampler use straight alpha.
    let samples = pixels.map { pixel -> UInt32 in
      let alpha = pixel >> 24
      guard alpha > 0, alpha < 255 else { return pixel }
      func channel(_ shift: UInt32) -> UInt32 { min(255, ((pixel >> shift) & 255) * 255 / alpha) << shift }
      return (alpha << 24) | channel(16) | channel(8) | channel(0)
    }
    guard let contrast = wallpaperContrast(samples: samples) else { return nil }
    let photo = UIImage(cgImage: image)
    if save {
      guard let data = photo.pngData() else { return nil }
      do {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: file, options: .atomic)
      } catch { return nil }
    }
    return WallpaperPhoto(image: photo, contrast: contrast)
  }
}
