import BayCore
import BayDesign
import SwiftUI

/// The parts of the start page, in the order they stand. Customize switches each on or off.
enum StartPart: String, CaseIterable {
  case essentials, recent, bookmarks, devices
}

/// The page a tab without a site shows, over the wallpaper: a greeting, the space's Essentials, the pages visited last,
/// its bookmarks and the pages open on the computer. It stands on the bar, so the thumb reaches it, and scrolls when
/// there's more than fits. The greeting shows only where everything else has its room.
struct StartPage: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let safeTop: CGFloat
  let safeBottom: CGFloat
  @State private var customizing = false
  @State private var adding = false
  @State private var allDevices = false
  /// How tall the greeting is, and what stands under it.
  @State private var greetingHeight: CGFloat = 0
  @State private var listsHeight: CGFloat = 0
  @Environment(\.dynamicTypeSize) private var textSize
  @Environment(\.accessibilityReduceMotion) private var reduced

  private static let recentCount: UInt32 = 3
  private static let bookmarkCount = 5
  private static let deviceCount: UInt32 = 3
  private static let pinTile: CGFloat = 60
  private static let pinIcon: CGFloat = 32

  var body: some View {
    let shown = app.preferences.startPage
    GeometryReader { area in
      // While Customize is open the page stands on its sheet, so what a switch changes is in sight.
      let foot = customizing ? area.size.height * StartCustomize.share + Space.md : BarSize.clearance(above: safeBottom) + BarSize.height + Space.lg
      let head = safeTop + Space.xl
      let greets = Self.greets(room: area.size.height - head - foot, greeting: greetingHeight, lists: listsHeight)
      ScrollViewReader { reader in
        ScrollView(showsIndicators: false) {
          VStack(alignment: .leading, spacing: Space.section) {
            Spacer(minLength: 0)
            if greets { StartGreeting().transition(.opacity) }
            lists(shown).background(Measure(height: $listsHeight))
          }
          .padding(.top, head)
          .padding(.bottom, foot)
          .padding(.horizontal, Space.gutter)
          .frame(maxWidth: BarSize.maxWidth)
          .frame(maxWidth: .infinity, minHeight: area.size.height)
          .background(alignment: .top) {
            // Measured whether it shows or not, so it can come back once there's room.
            StartGreeting().padding(.horizontal, Space.gutter).background(Measure(height: $greetingHeight)).hidden()
          }
        }
        .onChange(of: shown) { [shown] next in
          guard let changed = StartPart.allCases.first(where: { next.has($0) && !shown.has($0) }) else { return }
          withAnimation(reduced ? Motion.fade : Motion.settle.animation) { reader.scrollTo(changed, anchor: .bottom) }
        }
      }
      .animation(reduced ? Motion.fade : Motion.settle.animation, value: customizing)
      .animation(reduced ? Motion.fade : Motion.settle.animation, value: shown)
      .animation(Motion.fade, value: greets)
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("start-page")
    .modifier(PinHomeConfirmation(browser: browser))
    .baySheet(isPresented: $customizing, maxFraction: StartCustomize.share) {
      StartCustomize { customizing = false }.environmentObject(app).environmentObject(strings)
    }
    .baySheet(isPresented: $adding, maxFraction: 0.62) {
      StartAdd(browser: browser) { adding = false }.environmentObject(app).environmentObject(strings)
    }
  }

  /// Whether the greeting has room above everything else without anything to scroll.
  nonisolated static func greets(room: CGFloat, greeting: CGFloat, lists: CGFloat) -> Bool {
    greeting + Space.section + lists <= room
  }

  // MARK: Parts

  private func lists(_ shown: StartPageParts) -> some View {
    let pins = app.pins.filter { $0.kind == .essential }
    let recent = shown.recent
      ? app.store.recentPages(spaceId: app.activeSpaceId, limit: Self.recentCount, besideEssentials: shown.essentials) : []
    let bookmarks = shown.bookmarks ? Array(app.store.bookmarkTreeRows(spaceId: app.activeSpaceId, open: []).prefix(Self.bookmarkCount)) : []
    // The device used last: where its owner most likely stopped.
    let space = app.activeSpaceId
    let showDevices = shown.devices && !app.leavingSync && app.syncView.status != .off && app.syncView.types.tabs
    let devices = showDevices ? devicePages(sync: app.spaceSyncView, now: AppModel.now(), limit: Self.deviceCount) : []
    // Customize stands beside the first list's name, or alone when there's no list.
    let first: StartPart? = !recent.isEmpty ? .recent : !bookmarks.isEmpty ? .bookmarks : showDevices ? .devices : nil
    return VStack(alignment: .leading, spacing: Space.section) {
      if shown.essentials { essentials(pins).id(StartPart.essentials) }
      if !recent.isEmpty { recentList(recent, customize: first == .recent).id(StartPart.recent) }
      if !bookmarks.isEmpty { bookmarkList(bookmarks, customize: first == .bookmarks).id(StartPart.bookmarks) }
      if showDevices {
        VStack(alignment: .leading, spacing: Space.md) {
          if devices.isEmpty {
            StartList(title: strings.t("search.otherDevices")) {
              if first == .devices { customizeButton }
            } rows: {
              BayText(strings.t("handoff.empty"), variant: .footnote, tone: .muted).padding(Space.md)
            }
          }
          ForEach(Array(devices.prefix(allDevices ? devices.count : 1).enumerated()), id: \.element.deviceId) { index, device in
            deviceList(device, space: space, index: index, customize: first == .devices && index == 0)
          }
          if devices.count > 1 {
            PillButton(strings.t(allDevices ? "handoff.less" : "handoff.all"), compact: true) { allDevices.toggle() }
              .accessibilityIdentifier("start-all-devices")
          }
        }
        .id(StartPart.devices)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("start-devices")
        .onChange(of: space) { _ in allDevices = false }
      }
      if first == nil { customizeButton.frame(maxWidth: .infinity, alignment: .trailing) }
    }
  }

  private func essentials(_ pins: [PinnedSite]) -> some View {
    // Four across on a phone, more on a wide screen, and fewer once names need the width.
    let columns = [GridItem(.adaptive(minimum: textSize.isAccessibilitySize ? 132 : 72), spacing: Space.sm, alignment: .top)]
    return LazyVGrid(columns: columns, alignment: .center, spacing: Space.lg) {
      ForEach(Array(pins.enumerated()), id: \.element.id) { index, site in pin(site, index) }
      Button { adding = true } label: {
        VStack(spacing: Space.sm) {
          BayIconView(.add, size: IconSize.control, color: BayColor.foreground)
            .frame(width: Self.pinTile, height: Self.pinTile)
            .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).strokeBorder(BayColor.foreground.opacity(0.35), style: StrokeStyle(lineWidth: 1.5, dash: [5, 4])))
          tileName(strings.t("start.add"))
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: strings.t("start.addTitle")))
      .accessibilityIdentifier("start-add")
    }
  }

  private func tileName(_ name: String) -> some View {
    BayText(name, variant: .caption).lineLimit(textSize.isAccessibilitySize ? 2 : 1).multilineTextAlignment(.center)
  }

  private func pin(_ site: PinnedSite, _ index: Int) -> some View {
    let badge = app.pinBadges[site.id]
    let title = badge?.title ?? site.title
    let name = title.isEmpty ? siteName(url: site.url) : title
    return VStack(spacing: Space.sm) {
      SiteIcon(url: site.url, size: Self.pinIcon, bare: true)
        .frame(width: Self.pinTile, height: Self.pinTile)
        .baySurface(radius: Radius.tile)
        .overlay(alignment: .topTrailing) { PinUnread(badge: badge).padding(3) }
      tileName(name)
    }
    .frame(maxWidth: .infinity)
    .contentShape(Rectangle())
    .onTapGesture { browser.openPin(site) }
    .contextMenu {
      if browser.canReturnHome(site) {
        Button(strings.t("tabGroup.home")) { browser.returnPin = site }
          .accessibilityIdentifier("pin-home-\(site.id)")
      }
      Button(strings.t("pin.unpin"), role: .destructive) { browser.unpin(site) }
        .accessibilityIdentifier("start-unpin-\(index)")
    }
    .accessibilityElement(children: .ignore)
    .accessibilityAddTraits(.isButton)
    .accessibilityLabel(Text(verbatim: strings.t("start.openSite", ["name": badge?.spoken(name, strings) ?? name])))
    .accessibilityHint(Text(verbatim: strings.t("pin.holdHint")))
    .accessibilityAction { browser.openPin(site) }
    .accessibilityAction(named: Text(verbatim: strings.t("pin.unpin"))) { browser.unpin(site) }
    .modifier(PinHomeAction(browser: browser, pin: site))
    .accessibilityIdentifier("start-pin-\(index)")
  }

  private func recentList(_ recent: [HistoryEntry], customize: Bool) -> some View {
    StartList(title: strings.t("start.recent")) {
      if customize { customizeButton }
    } rows: {
      ForEach(Array(recent.enumerated()), id: \.element.url) { index, entry in
        StartRow(url: entry.url, title: pageTitle(title: entry.title, url: entry.url), divided: index > 0, testID: "start-recent-\(index)") {
          browser.count(.startRecent)
          browser.open(.url(entry.url), privately: false)
        }
      }
    }
  }

  /// The first of the space's bookmarks; the list's name opens them all.
  private func bookmarkList(_ rows: [BookmarkTreeRow], customize: Bool) -> some View {
    StartList(title: strings.t("drawer.title"), testID: "start-bookmarks-all", open: { browser.openDrawer() }) {
      if customize { customizeButton }
    } rows: {
      ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
        let title = row.title.isEmpty ? displayUrl(url: row.url) : row.title
        StartRow(url: row.folder ? nil : row.url, title: title, divided: index > 0, testID: "start-bookmark-\(index)") {
          if row.folder { browser.openDrawer(folder: row.id) } else { browser.open(.url(row.url), privately: false) }
        }
      }
    }
  }

  private func deviceList(_ device: DevicePages, space: String, index deviceIndex: Int, customize: Bool) -> some View {
    let status = app.syncView.status == .offline ? strings.t("sync.status.offline") : nil
    let title = [status, strings.t("sync.tabsOn", ["device": device.name]), snapshotAge(device.seenMs)].compactMap { $0 }.joined(separator: " · ")
    let prefix = deviceIndex == 0 ? "start-device" : "start-device-\(deviceIndex)"
    return StartList(title: title) {
      if customize { customizeButton }
    } rows: {
      ForEach(Array(device.pages.enumerated()), id: \.element.url) { index, page in
        StartRow(url: page.url, title: pageTitle(title: page.title, url: page.url), divided: index > 0, testID: "\(prefix)-\(index)") {
          browser.reviewHandoff(space: space, device: device.deviceId, url: page.url)
        }
      }
    }
  }

  private var customizeButton: some View {
    PillButton(strings.t("start.customize"), compact: true) { customizing = true }.accessibilityIdentifier("start-customize")
  }
}

extension StartPageParts {
  func has(_ part: StartPart) -> Bool {
    switch part {
    case .essentials: return essentials
    case .recent: return recent
    case .bookmarks: return bookmarks
    case .devices: return devices
    }
  }
}

/// "Good morning" and the date.
private struct StartGreeting: View {
  @EnvironmentObject private var strings: Strings

  var body: some View {
    TimelineView(.everyMinute) { context in
      let hour = Calendar.current.component(.hour, from: context.date)
      let key = (5..<12).contains(hour) ? "start.morning" : (12..<17).contains(hour) ? "start.afternoon" : "start.evening"
      let formatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: strings.locale)
        formatter.setLocalizedDateFormatFromTemplate("EEEEdMMMM")
        return formatter
      }()
      let date = formatter.string(from: context.date)
      VStack(alignment: .leading, spacing: 0) {
        BayText(strings.t(key), variant: .display)
        BayText(date, variant: .subhead, weight: .medium, tone: .overWallpaper)
      }
      .fixedSize(horizontal: false, vertical: true)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: "\(strings.t(key)), \(date)"))
      .accessibilityAddTraits(.isHeader)
      .accessibilityIdentifier("start-greeting")
    }
  }
}

/// A named card of rows. With `open`, its name goes to the whole list.
private struct StartList<Trailing: View, Rows: View>: View {
  let title: String
  var testID: String?
  var open: (() -> Void)?
  @ViewBuilder let trailing: () -> Trailing
  @ViewBuilder let rows: () -> Rows

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      HStack(spacing: Space.sm) {
        if let open {
          Button(action: open) {
            HStack(spacing: Space.xs) {
              name
              BayIconView(.chevron, size: IconSize.inline, color: BayColor.foreground.opacity(0.7))
            }
            .frame(minHeight: BarSize.target)
            .contentShape(Rectangle())
          }
          .buttonStyle(.pressFeedback)
          .accessibilityLabel(Text(verbatim: title))
          .accessibilityIdentifier(testID ?? "")
        } else {
          name.accessibilityAddTraits(.isHeader)
        }
        Spacer(minLength: 0)
        trailing()
      }
      .padding(.horizontal, Space.xs)
      VStack(spacing: 0, content: rows).padding(.vertical, Space.xs).baySurface(radius: Radius.card)
    }
  }

  private var name: some View {
    BayText(title, variant: .footnote, weight: .semibold, tone: .overWallpaper)
  }
}

/// A page to open: its site's icon, its title and its site. A folder of bookmarks has no address.
private struct StartRow: View {
  @EnvironmentObject private var strings: Strings
  let url: String?
  let title: String
  /// A hairline above it, from the title on.
  let divided: Bool
  let testID: String
  let action: () -> Void
  @Environment(\.dynamicTypeSize) private var textSize

  private static let icon: CGFloat = 28

  var body: some View {
    Button(action: action) {
      HStack(spacing: Space.md) {
        if let url {
          SiteIcon(url: url, size: Self.icon)
        } else {
          BayIconView(.folder, size: IconSize.row).frame(width: Self.icon, height: Self.icon)
        }
        VStack(alignment: .leading, spacing: 0) {
          BayText(title, variant: .callout, weight: .medium).lineLimit(textSize.isAccessibilitySize ? 2 : 1)
          if let url { BayText(siteName(url: url), variant: .footnote, tone: .muted).lineLimit(1) }
        }
        Spacer(minLength: 0)
      }
      .padding(.horizontal, Space.lg)
      .padding(.vertical, Space.sm)
      .frame(minHeight: Row.height)
      .contentShape(Rectangle())
      .overlay(alignment: .top) {
        if divided {
          Rectangle().fill(BayColor.foreground.opacity(0.1)).frame(height: 1 / UIScreen.main.scale).padding(.leading, Space.lg + Self.icon + Space.md)
        }
      }
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: strings.t("start.openSite", ["name": title])))
    .accessibilityIdentifier(testID)
  }
}

/// Reads how tall the view it stands behind is.
private struct Measure: View {
  @Binding var height: CGFloat

  var body: some View {
    GeometryReader { area in
      Color.clear
        .onAppear { height = area.size.height }
        .onChange(of: area.size.height) { height = $0 }
    }
  }
}
