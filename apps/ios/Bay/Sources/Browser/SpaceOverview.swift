import BayCore
import BayDesign
import SwiftUI

/// The overview reads the store and the last captured pictures. Only an explicit selection activates a page.
struct SpaceOverview: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  @State private var moving: BrowserTab?
  @State private var destination: BrowserSpace?

  var body: some View {
    let depth = moving == nil ? 0 : destination == nil ? 1 : 2
    SheetLevels(depth, depth: depth) {
      let title = strings.t(moving == nil ? "spaces.overview" : "tabGroup.move")
      PanelSheet(title: title, testID: "space-overview", words: strings.sheetWords(title),
                 onClose: { browser.panel = nil }, onBack: moving == nil ? nil : { back() }) {
        if let moving {
          moveOptions(moving)
        } else {
          SpaceList(browser: browser) { moving = $0 }
            .panelPosition(browser, panel: "overview")
          if let toast = browser.toast, toast.editor == .spaceOverview {
            ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id).padding(.top, Space.md)
          }
        }
      }
    }
  }

  @ViewBuilder private func moveOptions(_ moving: BrowserTab) -> some View {
    BayText(pageTitle(title: moving.title, url: moving.url), variant: .headline).lineLimit(2).padding(.bottom, Space.md)
    if let destination {
      BayText(strings.t("spaces.moveWarning", ["name": spaceName(destination, strings)]), variant: .callout)
        .padding(.bottom, Space.lg)
      RowGroup {
        ActionRow(strings.t("tabGroup.move"), testID: "overview-confirm") {
          browser.moveFromOverview(moving, to: destination)
          self.moving = nil
          self.destination = nil
        }
        RowDivider()
        ActionRow(strings.t("tabs.cancel"), testID: "overview-cancel") { back() }
      }
    } else {
      RowGroup {
        ForEach(app.spaces.filter { $0.id != moving.spaceId }, id: \.id) { space in
          ActionRow(strings.t("tabs.moveToSpace", ["name": spaceName(space, strings)]),
                    testID: "overview-target-\(space.id)", chevron: true) { destination = space }
        }
      }
    }
  }

  private func back() {
    if destination != nil { destination = nil } else { moving = nil }
  }
}

/// Every space with how many pages it has open. Tap one to go there, open it to see its pages, or hold and drag it to
/// another place: the rows close for that, so a space is only one row away from the next.
private struct SpaceList: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @Environment(\.accessibilityReduceMotion) private var reduced
  @ObservedObject var browser: BrowserModel
  let move: (BrowserTab) -> Void
  @State private var open: Set<String> = []
  /// The space being dragged, how far it has come from its place, and the order meanwhile.
  @State private var dragged: String?
  @State private var lift: CGFloat = 0
  @State private var order: [String] = []
  /// The hold's lift comes as a tap on the row too.
  @State private var held = false
  @GestureState private var holding = false

  static let row: CGFloat = 56

  var body: some View {
    let summaries = app.store.spaceSummaries()
    let ids = dragged == nil ? summaries.map(\.space.id) : order
    VStack(spacing: Space.sm) {
      ForEach(ids, id: \.self) { id in
        if let summary = summaries.first(where: { $0.space.id == id }) {
          let carried = dragged == id
          section(summary, open: dragged == nil && open.contains(id))
            .elevation(.lifted, shown: carried)
            .offset(y: carried ? lift : 0)
            .zIndex(carried ? 1 : 0)
            .panelRow(id)
        }
      }
      RowGroup { ActionRow(strings.t("tabsMenu.newSpace"), testID: "overview-new-space", icon: .add, action: browser.newSpace) }
      if summaries.count > 1 {
        BayText(strings.t("spaces.reorder"), variant: .footnote, tone: .muted)
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(.horizontal, Space.xs)
      }
    }
    .animation(reduced ? nil : Motion.snap.animation, value: ids)
    .onChange(of: holding) { if !$0 { drop() } }
  }

  /// Hold a space, then carry it up or down past the others.
  private func reorder(_ id: String) -> some Gesture {
    LongPressGesture(minimumDuration: 0.35)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($holding) { value, state, _ in
        if case .second(true, _) = value { state = true }
      }
      .onChanged { value in
        guard app.spaces.count > 1, case .second(true, let drag) = value else { return }
        if dragged == nil {
          order = app.spaces.map(\.id)
          dragged = id
          held = true
          Haptics.tick()
        }
        guard let drag, let from = order.firstIndex(of: id), let start = app.spaces.firstIndex(where: { $0.id == id }) else { return }
        let pitch = Self.row + Space.sm
        let to = min(order.count - 1, max(0, start + Int((drag.translation.height / pitch).rounded())))
        if to != from {
          order.insert(order.remove(at: from), at: to)
          Haptics.selection()
        }
        lift = drag.translation.height - CGFloat(to - start) * pitch
      }
  }

  /// Also when the hold was taken away, which leaves the space where it had come to.
  private func drop() {
    guard let id = dragged else { return }
    if let place = order.firstIndex(of: id) { browser.reorderSpace(id, to: place) }
    dragged = nil
    lift = 0
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { held = false }
  }

  private func section(_ summary: SpaceSummary, open: Bool) -> some View {
    let space = summary.space
    let name = spaceName(space, strings)
    let active = space.id == app.activeSpaceId && !browser.inPrivate
    let tint = spaceColor(space.color)
    let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
    return VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: 0) {
        Button {
          guard !held else { return }
          browser.panel = nil
          browser.switchSpace(space.id, announce: false)
        } label: {
          HStack(spacing: Space.md) {
            SpaceGlyph(space: space, name: name, size: 28)
            BayText(name, variant: .headline, weight: .semibold).lineLimit(1)
            Spacer(minLength: 0)
            BayText(summary.tabs == 1 ? strings.t("tabs.one") : strings.t("tabs.count", ["count": "\(summary.tabs)"]), variant: .footnote, tone: .muted)
              .lineLimit(1)
            if active { BayIconView(.check, size: IconSize.small, color: BayColor.accent) }
          }
          .padding(.leading, Space.md)
          .frame(height: Self.row)
          .contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .simultaneousGesture(reorder(space.id))
        .accessibilityAddTraits(active ? .isSelected : [])
        .modifier(OrderActions(browser: browser, id: space.id))
        .accessibilityIdentifier("overview-space-\(space.id)")
        SheetIconButton(open ? .up : .down, label: strings.t(open ? "tabGroup.collapse" : "tabGroup.expand", ["name": name])) {
          if open { self.open.remove(space.id) } else { self.open.insert(space.id) }
        }
        .accessibilityIdentifier("overview-open-\(space.id)")
      }
      if open { SpacePages(browser: browser, space: space, move: move).padding([.horizontal, .bottom], Space.md) }
    }
    .background(tint.opacity(0.10), in: shape)
    .background(BayColor.background, in: shape)
    .overlay(shape.stroke(tint.opacity(active ? 0.7 : 0.2)))
  }
}

/// The order without a drag, for a screen reader.
private struct OrderActions: ViewModifier {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  let id: String

  func body(content: Content) -> some View {
    let index = app.spaces.firstIndex { $0.id == id } ?? 0
    content
      .modifier(NamedAction(name: index > 0 ? strings.t("tabs.folderUp") : nil) { browser.moveSpace(id, by: -1) })
      .modifier(NamedAction(name: index < app.spaces.count - 1 ? strings.t("tabs.folderDown") : nil) { browser.moveSpace(id, by: 1) })
  }
}

/// A space's pins and its open pages, the last used first.
private struct SpacePages: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  let space: BrowserSpace
  let move: (BrowserTab) -> Void

  var body: some View {
    let pins = app.store.pinnedSites(spaceId: space.id)
    let bound = Set(app.store.pinTabs(spaceId: space.id).values)
    let tabs = app.allTabs.filter { $0.spaceId == space.id && !bound.contains($0.id) }.sorted { $0.lastVisit > $1.lastVisit }
    VStack(alignment: .leading, spacing: Space.sm) {
      if !pins.isEmpty {
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(spacing: Space.xs) { ForEach(pins, id: \.id) { icon($0) } }
        }
      }
      if !tabs.isEmpty {
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(spacing: Space.sm) { ForEach(tabs, id: \.id) { card($0) } }
        }
      }
    }
  }

  private func icon(_ pin: PinnedSite) -> some View {
    Button {
      browser.panel = nil
      browser.switchSpace(space.id, announce: false)
      browser.openPin(pin)
    } label: {
      SiteIcon(url: pin.url, size: 24).frame(width: BarSize.target, height: BarSize.target)
        .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control))
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: pageTitle(title: pin.title, url: pin.url)))
    .accessibilityIdentifier("overview-pin-\(pin.id)")
  }

  private func card(_ tab: BrowserTab) -> some View {
    let name = tab.url.isEmpty ? strings.t("tabs.newTab") : pageTitle(title: tab.title, url: tab.url)
    return VStack(spacing: 0) {
      Button {
        browser.panel = nil
        browser.activate(tab.id)
      } label: {
        ZStack {
          BayColor.fill
          if let uri = tab.snapshot {
            FileImage(uri: uri, points: 140) { image in
              image.resizable().scaledToFill().frame(width: 140, height: 82, alignment: .top).clipped()
            } placeholder: { _ in Color.clear }
          } else if !tab.url.isEmpty { SiteIcon(url: tab.url, size: 28) }
          else { BayIconView(.add, size: IconSize.control, color: BayColor.muted) }
        }.frame(width: 140, height: 82).contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityLabel(Text(verbatim: name))
      .accessibilityIdentifier("overview-tab-\(tab.id)")
      HStack(spacing: 0) {
        BayText(name, variant: .caption).lineLimit(1).padding(.leading, Space.sm).accessibilityHidden(true)
        Spacer(minLength: 0)
        if app.spaces.count > 1, !tab.url.isEmpty {
          SheetIconButton(.more, label: strings.t("spaces.moveTab", ["name": name])) { move(tab) }
            .accessibilityIdentifier("overview-move-\(tab.id)")
        }
      }.frame(minHeight: 44)
    }
    .frame(width: 140)
    .background(BayColor.background)
    .clipShape(RoundedRectangle(cornerRadius: Radius.control))
  }
}
