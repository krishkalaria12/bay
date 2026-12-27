import BayCore
import BayDesign
import SwiftUI

@main
struct BayApp: App {
  @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
  @StateObject private var strings: Strings
  @StateObject private var model: AppModel
  @StateObject private var browser: BrowserModel
  @StateObject private var settings: SettingsModel
  #if DEBUG
  @State private var showsChecks = false
  #endif
  private let theme: AppTheme
  /// The first run, while it's on screen.
  @State private var welcome: FirstRun?
  @State private var launched = false
  @Environment(\.scenePhase) private var scenePhase

  init() {
    #if BAY_LAB
    ForegroundLab.seed()
    #endif
    let strings = Strings()
    let model = AppModel(barTitle: strings.t("sync.bar"))
    _strings = StateObject(wrappedValue: strings)
    _model = StateObject(wrappedValue: model)
    let browser = BrowserModel(app: model, strings: strings)
    // Settings keeps the look of the rest of the phone, opened from Private too.
    theme = AppTheme(
      model.preferences.theme, changes: model.$preferences.map(\.theme),
      night: model.$showingPrivate.combineLatest(browser.$covered).map { $0 && !$1 })
    _browser = StateObject(wrappedValue: browser)
    _settings = StateObject(wrappedValue: SettingsModel(app: model, browser: browser, strings: strings))
  }

  @ViewBuilder private var content: some View {
    #if BAY_LAB
    if let mode = ForegroundLab.mode {
      ForegroundRun(browser: browser, mode: mode, onSettings: settings.open)
    } else {
      browserScreen
    }
    #else
    browserScreen
    #endif
  }

  private var browserScreen: some View {
    #if DEBUG
    BrowserScreen(browser: browser, onSettings: settings.open, onChecks: { showsChecks = true })
    #else
    BrowserScreen(browser: browser, onSettings: settings.open)
    #endif
  }

  var body: some Scene {
    WindowGroup {
      ZStack {
        content
          .unspoken(settings.visible || welcome != nil)
        if settings.visible {
          SettingsScreen(settings: settings).transition(.move(edge: .bottom))
        }
        if let welcome {
          FirstRunView(run: welcome).zIndex(1)
        }
      }
      .onAppear(perform: launch)
      .onReceive(model.$syncView) { _ in model.publishWidgetTabs(strings) }
      .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)) { _ in
        model.publishWidgetTabs(strings, afterUnlock: true)
      }
      .onChange(of: model.spaces) { _ in model.publishWidgetTabs(strings) }
      .onChange(of: strings.locale) { _ in model.publishWidgetTabs(strings) }
      .onOpenURL { IncomingLinks.shared.arrive($0.absoluteString) }
      // Settings › General › Show welcome again.
      .onChange(of: model.preferences.welcomed) { welcomed in
        if !welcomed { showWelcome() }
      }
      .animation(.easeOut(duration: 0.35), value: settings.visible)
      .onChange(of: settings.visible) { browser.covered = $0 }
      #if DEBUG
      // The stand-in screens (the engine check, the store check) behind a long press on Settings, for testing.
      .sheet(isPresented: $showsChecks) {
        StoreCheckView()
          .environmentObject(strings)
          .environmentObject(model)
      }
      #endif
      .environmentObject(strings)
      .environmentObject(model)
      .environment(\.switchWords, SwitchWords(on: strings.t("preferences.on"), off: strings.t("settings.swipe.off")))
    }
    .commands { BrowserCommands(strings: strings, browser: browser) }
    .onChange(of: scenePhase) { phase in
      switch phase {
      case .active:
        PrivacyShield.hide()
        #if BAY_LAB
        if ForegroundLab.seeded { return }
        #endif
        model.publishWidgetTabs(strings)
        browser.downloadActivities.refresh()
        model.startSyncing()
        model.refreshBangs()
        if launched {
          cameBack()
          if welcome == nil { takeLinks() }
        }
        // The phone's theme may have changed, which a private page is told of rather than seeing it.
        if browser.inPrivate { browser.preferencesChanged() }
        browser.returnToPreviews()
      case .inactive:
        // An intent may arrive during authentication. Deliver it after the foreground transition.
        LookupInbox.shared.receiver = nil
        IncomingLinks.shared.receiver = nil
        // On the way to the app switcher (or under Control Center): its picture of Bay leaves out a private page.
        if browser.privateShowing { PrivacyShield.show() }
      case .background:
        IncomingLinks.shared.receiver = nil
        LookupInbox.shared.receiver = nil
        if browser.privateShowing { PrivacyShield.show() }
        browser.appLeft()
        model.stopSyncing()
        model.dispatch(.left(now: AppModel.now()))
        model.flush()
      @unknown default:
        break
      }
    }
  }
}

extension BayApp {
  /// Bay opens ready to type (C1): the search card comes up as it starts, over a fresh start page after a long time
  /// away. Not on the run that shows the welcome, which ends on the field itself when it's skipped.
  private func launch() {
    guard !launched else { return }
    launched = true
    browser.downloadActivities.refresh()
    model.sweepClosedTabs()
    let opened = model.store.startFresh(now: AppModel.now(), newTabId: UUID().uuidString)
    guard model.preferences.welcomed else {
      showWelcome()
      return
    }
    if model.preferences.openSearchOnLaunch, !LookupInbox.shared.waiting {
      // Over a page, a new search starts a new tab and leaves the page as it was.
      browser.search(inNewTab: !opened && !(browser.activeTab?.url.isEmpty ?? true))
    }
    takeLinks()
  }

  /// The browser takes links from other apps from now on, starting with one that waited for it. Settings goes first.
  private func takeLinks() {
    guard scenePhase == .active else { return }
    LookupInbox.shared.receiver = { [browser, settings] phrase in
      if browser.presentLookup(phrase) { settings.close() }
    }
    IncomingLinks.shared.receiver = { [browser, settings] url in
      if !browser.handleWidget(url, settings: settings), browser.openIncoming(url) { settings.close() }
    }
  }

  /// Back in front: a fresh start page after a long time away, ready to type too.
  private func cameBack() {
    guard welcome == nil, !browser.privateShowing, model.store.startFresh(now: AppModel.now(), newTabId: UUID().uuidString) else { return }
    browser.overlay = .none
    browser.panel = nil
    settings.close()
    if model.preferences.openSearchOnLaunch, !LookupInbox.shared.waiting { browser.search(inNewTab: false) }
  }

  private func showWelcome() {
    guard welcome == nil else { return }
    settings.close()
    // Links wait under the welcome, and open once it's done.
    IncomingLinks.shared.receiver = nil
    LookupInbox.shared.receiver = nil
    welcome = FirstRun(strings: strings) { [model, browser] openField in
      model.dispatch(.preferences(update: .welcomedNow))
      welcome = nil
      // Skipped early: the glass hands over to the real field.
      if openField, !LookupInbox.shared.waiting { browser.search(inNewTab: false) }
      takeLinks()
    }
  }
}

#if DEBUG
/// The stand-in screen behind Settings until it lands (plan N5): the space's tabs from the core's store, a button that
/// adds one, sync, the link resolver and the engine check, to prove each works end to end.
private struct StoreCheckView: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var model: AppModel
  @State private var showsEngine = false
  @State private var showsGallery = false

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      Text("Bay").font(.largeTitle.weight(.semibold))
      Text(model.tabs.count == 1 ? strings.t("tabs.one") : strings.t("tabs.count", ["count": "\(model.tabs.count)"]))
        .accessibilityIdentifier("tab-count")
      ForEach(model.tabs, id: \.id) { tab in
        Text(tab.url.isEmpty ? "—" : tab.url)
          .font(.footnote)
          .foregroundStyle(tab.id == model.activeTabId ? .primary : .secondary)
      }
      Button(strings.t("tabs.newTab")) {
        let now = AppModel.now()
        let tab = BrowserTab(
          id: UUID().uuidString, url: "https://example.com/\(model.tabs.count)", title: "", favicon: nil,
          createdAt: now, lastVisit: now, snapshot: nil, private: false, spaceId: model.activeSpaceId, folderId: nil
        )
        model.dispatch(.newTab(tab: tab, background: false))
      }
      .accessibilityIdentifier("new-tab")
      SyncCheckView()
      Button {
        model.resolve("https://www.github.com")
      } label: {
        Text(verbatim: "Resolve https://www.github.com")
      }
      .accessibilityIdentifier("resolve-link")
      if let resolved = model.resolved {
        Text(verbatim: resolved).font(.footnote).accessibilityIdentifier("resolved-link")
      }
      Button {
        showsEngine = true
      } label: {
        Text(verbatim: "Engine check")
      }
      .accessibilityIdentifier("engine-check")
      Button {
        showsGallery = true
      } label: {
        Text(verbatim: "Design gallery")
      }
      .accessibilityIdentifier("design-gallery-open")
      Text("Core \(BayCore.version()) · \(strings.locale)")
        .font(.footnote)
        .foregroundStyle(.secondary)
        .accessibilityIdentifier("core-version")
    }
    .padding()
    .fullScreenCover(isPresented: $showsEngine) { EngineCheckView().environmentObject(model) }
    .fullScreenCover(isPresented: $showsGallery) { DesignGallery().environmentObject(strings) }
  }
}

/// A stand-in for Settings › Sync until it lands (plan N5): the status, the devices, pairing by code and joining by
/// the recovery phrase, to prove sync works end to end against the relay.
private struct SyncCheckView: View {
  @EnvironmentObject private var model: AppModel
  @State private var phrase = ""
  @State private var problem: String?

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Text("Sync: \(String(describing: model.syncView.status))")
        .accessibilityIdentifier("sync-status")
      ForEach(model.syncView.devices, id: \.id) { device in
        Text("\(device.name)\(device.current ? " (this phone)" : "")").font(.footnote)
      }
      if case let .waiting(code, digits) = model.syncView.pairing {
        Text(code).font(.title2.monospaced()).accessibilityIdentifier("sync-code")
        Text(digits).accessibilityIdentifier("sync-digits")
      }
      if model.syncView.status == .off {
        Button("Pair with a computer") { model.pair() }.accessibilityIdentifier("sync-pair")
        TextField("Recovery phrase", text: $phrase).accessibilityIdentifier("sync-phrase")
        Button("Join") {
          Task { problem = await model.join(phrase: phrase) }
        }
        .accessibilityIdentifier("sync-join")
        if let problem { Text(problem).font(.footnote).foregroundStyle(.red) }
      } else {
        Button("Sync now") { model.syncNow() }.accessibilityIdentifier("sync-now")
        Button("Leave") { model.leave() }.accessibilityIdentifier("sync-leave")
      }
    }
  }
}
#endif
