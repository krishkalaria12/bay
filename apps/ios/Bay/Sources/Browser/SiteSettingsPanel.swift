import BayCore
import BayDesign
import CoreText
import SwiftUI

/// This site's own choices, in the order they are reached for: whether the connection is safe and what blocking did,
/// then how the page looks, how Bay behaves here, what the site may use, and last what puts a broken site right.
struct SiteSettingsPage: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let open: (MenuStep) -> Void
  let act: MenuAct
  let onSettings: () -> Void
  let onClear: () -> Void
  let back: (() -> Void)?

  var body: some View {
    let url = browser.activeUrl
    let title = strings.t("pageMenu.siteSettings")
    PanelSheet(
      title: title, testID: "site-settings", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: back,
      header: AnyView(
        HStack(spacing: Space.md) {
          if !url.isEmpty { SiteIcon(url: url, size: 28) }
          BayText(siteName(url: url), variant: .headline, weight: .semibold).lineLimit(1).accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("site-settings-host")
        }
        // In line with the rows below: the icon over theirs, the name over their words.
        .padding(.leading, Space.lg - 2)
        .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
        .environmentObject(app))
    ) {
      VStack(spacing: Space.md) {
        safety(url)
        looks
        habits
        if isWebUrl(value: url) { permissions }
        upkeep(url)
        RowGroup {
          if browser.siteSetting.changed {
            ActionRow(strings.t("site.reset"), testID: "site-reset", icon: .delete, destructive: true) { browser.changeSiteSetting { $0.reset() } }
            RowDivider()
          }
          ActionRow(strings.t("site.settings"), testID: "site-bay-settings", icon: .settings, chevron: true, action: onSettings)
        }
      }
    }
  }

  /// Whether what's sent here can be read on the way, then what blocking did and which kinds of it run here.
  @ViewBuilder private func safety(_ url: String) -> some View {
    let blocking = browser.blocking
    if !url.isEmpty || blocking != .off {
      RowGroup {
        if !url.isEmpty { Connection(secure: url.hasPrefix("https://")) }
        if blocking != .off {
          if !url.isEmpty { RowDivider() }
          ActionRow(
            browser.blockedHere ?? strings.t("pageMenu.blocking"), testID: "page-blocking", icon: .shield,
            detail: strings.t(
              blocking == .paused ? "pageMenu.blocking.paused" : blocking == .restored ? "pageMenu.blocking.restored" : "pageMenu.blocking.on"),
            toggle: blocking == .on, action: browser.toggleBlocking)
        }
        if blocking == .on {
          RowDivider()
          ActionRow(strings.t("pageMenu.restore"), testID: "page-restore", icon: .reload, action: act(browser.restoreOriginal))
        }
      }
    }
    if blocking == .on {
      RowGroup(strings.t("site.blockingHere")) {
        ForEach(Array([SiteBlockGroup.ads, .trackers, .cookies].enumerated()), id: \.offset) { index, group in
          if index > 0 { RowDivider(afterIcon: false) }
          let off = browser.siteSetting.blockOff.contains(group)
          ActionRow(strings.t("site.block.\(group)"), testID: "site-block-\(group)", toggle: !off) {
            browser.changeSiteSetting { input in
              input.blockOff = off ? input.blockOff.filter { $0 != group } : input.blockOff + [group]
            }
          }
        }
      }
    }
  }

  /// How big, in which letters and how dark the site's pages are.
  private var looks: some View {
    let setting = browser.siteSetting
    return RowGroup {
      ZoomRow(zoom: browser.pageZoom, ids: ("site-zoom-smaller", "site-zoom-value", "site-zoom-larger"), onZoom: browser.setZoom)
      RowDivider()
      ActionRow(
        strings.t("site.font"), testID: "site-font", icon: .font, value: strings.t(setting.font.map { siteFontLabel(font: $0) } ?? "site.font.same"),
        choice: true
      ) { open(.font) }
      RowDivider()
      ActionRow(strings.t("site.forceDark"), testID: "site-force-dark", icon: .dark, badge: strings.t("site.beta"), toggle: setting.forceDark) {
        browser.changeSiteSetting { $0.forceDark = !setting.forceDark }
      }
    }
  }

  /// How Bay behaves on this site.
  private var habits: some View {
    let setting = browser.siteSetting
    let usual = app.preferences.swipeToNavigate
    let swipe = setting.swipe ?? usual
    return RowGroup(strings.t("site.bayHere")) {
      ActionRow(strings.t("site.desktop"), testID: "site-desktop", icon: .desktop, toggle: setting.desktopMode) {
        browser.setDesktop(!setting.desktopMode)
      }
      RowDivider()
      ActionRow(strings.t("site.reader"), testID: "site-reader", icon: .reader, toggle: setting.reader) {
        browser.changeSiteSetting { $0.reader = !setting.reader }
      }
      RowDivider()
      ActionRow(
        strings.t("site.fullscreen"), testID: "site-fullscreen", icon: .fullscreen,
        detail: setting.fullscreen ? strings.t("site.fullscreen.note") : nil, toggle: setting.fullscreen
      ) { browser.changeSiteSetting { $0.fullscreen = !setting.fullscreen } }
      RowDivider()
      // Settings keeps the whole choice, Off included; here it's anywhere or from the edges.
      ActionRow(strings.t("site.swipeAnywhere"), testID: "site-swipe", icon: .swipe, toggle: swipe == .anywhere) {
        // Back on the global choice, the site keeps none of its own (and has nothing to reset).
        let next: SwipeMode = swipe == .anywhere ? .edges : .anywhere
        browser.changeSiteSetting { $0.swipe = next == usual ? nil : next }
      }
      RowDivider()
      ActionRow(strings.t("site.miniPlayer"), testID: "site-mini-player", icon: .pip, toggle: setting.miniPlayer) {
        browser.changeSiteSetting { $0.miniPlayer = !setting.miniPlayer }
      }
      if browser.isPinned || setting.hideUnread {
        RowDivider()
        ActionRow(strings.t("pin.showUnread"), testID: "site-pin-badges", icon: .pin, toggle: !setting.hideUnread) {
          browser.changeSiteSetting { $0.hideUnread.toggle() }
        }
      }
    }
  }

  /// What the page was let use: asked for again from the start.
  private var permissions: some View {
    RowGroup {
      ActionRow(
        strings.t("site.repair.permissions"), testID: "site-repair-permissions", icon: .tune, detail: strings.t("site.repair.permissions.note")
      ) { browser.repair(.repairPermissions, browser.resetPagePermissions) }
    }
  }

  /// What came from the site, where its links open, and putting it right.
  @ViewBuilder private func upkeep(_ url: String) -> some View {
    let downloaded = app.store.downloadsFrom(pageUrl: url)
    let web = isWebUrl(value: url)
    if downloaded > 0 || web {
      RowGroup {
        if downloaded > 0 {
          ActionRow(strings.t("site.downloaded"), testID: "site-downloaded", icon: .download, value: "\(downloaded)", chevron: true) {
            browser.openDrawer(.downloads)
          }
        }
        if web {
          if downloaded > 0 { RowDivider() }
          if browser.activeTab?.private == false, linkDomain(url: url) != nil {
            let target = app.store.spaceRoute(url: url, privately: false)?.spaceId
            let name = app.spaces.first { $0.id == target }.map { spaceName($0, strings) }
            ActionRow(
              strings.t("routes.title"), testID: "site-routes", icon: .tabs, value: name ?? strings.t("routes.current"), choice: true
            ) { open(.routes) }
            RowDivider()
          }
          ActionRow(strings.t("site.repair"), testID: "site-repair", icon: .reload, chevron: true) { open(.repair) }
          if canClear {
            RowDivider()
            ActionRow(strings.t("site.repair.clear"), testID: "site-repair-clear", icon: .delete, chevron: true, destructive: true, action: onClear)
          }
        }
      }
    }
  }

  /// Before iOS 17 the spaces share WebKit's one store, where clearing a site here would sign it out in all of them.
  private var canClear: Bool {
    if #available(iOS 17, *) { return true }
    return browser.activeTab?.private == true || app.spaces.count == 1
  }
}

/// The fonts, each name drawn in its own, under the one that follows all websites.
struct SiteFontChoices: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let back: () -> Void

  var body: some View {
    let title = strings.t("site.font")
    let same = Choice(id: "same", label: strings.t("site.font.sameAs", ["font": strings.t(siteFontLabel(font: app.preferences.siteFont))]), testID: "site-font-same")
    let fonts = siteFonts()
    ChoiceSheet(
      title: title, testID: "site-settings", words: strings.sheetWords(title),
      choices: [same] + fonts.map { SiteFonts.choice($0, testID: "site-font-\($0)", strings) },
      selected: browser.siteSetting.font.map { "\($0)" } ?? same.id, note: strings.t("settings.siteFont.note"),
      // The page wouldn't take the font chosen: said here rather than failing without a word.
      problem: browser.fontBlocked.contains(app.activeTabId) ? (strings.t("site.font.blocked"), "site-font-blocked") : nil,
      onClose: { browser.panel = nil }, onBack: back
    ) { picked in
      browser.changeSiteSetting { $0.font = fonts.first { "\($0)" == picked } }
    }
  }
}

/// What puts a site right when it doesn't work, from the least it costs to the most.
struct SiteRepairs: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let back: () -> Void

  var body: some View {
    let title = strings.t("site.repair")
    PanelSheet(title: title, testID: "site-repair-sheet", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: back) {
      BayText(hostOf(url: browser.activeUrl), variant: .headline).padding(.horizontal, Space.lg).padding(.bottom, Space.sm)
      RowGroup {
        ActionRow(strings.t("site.repair.reload"), testID: "site-repair-reload", icon: .reload) { browser.repair(.repairReload, browser.repairReload) }
        if browser.blocking == .on {
          RowDivider()
          ActionRow(strings.t("site.repair.blocking"), testID: "site-repair-blocking", icon: .shield) {
            browser.repair(.repairBlocker, browser.restoreOriginal)
          }
        }
        RowDivider()
        ActionRow(strings.t("site.repair.display"), testID: "site-repair-display", icon: .font) {
          browser.repair(.repairDisplay) { browser.changeSiteSetting { $0.resetDisplay() } }
        }
      }
    }
  }
}

/// Clearing the site's data asks first: it can sign one out, and nothing brings it back.
struct SiteClearing: View {
  @EnvironmentObject private var strings: Strings
  let removal: BrowserModel.SiteRemoval
  let close: () -> Void
  let back: () -> Void

  var body: some View {
    let title = strings.t("site.repair.clear")
    PanelSheet(title: title, testID: "site-clear", words: strings.sheetWords(title), onClose: close, onBack: back) {
      VStack(alignment: .leading, spacing: Space.sm) {
        BayText(strings.t("site.repair.confirm", ["host": removal.domain]), variant: .headline)
        BayText(strings.t("site.repair.clear.note", ["host": removal.domain]), variant: .footnote, tone: .muted)
      }
      .fixedSize(horizontal: false, vertical: true)
      .padding(.horizontal, Space.lg)
      .padding(.bottom, Space.md)
      RowGroup {
        ActionRow(title, testID: "site-repair-confirm", icon: .delete, destructive: true, action: removal.confirm)
        RowDivider()
        ActionRow(strings.t("pageRequest.cancel"), testID: "site-repair-cancel", icon: .close, action: back)
      }
    }
  }
}

extension BrowserModel {
  /// Closes the sheet and puts the site right in one way, counted outside Private.
  fileprivate func repair(_ action: BrowserAction, _ perform: () -> Void) {
    if activeTab?.private == false { app.telemetry.browserAction(action: action, nowMs: AppModel.now()) }
    panel = nil
    perform()
  }
}

extension SiteSettingInput {
  fileprivate mutating func resetDisplay() {
    textSize = nil
    reader = false
    desktopMode = false
    font = nil
    fullscreen = false
    forceDark = false
  }

  /// Everything as Bay has it; which kinds of blocking run here have their own switches.
  fileprivate mutating func reset() {
    resetDisplay()
    swipe = nil
    miniPlayer = true
    hideUnread = false
  }
}

extension SiteSetting {
  fileprivate var changed: Bool {
    textSize != nil || reader || desktopMode || swipe != nil || font != nil || fullscreen || forceDark || !miniPlayer || hideUnread
  }
}

/// Whether pages from here travel encrypted: said, not tapped. Where they don't, that comes first and in full.
private struct Connection: View {
  @EnvironmentObject private var strings: Strings
  let secure: Bool

  var body: some View {
    let label = strings.t(secure ? "site.secure" : "site.notSecure")
    let detail = strings.t(secure ? "site.secure.detail" : "site.notSecure.detail")
    HStack(spacing: 14) {
      BayIconView(secure ? .lock : .lockOpen, size: IconSize.control, color: secure ? BayColor.foreground : BayColor.danger)
      VStack(alignment: .leading, spacing: 1) {
        BayText(label, weight: secure ? .regular : .semibold, tone: secure ? .default : .danger)
        BayText(detail, variant: .subhead, tone: .muted)
      }
      .fixedSize(horizontal: false, vertical: true)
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
