import BayCore
import BayDesign
import SwiftUI

/// The bar in the tab view: the archive, the spaces, and a new tab.
struct TabViewBar: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  var body: some View {
    HStack(spacing: BarSize.gap) {
      BarButton(.archive, label: strings.t("bar.archive")) { browser.openDrawer(archive: true) }
        .accessibilityIdentifier("bar-archive")
      SpacesCapsule(browser: browser)
        .frame(maxWidth: .infinity)
      let privately = browser.activeTab?.private ?? false
      BarButton(.add, label: strings.t(privately ? "bar.newPrivateTab" : "bar.newTab")) { browser.searchNewTab(privately: privately) }
        .accessibilityIdentifier("bar-new-tab")
    }
  }
}

/// The tab view's spaces between archive and new tab, in one capsule: each space's emoji or dot, the one showing
/// larger, and a button for a new space. More spaces than fit scroll inside it.
struct SpacesCapsule: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  /// The space's name over the capsule while a held finger slides across the spaces.
  @State private var scrubLabel: String?
  @State private var scrubbed: Int?
  @State private var width: CGFloat = 0

  /// Hold the spaces, then slide: the space under the finger shows, with a tick as each one comes.
  private var scrub: some Gesture {
    LongPressGesture(minimumDuration: 0.22)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .local))
      .onChanged { value in
        guard case .second(true, let drag) = value, let drag else { return }
        let spaces = browser.app.spaces
        guard spaces.count > 1, width > 0 else { return }
        let index = min(spaces.count - 1, max(0, Int((drag.location.x / width) * CGFloat(spaces.count))))
        guard index != scrubbed else { return }
        scrubbed = index
        Haptics.selection()
        scrubLabel = spaceName(spaces[index], strings)
        browser.selectSpace(spaces[index].id)
      }
      .onEnded { _ in
        scrubbed = nil
        scrubLabel = nil
      }
  }

  var body: some View {
    let app = browser.app
    HStack(spacing: 2) {
      ScrollViewReader { reader in
        ScrollView(.horizontal, showsIndicators: false) {
          HStack(spacing: 2) {
            ForEach(app.spaces, id: \.id) { space in
              let active = space.id == app.activeSpaceId
              let dropping = browser.cardDropSpace == space.id
              Button {
                browser.selectSpace(space.id)
              } label: {
                Group {
                  if let icon = space.icon {
                    Text(verbatim: icon).font(.system(size: active ? 20 : 15)).opacity(active ? 1 : 0.55)
                  } else {
                    Image(systemName: active ? "app.fill" : "circle.fill").font(.system(size: active ? 18 : 9))
                      .foregroundColor(spaceColor(space.color))
                  }
                }
                .frame(width: 34, height: 34)
                // A tab card dragged over it lights it in its colour: let go, and the tab moves here.
                .background(Circle().fill(spaceColor(space.color).opacity(dropping ? 0.35 : 0)))
                .scaleEffect(dropping ? 1.25 : 1)
                .animation(.easeOut(duration: 0.12), value: dropping)
                .contentShape(Rectangle())
                .background(GeometryReader { proxy in
                  Color.clear
                    .onAppear { browser.spaceDropFrames[space.id] = proxy.frame(in: .global) }
                    .onChange(of: proxy.frame(in: .global)) { browser.spaceDropFrames[space.id] = $0 }
                    .onDisappear { browser.spaceDropFrames[space.id] = nil }
                })
              }
              .buttonStyle(.plain)
              .id(space.id)
              .accessibilityLabel(Text(verbatim: strings.t("tabs.switchSpace", ["name": spaceName(space, strings)])))
              .accessibilityHint(Text(verbatim: strings.t("tabs.scrubSpacesHint")))
              .accessibilityAddTraits(active ? .isSelected : [])
              .accessibilityIdentifier("bar-space-\(space.id)")
            }
          }
        }
        .frame(maxWidth: CGFloat(app.spaces.count) * 36)
        .background(GeometryReader { geometry in Color.clear.onAppear { width = geometry.size.width }.onChange(of: geometry.size.width) { width = $0 } })
        .simultaneousGesture(scrub)
        .onAppear { reader.scrollTo(app.activeSpaceId, anchor: .center) }
        .onChange(of: app.activeSpaceId) { reader.scrollTo($0, anchor: .center) }
      }
      Button {
        browser.newSpace()
      } label: {
        Image(systemName: "plus").font(.system(size: 15)).foregroundColor(BayColor.muted).frame(width: 34, height: 34)
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityLabel(Text(verbatim: strings.t("tabsMenu.newSpace")))
      .accessibilityIdentifier("bar-new-space")
    }
    .padding(.horizontal, 10)
    .frame(height: BarSize.height)
    .bayCapsule()
    .scaleEffect(scrubLabel == nil ? 1 : 1.06)
    .animation(.easeOut(duration: 0.14), value: scrubLabel == nil)
    .overlay(alignment: .top) {
      if let scrubLabel {
        BayText(scrubLabel, variant: .footnote, weight: .semibold).lineLimit(1)
          .padding(.horizontal, Space.md)
          .padding(.vertical, Space.xs)
          .baySurface(radius: Radius.control)
          .offset(y: -40)
          .accessibilityIdentifier("bar-space-scrub-label")
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("bar-spaces")
    #if BAY_LAB
    .background(MotionProbe(name: "bar"))
    #endif
  }
}
