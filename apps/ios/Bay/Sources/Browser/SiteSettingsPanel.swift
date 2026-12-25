import BayCore
import BayDesign
import CoreText
import SwiftUI

/// This site's own choices, titled with its host: what blocking did here first, then the switches for how Bay shows it
/// (the desktop site leading), its font and zoom, which kinds of blocking run here, what was downloaded from it, the
/// connection, and Bay's Settings at the foot. The font list and the blocking groups sit a step away.
struct SiteSettingsPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let onSettings: () -> Void
  @State private var page = Page.main

  @State private var removal: BrowserModel.SiteRemoval?
  private enum Page { case main, font, blocking, repair, routes }

  var body: some View {
    // Asking before a site's data goes is one step further in than the repairs it's among.
    SheetLevels(Step(page: page, asking: removal != nil), depth: page == .main ? 0 : removal == nil ? 1 : 2) { shown }
  }

  private struct Step: Hashable {
    let page: Page
    let asking: Bool
  }

  @ViewBuilder private var shown: some View {
    switch page {
    case .main: main
    case .font: fontChoices
    case .blocking: blockingChoices
    case .routes:
      if browser.activeTab?.private == false, let domain = linkDomain(url: browser.activeUrl) {
        SpaceRoutes(domain: domain, back: { page = .main }, close: { browser.panel = nil })
          .onChange(of: browser.activeUrl) { _ in page = .main }
      } else { main }
    case .repair:
      repairChoices
        .onChange(of: browser.activeUrl) { _ in page = .main; removal = nil }
        .onChange(of: app.activeTabId) { _ in page = .main; removal = nil }
        .onChange(of: browser.activeTab?.spaceId) { _ in page = .main; removal = nil }
    }
  }

  private var main: some View {
    let url = browser.activeUrl
    let setting = browser.siteSetting
    let blocking = browser.blocking
    let title = siteName(url: url)
    let swipe = setting.swipe ?? app.preferences.swipeToNavigate
    let changed =
      setting.textSize != nil || setting.reader || setting.desktopMode || setting.swipe != nil || setting.font != nil || setting.fullscreen
      || setting.forceDark || !setting.miniPlayer || setting.hideUnread
    let downloaded = app.store.downloadsFrom(pageUrl: url)
    return PanelSheet(
      title: title, testID: "site-settings", words: strings.sheetWords(title), onClose: { browser.panel = nil },
      header: AnyView(
        HStack(spacing: Space.sm) {
          if !url.isEmpty { SiteIcon(url: url, size: 22) }
          BayText(title, variant: .headline, weight: .semibold).lineLimit(1).accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("site-settings-host")
        }
        .frame(maxWidth: .infinity, minHeight: 36)
        .environmentObject(app))
    ) {
      VStack(spacing: Space.md) {
        // What blocking did on this page, and a way to see it as the site made it: moved here from the page menu.
        if blocking != .off {
          BlockingCard(browser: browser, blocking: blocking) {
            browser.panel = nil
            browser.restoreOriginal()
          }
        }
        if isWebUrl(value: url) {
          RowGroup {
            if browser.activeTab?.private == false, linkDomain(url: url) != nil {
              let target = app.store.spaceRoute(url: url, privately: false)?.spaceId
              let name = app.spaces.first { $0.id == target }.map { spaceName($0, strings) }
              ActionRow(strings.t("routes.title"), testID: "site-routes", icon: .tabs,
                        value: name ?? strings.t("routes.current"), choice: true) { page = .routes }
              RowDivider()
            }
            ActionRow(strings.t("site.repair"), testID: "site-repair", icon: .reload, chevron: true) { page = .repair }
          }
        }
        // How Bay behaves here, the desktop site leading.
        RowGroup {
          ActionRow(strings.t("site.desktop"), testID: "site-desktop", icon: .desktop, toggle: setting.desktopMode) {
            browser.setDesktop(!setting.desktopMode)
          }
          RowDivider()
          ActionRow(strings.t("site.forceDark"), testID: "site-force-dark", icon: .dark, badge: strings.t("site.beta"), toggle: setting.forceDark) {
            browser.changeSiteSetting { $0.forceDark = !setting.forceDark }
          }
          RowDivider()
          ActionRow(
            strings.t("site.fullscreen"), testID: "site-fullscreen", icon: .fullscreen,
            detail: setting.fullscreen ? strings.t("site.fullscreen.note") : nil, toggle: setting.fullscreen
          ) { browser.changeSiteSetting { $0.fullscreen = !setting.fullscreen } }
          RowDivider()
          // On is Anywhere, off is the edges only; Settings keeps the full choice, Off included.
          ActionRow(strings.t("site.swipeAnywhere"), testID: "site-swipe", icon: .swipe, toggle: swipe == .anywhere) {
            // Back on the global choice, the site keeps none of its own (and has nothing to reset).
            let next: SwipeMode = swipe == .anywhere ? .edges : .anywhere
            browser.changeSiteSetting { $0.swipe = next == app.preferences.swipeToNavigate ? nil : next }
          }
          RowDivider()
          ActionRow(strings.t("site.miniPlayer"), testID: "site-mini-player", icon: .pip, toggle: setting.miniPlayer) {
            browser.changeSiteSetting { $0.miniPlayer = !setting.miniPlayer }
          }
          RowDivider()
          ActionRow(strings.t("site.reader"), testID: "site-reader", icon: .reader, toggle: setting.reader) {
            browser.changeSiteSetting { $0.reader = !setting.reader }
          }
          if browser.isPinned || setting.hideUnread {
            RowDivider()
            ActionRow(strings.t("pin.showUnread"), testID: "site-pin-badges", icon: .pin, toggle: !setting.hideUnread) {
              browser.changeSiteSetting { $0.hideUnread.toggle() }
            }
          }
        }
        RowGroup {
          ActionRow(strings.t("site.font"), testID: "site-font", icon: .font, value: fontValue(setting.font), choice: true) { page = .font }
          RowDivider()
          ControlRow(strings.t("site.zoom"), icon: .textSize, tint: RowTint.display) {
            let usual = Int(app.preferences.textSize)
            ZoomControl(
              percent: browser.pageZoom, usual: usual, text: strings.percent(browser.pageZoom), words: strings.zoomWords(usual: usual),
              ids: ("site-zoom-smaller", "site-zoom-value", "site-zoom-larger"), change: browser.setZoom)
          }
        }
        if blocking == .on {
          RowGroup {
            ActionRow(
              strings.t("site.blockingHere"), testID: "site-blocking-groups", icon: .shield,
              value: "\(3 - setting.blockOff.count)/3", chevron: true
            ) { page = .blocking }
          }
        }
        if downloaded > 0 {
          RowGroup {
            ActionRow(
              strings.t("site.downloaded"), testID: "site-downloaded", icon: .download, tint: RowTint.downloads, value: "\(downloaded)",
              chevron: true
            ) { browser.panel = .downloads }
          }
        }
        if !url.isEmpty {
          RowGroup { Connection(secure: url.hasPrefix("https://")) }
        }
        if changed {
          RowGroup {
            ActionRow(strings.t("site.reset"), testID: "site-reset", icon: .delete, tint: RowTint.delete, destructive: true) {
              browser.changeSiteSetting { input in
                input.textSize = nil
                input.reader = false
                input.desktopMode = false
                input.swipe = nil
                input.font = nil
                input.fullscreen = false
                input.forceDark = false
                input.miniPlayer = true
                input.hideUnread = false
              }
            }
          }
        }
        RowGroup {
          ActionRow(strings.t("site.settings"), testID: "site-bay-settings", icon: .settings, tint: RowTint.browsing, chevron: true) {
            browser.panel = nil
            onSettings()
          }
        }
      }
    }
  }

  private func repair(_ action: BrowserAction, perform: () -> Void) {
    if browser.activeTab?.private == false { app.telemetry.browserAction(action: action, nowMs: AppModel.now()) }
    browser.panel = nil
    perform()
  }

  private var repairChoices: some View {
    let title = strings.t("site.repair")
    let host = URL(string: browser.activeUrl)?.host ?? hostOf(url: browser.activeUrl)
    return PanelSheet(
      title: title, testID: "site-repair-sheet", words: strings.sheetWords(title), onClose: { browser.panel = nil },
      onBack: { if removal != nil { removal = nil } else { page = .main } }
    ) {
      VStack(spacing: Space.md) {
        if let removal {
          BayText(strings.t("site.repair.confirm", ["host": removal.domain]), variant: .headline)
          BayText(strings.t("site.repair.clear.note", ["host": removal.domain]), variant: .footnote, tone: .muted)
          RowGroup {
            ActionRow(strings.t("site.repair.clear"), testID: "site-repair-confirm", icon: .delete, destructive: true) { removal.confirm() }
            RowDivider()
            ActionRow(strings.t("pageRequest.cancel"), testID: "site-repair-cancel") { self.removal = nil }
          }
        } else {
          BayText(host, variant: .headline)
          RowGroup {
            ActionRow(strings.t("site.repair.reload"), testID: "site-repair-reload", icon: .reload) {
              repair(.repairReload) { browser.repairReload() }
            }
            if browser.blocking == .on {
              RowDivider()
              ActionRow(strings.t("site.repair.blocking"), testID: "site-repair-blocking", icon: .shield) {
                repair(.repairBlocker) { browser.restoreOriginal() }
              }
            }
          }
          RowGroup {
            ActionRow(strings.t("site.repair.display"), testID: "site-repair-display", icon: .font) {
              repair(.repairDisplay) {
                browser.changeSiteSetting {
                  $0.textSize = nil
                  $0.reader = false
                  $0.desktopMode = false
                  $0.font = nil
                  $0.fullscreen = false
                  $0.forceDark = false
                }
              }
            }
            RowDivider()
            ActionRow(strings.t("site.repair.permissions"), testID: "site-repair-permissions", icon: .settings,
                      detail: strings.t("site.repair.permissions.note")) {
              repair(.repairPermissions) { browser.resetPagePermissions() }
            }
          }
          // Before iOS 17 persistent spaces share WebKit's default store.
          if #available(iOS 17, *) {
            clearRow
          } else if browser.activeTab?.private == true || app.spaces.count == 1 {
            clearRow
          }
        }
      }
    }
  }

  private var clearRow: some View {
    RowGroup {
      ActionRow(strings.t("site.repair.clear"), testID: "site-repair-clear", icon: .delete, chevron: true, destructive: true) {
        browser.prepareSiteRemoval { if page == .repair { removal = $0 } }
      }
    }
  }

  /// The font row's value: the site's own font, or the one set for all websites.
  private func fontValue(_ font: SiteFont?) -> String {
    guard let font else { return strings.t("site.font.sameAs", ["font": strings.t(siteFontLabel(font: app.preferences.siteFont))]) }
    return strings.t(siteFontLabel(font: font))
  }

  /// The fonts, each name drawn in its own, under the one that follows all websites.
  private var fontChoices: some View {
    let title = strings.t("site.font")
    let same = Choice(id: "same", label: strings.t("site.font.sameAs", ["font": strings.t(siteFontLabel(font: app.preferences.siteFont))]), testID: "site-font-same")
    let fonts = siteFonts()
    return ChoiceSheet(
      title: title, testID: "site-settings", words: strings.sheetWords(title),
      choices: [same] + fonts.map { SiteFonts.choice($0, testID: "site-font-\($0)", strings) },
      selected: browser.siteSetting.font.map { "\($0)" } ?? same.id, note: strings.t("settings.siteFont.note"),
      // The page wouldn't take the font chosen: said here rather than failing without a word.
      problem: browser.fontBlocked.contains(app.activeTabId) ? (strings.t("site.font.blocked"), "site-font-blocked") : nil,
      onClose: { browser.panel = nil }, onBack: { page = .main }
    ) { picked in
      browser.changeSiteSetting { $0.font = fonts.first { "\($0)" == picked } }
    }
  }

  /// What's blocked here, a switch per group.
  private var blockingChoices: some View {
    let title = strings.t("site.blockingHere")
    let setting = browser.siteSetting
    return PanelSheet(
      title: title, testID: "site-settings", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: { page = .main }
    ) {
      RowGroup {
        ForEach(Array([SiteBlockGroup.ads, .trackers, .cookies].enumerated()), id: \.offset) { index, group in
          if index > 0 { RowDivider(afterIcon: false) }
          let off = setting.blockOff.contains(group)
          ActionRow(strings.t("site.block.\(group)"), testID: "site-block-\(group)", toggle: !off) {
            browser.changeSiteSetting { input in
              input.blockOff = off ? input.blockOff.filter { $0 != group } : input.blockOff + [group]
            }
          }
        }
      }
    }
  }
}

/// Whether pages from here travel encrypted: said, not tapped.
private struct Connection: View {
  @EnvironmentObject private var strings: Strings
  let secure: Bool

  var body: some View {
    let label = secure ? strings.t("site.secure") : strings.t("site.notSecure")
    let detail = secure ? strings.t("site.secure.detail") : strings.t("site.notSecure.detail")
    HStack(spacing: 14) {
      RowTile(.lock, tint: secure ? RowTint.blocking : RowTint.delete)
      VStack(alignment: .leading, spacing: 1) {
        BayText(label, tone: secure ? .default : .danger)
        BayText(detail, variant: .subhead, tone: .muted)
      }
      Spacer(minLength: 0)
    }
    .padding(.horizontal, Space.lg)
    .padding(.vertical, Space.md)
    .frame(minHeight: Row.height)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityValue(Text(verbatim: detail))
    .accessibilityIdentifier("site-connection")
  }
}

/// The fonts Bay bundles for pages (packages/design/fonts): each file's bytes as base64 for the page
/// script, read once, and the font itself for drawing a font's name in the pickers.
@MainActor
enum SiteFonts {
  /// OpenType's weight axis, `wght`.
  private static let wghtAxis: UInt32 = 0x7767_6874
  private static var encoded: [String: String] = [:]
  private static var drawn: [SiteFont: CTFontDescriptor?] = [:]

  /// The page script's `faces` for a font: its files, each with its style and weight.
  static func faces(_ face: SiteFontFace) -> [[String: Any]] {
    face.files.compactMap { file in
      guard let data = base64(file.file) else { return nil }
      return ["data": data, "italic": file.italic, "weight": file.weight]
    }
  }

  private static func base64(_ file: String) -> String? {
    if let known = encoded[file] { return known }
    guard let data = bytes(file) else { return nil }
    let text = data.base64EncodedString()
    encoded[file] = text
    return text
  }

  private static func bytes(_ file: String) -> Data? {
    let name = (file as NSString).deletingPathExtension
    let type = (file as NSString).pathExtension
    return Bundle.main.url(forResource: name, withExtension: type).flatMap { try? Data(contentsOf: $0) }
  }

  /// A font as a list offers it: its name, set in itself.
  static func choice(_ font: SiteFont, testID: String, _ strings: Strings) -> Choice {
    Choice(id: "\(font)", label: strings.t(siteFontLabel(font: font)), testID: testID, font: self.font(font, size: TextVariant.body.size))
  }

  /// A font's name in that font: the bundled upright file read by CoreText, or the system font where there's none
  /// (Original, System) or CoreText can't read it.
  static func font(_ font: SiteFont, size: CGFloat) -> Font {
    if drawn[font] == nil {
      let file = siteFontFace(font: font).files.first { !$0.italic }
      let descriptors = file.flatMap { bytes($0.file) }.flatMap { CTFontManagerCreateFontDescriptorsFromData($0 as CFData) as? [CTFontDescriptor] }
      drawn[font] = .some(descriptors?.first)
    }
    guard let descriptor = drawn[font] ?? nil else { return .system(size: size) }
    // A variable font opens at its lightest; names read at the regular weight. A fixed one ignores the axis.
    let regular = CTFontDescriptorCreateCopyWithVariation(descriptor, NSNumber(value: wghtAxis), 400)
    return Font(CTFontCreateWithFontDescriptor(regular, size, nil))
  }
}
