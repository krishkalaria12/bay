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
          VStack(spacing: Space.md) {
            ForEach(app.spaces, id: \.id) { space in
              section(space).panelRow(space.id)
            }
          }
          .panelPosition(browser, panel: "overview")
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

  private func section(_ space: BrowserSpace) -> some View {
    let name = spaceName(space, strings)
    let pins = app.store.pinnedSites(spaceId: space.id)
    let bound = Set(app.store.pinTabs(spaceId: space.id).values)
    let tabs = app.allTabs.filter { $0.spaceId == space.id && !$0.private && !bound.contains($0.id) }
      .sorted { $0.lastVisit > $1.lastVisit }
    let tint = spaceColor(space.color)
    return VStack(alignment: .leading, spacing: Space.sm) {
      Button {
        browser.panel = nil
        browser.switchSpace(space.id, announce: false)
      } label: {
        HStack(spacing: Space.md) {
          SpaceGlyph(space: space, name: name, size: 28)
          BayText(name, variant: .headline, weight: .semibold).lineLimit(1)
          Spacer()
          BayText(tabs.count == 1 ? strings.t("tabs.one") : strings.t("tabs.count", ["count": String(tabs.count)]),
                  variant: .footnote, tone: .muted)
          if app.activeSpaceId == space.id { BayIconView(.check, size: IconSize.small, color: BayColor.accent) }
        }.frame(minHeight: 44).contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityIdentifier("overview-space-\(space.id)")
      if !pins.isEmpty {
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(spacing: Space.xs) {
            ForEach(pins, id: \.id) { pin in
              Button {
                browser.panel = nil
                browser.switchSpace(space.id, announce: false)
                browser.openPin(pin)
              } label: {
                SiteIcon(url: pin.url, size: 24).frame(width: 44, height: 44)
                  .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.control))
              }
              .buttonStyle(.pressFeedback)
              .accessibilityLabel(Text(verbatim: pageTitle(title: pin.title, url: pin.url)))
              .accessibilityIdentifier("overview-pin-\(pin.id)")
            }
          }
        }
      }
      if !tabs.isEmpty {
        ScrollView(.horizontal, showsIndicators: false) {
          LazyHStack(spacing: Space.sm) {
            ForEach(tabs, id: \.id) { tab in card(tab) }
          }
        }
      }
    }
    .padding(Space.md)
    .background(tint.opacity(0.10), in: RoundedRectangle(cornerRadius: Radius.card))
    .overlay(RoundedRectangle(cornerRadius: Radius.card).stroke(tint.opacity(app.activeSpaceId == space.id ? 0.7 : 0.2)))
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
          SheetIconButton(.more, label: strings.t("spaces.moveTab", ["name": name])) { moving = tab }
            .accessibilityIdentifier("overview-move-\(tab.id)")
        }
      }.frame(minHeight: 44)
    }
    .frame(width: 140)
    .background(BayColor.background)
    .clipShape(RoundedRectangle(cornerRadius: Radius.control))
  }
}
