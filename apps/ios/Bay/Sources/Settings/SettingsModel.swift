import BayCore
import BayDesign
import BayEngine
import Foundation
import UIKit
import UniformTypeIdentifiers

/// What a sheet over Settings asks or offers.
enum SettingsSheet {
  /// The options of a row with two small arrows.
  case choices(SettingsRow)
  /// The things to do with a row: a saved sign-in, the ways to report a problem.
  case actions(SettingsRow)
  /// A question, and what a yes does.
  case confirm(SettingsConfirm, SettingsAction)
  /// The preferences in a file, or on their way into one.
  case preferences(PreferenceReview)
  /// A site's search shortcut.
  case site(SearchScope)

  /// Tells one page of the sheet from the next.
  var id: String {
    switch self {
    case .choices(let row), .actions(let row): return row.id
    case .confirm(let confirm, _): return "confirm-\(confirm.id)"
    case .preferences: return "preferences"
    case .site(let site): return "site-\(site.host)"
    }
  }
}

/// Settings' state: the pages open over its index, the sheet over them, what its rows report of their own work, and what
/// the core needs to write the pages (`context`). The core writes every page; this runs what its rows ask for
/// (`perform`).
@MainActor
final class SettingsModel: ObservableObject {
  let app: AppModel
  let browser: BrowserModel
  let strings: Strings
  @Published var visible = false
  /// The pages over the index, the one in front last.
  @Published var stack: [SettingsPage] = []
  @Published var sheet: SettingsSheet?
  /// The row a search opened a page at, lit for a moment.
  @Published var lit: String?
  /// What the Clear browsing data page is set to.
  @Published private(set) var clearing = clearChoice(choice: nil, range: nil, kind: nil, on: false)
  /// The home screen icon, or nil where the phone can't change it.
  @Published private(set) var appIcon: AppIcon?
  /// The files app is asked for a preferences file, or for a place to keep one.
  @Published var choosingFile = false
  @Published var savingFile: PreferencesFile?
  @Published private var telemetrySharing: Bool
  @Published private var dailyCount: Bool
  /// The saved sign-ins Passwords lists, read when Settings opens and after one is deleted.
  @Published private var logins: [LoginSummary] = []
  @Published private var reports: [RowReport] = []
  /// Runs once the sheet has gone: what it does may bring a sheet of its own, or the system's.
  private var afterSheet: (() -> Void)?
  let vault: PasswordLock
  private var watch: NSObjectProtocol?

  init(app: AppModel, browser: BrowserModel, strings: Strings) {
    self.app = app
    self.browser = browser
    self.strings = strings
    telemetrySharing = app.telemetry.sharing()
    dailyCount = app.telemetry.dailyCount()
    appIcon = AppIcon.supported ? AppIcon.current : nil
    vault = PasswordLock(strings: strings)
    browser.openSettings = { [weak self] pages in self?.open(at: pages) }
    // Back from the phone's own Settings, Bay may be the default browser.
    watch = NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { if self?.visible == true { self?.objectWillChange.send() } }
    }
  }

  // MARK: Pages

  func open() { open(at: []) }

  func open(at pages: [SettingsPage]) {
    logins = app.logins.summaries()
    vault.lock()
    clearing = clearChoice(choice: nil, range: nil, kind: nil, on: false)
    reports.removeAll { $0.status != .busy }
    stack = pages
    visible = true
  }

  func close() {
    sheet = nil
    lit = nil
    visible = false
  }

  func push(_ page: SettingsPage) {
    guard stack.last != page else { return }
    stack.append(page)
  }

  func pop() {
    if !stack.isEmpty { stack.removeLast() }
  }

  /// Opens the page a search found something on, with the row lit there.
  func show(_ pages: [SettingsPage], lighting row: String) {
    found()
    stack = pages
    lit = row
  }

  /// A row used where a search found it. One that only tells something is shown on its page.
  func use(_ found: SettingsFound, in pages: [SettingsPage]) {
    switch found.row.kind {
    case .info where !pages.isEmpty: return show(pages, lighting: found.row.id)
    case .page(let page): stack = settingsPath(page: page)
    default: tap(found.row)
    }
    self.found()
  }

  /// Something a search found was used.
  func found() {
    browser.count(.settingsFound)
  }

  // MARK: What the core writes the pages from

  var context: SettingsContext {
    let prefs = app.preferences
    return SettingsContext(
      locale: strings.locale,
      platform: .ios,
      version: version,
      prefs: prefs,
      engines: builtInEngines().map { EngineChoice(id: $0.id, name: $0.name) },
      blockerDetail: blockerDetail,
      telemetrySharing: telemetrySharing,
      dailyCount: dailyCount,
      wallpaperName: strings.t("settings.wallpapers.\(prefs.wallpaper)"),
      appIconName: appIcon.map { strings.t($0.label) },
      language: LanguageState(saved: strings.saved, current: strings.locale, device: strings.device),
      defaultBrowser: DefaultBrowserStatus.current,
      openTabCount: UInt32(openTabs.count),
      logins: logins,
      crashCount: UInt32(app.crashLog.reports().count),
      clear: clearing,
      engineClears: EngineClears(ranged: true, cacheAlone: true),
      reports: reports,
      activeSpaceId: app.activeSpaceId,
      sync: app.spaceSyncView,
      now: AppModel.now())
  }

  /// The version Bay shows in About and puts on problem reports.
  private var version: String {
    Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
  }

  /// What Privacy says about the blocker under its switch.
  private var blockerDetail: String {
    switch app.blockerStatus {
    case .ready(let lists): return strings.t("settings.blocker.ready", ["lists": "\(lists)"])
    case .loading: return strings.t("settings.blocker.loading")
    case .failed: return strings.t("settings.blocker.failed")
    case .off: return strings.t("settings.blocker.off")
    }
  }

  /// The tabs an export writes: every space's pages, and no private ones.
  private var openTabs: [BrowserTab] {
    app.allTabs.filter { !$0.url.isEmpty && !$0.private }
  }

  /// Says in its own row how the work a row started is going. A tick goes by itself.
  func report(_ row: String, _ status: RowStatus?, _ detail: String? = nil) {
    reports.removeAll { $0.row == row }
    guard let status else { return }
    let report = RowReport(row: row, status: status, detail: detail)
    reports.append(report)
    if let detail { UIAccessibility.post(notification: .announcement, argument: detail) }
    guard status == .done else { return }
    Task { [weak self] in
      try? await Task.sleep(nanoseconds: 3_000_000_000)
      self?.reports.removeAll { $0 == report }
    }
  }

  // MARK: Rows

  /// A tapped row: opens its page or its sheet, or does what it says, asking first where that can't be taken back.
  func tap(_ row: SettingsRow) {
    guard row.status != .busy else { return }
    switch row.kind {
    case .page(let page): push(page)
    case .choices: sheet = .choices(row)
    case .toggle(let on, let whenOn, let whenOff): perform(on ? whenOff : whenOn)
    case .sheet(let actions):
      guard actions.contains(where: \.opensVault) else { return sheet = .actions(row) }
      vault.unlock { [weak self] in self?.sheet = .actions(row) }
    case .action(let action):
      if let confirm = row.confirm { sheet = .confirm(confirm, action) } else { perform(action) }
    case .info: break
    }
  }

  /// A row of a sheet: its question comes up in the same sheet, and anything else runs once the sheet is away.
  func tap(_ action: SheetAction) {
    if let confirm = action.confirm { sheet = .confirm(confirm, action.action) } else { performAfterSheet(action.action) }
  }

  func performAfterSheet(_ action: SettingsAction) {
    leaveSheet { [weak self] in self?.perform(action) }
  }

  func leaveSheet(_ then: @escaping () -> Void) {
    afterSheet = then
    sheet = nil
  }

  func sheetClosed() {
    let next = afterSheet
    afterSheet = nil
    next?()
  }

  /// Does what a row asks.
  func perform(_ action: SettingsAction) {
    switch action {
    case .change(let update): app.dispatch(.preferences(update: update))
    case .chooseEngine(let id): app.dispatch(.searchEngine(id: id, customUrl: nil))
    case .useCustomEngine(let url): app.dispatch(.searchEngine(id: "custom", customUrl: url))
    case .setArchiveAfterDays(let days): app.dispatch(.archiveDays(days: days))
    case .setTelemetry(let on): telemetrySharing = app.telemetry.setSharing(on: on, nowMs: AppModel.now())
    case .setDailyCount(let on): dailyCount = app.telemetry.setDailyCount(on: on, nowMs: AppModel.now())
    case .setBlockContent(let on): app.dispatch(.blockContent(enabled: on))
    case .resumeBlocking(let host): app.dispatch(.pauseBlocking(host: host, paused: false))
    case .setLockPrivateTabs(let on): app.dispatch(.lockPrivateTabs(enabled: on))
    case .setLanguage(let locale): strings.choose(locale)
    case .makeDefault: DefaultBrowserStatus.openSetting()
    // The browser's own sheet opens over Settings.
    case .import: browser.panel = .import
    case .importPreferences:
      report("importPreferences", nil)
      choosingFile = true
    case .exportPreferences:
      report("exportPreferences", nil)
      review(app.store.preferenceExport(), importing: false)
    case .exportTabs: exportTabs()
    case .forgetLogin(let login):
      if app.logins.forget(origin: login.origin, username: login.username) {
        logins = app.logins.summaries()
      }
    case .copyUsername(let login): copy(login.username, secret: false)
    case .copyPassword(let login):
      vault.unlock { [weak self] in
        guard let self, let saved = app.logins.list().first(where: { $0.origin == login.origin && $0.username == login.username }) else { return }
        copy(saved.password, secret: true)
      }
    case .setClearRange(let range): clearing = clearChoice(choice: clearing, range: range, kind: nil, on: false)
    case .setClearKind(let kind, let on): clearing = clearChoice(choice: clearing, range: nil, kind: kind, on: on)
    case .clear(let choice): clear(choice)
    case .shareReport: shareReport()
    case .showWelcome: app.dispatch(.welcomeAgain)
    case .openLink(let url):
      close()
      browser.openTab(url)
    case .openSyncedTab(let space, let device, let url):
      close()
      browser.reviewHandoff(space: space, device: device, url: url)
    case .syncNow: app.syncNow()
    case .setSyncType(let kind, let on): app.sync.setType(kind: kind, on: on)
    case .leaveSync: app.leave()
    }
  }

  /// Puts an icon on the home screen; when iOS refuses, the picker goes back to the icon that stayed.
  func chooseAppIcon(_ icon: AppIcon) {
    guard let before = appIcon, icon != before else { return }
    appIcon = icon
    Task {
      do { try await icon.apply() } catch { appIcon = before }
    }
  }

  // MARK: Clearing

  /// Clears what the page says. The store clears the lists it keeps, then the engine what sites kept. Pages that would
  /// write it all again are taken down first; the one showing loads afresh after.
  private func clear(_ choice: ClearChoice) {
    guard !reports.contains(where: { $0.row == "clear" && $0.status == .busy }) else { return }
    report("clear", .busy)
    if choice.kinds.contains(.tabs) || choice.kinds.contains(.cookies) { browser.closeAllPages() }
    let engine = app.store.clearBrowsingData(choice: choice, newTabId: UUID().uuidString, now: AppModel.now())
    if engine.reading { app.reading.clearSpace(space: nil) }
    app.sweepClosedTabs()
    Task {
      do {
        // A suspended tab's list of pages is history, and its typed text is site data.
        try await Engine.clearData(
          profiles: engine.profiles, cookies: engine.cookies, cache: engine.cache,
          since: engine.since.map { Date(timeIntervalSince1970: TimeInterval($0) / 1000) },
          tabStates: engine.cookies || choice.kinds.contains(.history))
        report("clear", .done)
        browser.count(.dataCleared)
      } catch {
        report("clear", .failed)
      }
      browser.refreshMounted()
    }
  }

  // MARK: Copies, files and reports

  /// Copies a sign-in's name or password. A password stays off the owner's other devices and leaves the clipboard by
  /// itself.
  private func copy(_ text: String, secret: Bool) {
    var options: [UIPasteboard.OptionsKey: Any] = [:]
    if secret { options = [.localOnly: true, .expirationDate: Date(timeIntervalSinceNow: 90)] }
    UIPasteboard.general.setItems([[UTType.utf8PlainText.identifier: text]], options: options)
    browser.showToast(strings.t("welcome.copied"))
  }

  func review(_ plan: PreferencePlan, importing: Bool) {
    sheet = .preferences(PreferenceReview(plan: plan, importing: importing, rows: plan.rows(locale: strings.locale)))
  }

  /// The open tabs' addresses, one a line, without their tracking parameters.
  private func exportTabs() {
    let urls = openTabs.map { cleanUrl(url: $0.url) }
    guard !urls.isEmpty else { return }
    present(UIActivityViewController(activityItems: [urls.joined(separator: "\n")], applicationActivities: nil))
  }

  /// Shares the crashes kept, or says there were none.
  private func shareReport() {
    let text = app.crashLog.text(version: version) ?? strings.t("crash.none")
    present(UIActivityViewController(activityItems: [text], applicationActivities: nil))
  }
}

extension SheetAction {
  /// It hands out a saved password, so the phone's owner has to be the one asking.
  fileprivate var opensVault: Bool {
    if case .copyPassword = action { return true }
    return false
  }
}

/// Presents a view controller over whatever is on screen.
@MainActor
func present(_ controller: UIViewController) {
  let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).first { $0.isKeyWindow }
  var top = window?.rootViewController
  while let presented = top?.presentedViewController { top = presented }
  // An iPad shows a share sheet from a point.
  if let popover = controller.popoverPresentationController, let view = top?.view {
    popover.sourceView = view
    popover.sourceRect = CGRect(x: view.bounds.midX, y: view.bounds.maxY, width: 0, height: 0)
  }
  top?.present(controller, animated: true)
}
