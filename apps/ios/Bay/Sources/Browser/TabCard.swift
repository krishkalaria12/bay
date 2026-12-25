import BayCore
import BayDesign
import SwiftUI

/// Drive the fade from the grid's interpolated value. A separate layer animation
/// on a reused lazy cell can briefly restore the old alpha as it completes.
struct RestoredCardOpacity: AnimatableModifier {
  nonisolated var animatableData: Double

  func body(content: Content) -> some View {
    content.opacity(animatableData)
  }
}

/// A tab's card: its picture (or icon, or the wallpaper for a new tab), a close button, and its site below. Swiped left
/// it goes to the archive; swiped right it closes for good, as the close button does.
struct TabCard: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var dismissing = false
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let tab: BrowserTab
  let index: Int
  let count: Int
  let width: CGFloat
  let height: CGFloat
  let active: Bool
  @ObservedObject var browser: BrowserModel
  let groupColor: Color?
  @ObservedObject var cardDrag: TabDrop
  @GestureState private var carrying = false

  private var selectable: Bool { !tab.private && !tab.url.isEmpty }
  private var selecting: Bool { browser.tabSelection != nil }
  private var marked: Bool { browser.tabSelection?.contains(tab.id) ?? active }

  /// How far the card has been swiped sideways, following the finger.
  @State private var slide: CGFloat = 0
  /// A sideways swipe is under way: its lift, which lands on the card that moved with the finger, isn't a tap.
  @State private var swiping = false
  @State private var held = false
  /// Keep the lifted card under the finger even as edge scrolling moves its slot.
  @State private var carried: CGSize?
  @State private var liftOrigin: CGPoint = .zero
  /// Where the card sits on screen, so the page can grow out of it.
  @State private var frame: CGRect = .zero

  private var offset: CGSize {
    guard let carried else { return CGSize(width: slide, height: 0) }
    return CGSize(width: carried.width + liftOrigin.x - frame.minX, height: carried.height + liftOrigin.y - frame.minY)
  }

  private var carryingOverTarget: Bool {
    carried != nil && (cardDrag.target != nil || browser.cardDropSpace != nil)
  }

  var body: some View {
    let title = tab.title.isEmpty ? (tab.url.isEmpty ? strings.t("tabs.newTab") : displayUrl(url: tab.url)) : tab.title
    let percent = browser.readingPercent(tab)
    let position = strings.t(tab.private ? "tabs.privatePosition" : "tabs.position", ["index": "\(index + 1)", "count": "\(count)"])
    let site = tab.url.isEmpty ? title : String(displayUrl(url: tab.url).replacingOccurrences(of: "www.", with: "", options: .anchored).split(separator: "/").first ?? "")
    VStack(alignment: .leading, spacing: Space.xs) {
      ZStack(alignment: .topTrailing) {
        Button {
          // Held, the card opened the pin sheet instead; swiped, it closed or came back.
          if held {
            held = false
          } else if !swiping && !dismissing {
            if selecting {
              if selectable { browser.toggleSelection([tab.id]) }
            } else {
              browser.pick(tab, frame: frame)
            }
          }
        } label: {
          picture
            .frame(width: width, height: height)
            .overlay(alignment: .bottomLeading) {
              if percent > 0 {
                Capsule().fill(BayColor.accent)
                  .frame(width: (width - 2 * Space.md) * CGFloat(percent) / 100, height: 3)
                  .background(Color.black.opacity(0.12), in: Capsule())
                  .padding(Space.md)
                  .allowsHitTesting(false)
              }
            }
            .background(tab.private ? PrivateColor.surface : BayColor.surface)
            .clipShape(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
            .overlay(
              RoundedRectangle(cornerRadius: Radius.tile, style: .continuous)
                .stroke(marked ? BayColor.accent : groupColor ?? BayColor.hairline, lineWidth: marked ? 2.5 : groupColor == nil ? 1 / UIScreen.main.scale : 2))
            .overlay {
              if cardDrag.target == .card(tab.id) {
                RoundedRectangle(cornerRadius: Radius.tile).fill(BayColor.accent.opacity(0.26))
                  .overlay(Image(systemName: "square.stack.fill").font(.title).foregroundColor(.white).elevation(.floating))
              }
            }
        }
        .buttonStyle(.plain)
        .simultaneousGesture(hold)
        // A hold whose lift never reached the card (the finger slid off) doesn't eat the next tap.
        .onChange(of: browser.panel) { if $0 == nil { held = false } }
        .scaleEffect(held && carried == nil ? 1.03 : 1)
        .elevation(carried == nil ? .floating : .lifted)
        .accessibilityLabel(Text(verbatim: selecting ? title : strings.t("tabs.openLabel", ["title": title])))
        .accessibilityValue(Text(verbatim: percent > 0 ? position + ", " + strings.t("reading.percent", ["percent": "\(percent)"]) : position))
        .accessibilityAddTraits(marked ? .isSelected : [])
        // VoiceOver can't swipe a card, so each one offers the archive (and, below, the other spaces).
        .modifier(TabSelectAction(tab: tab, title: title, browser: browser) { dismiss(archive: true) })
        .modifier(MoveToSpaceActions(tab: tab, browser: browser))
        .accessibilityIdentifier("tab-card-\(index)")
        #if BAY_LAB
        .background {
          if (12...14).contains(index) {
            MotionProbe(name: "card-\(index)") { [weak browser] in browser?.overlay = .none }
          }
        }
        #endif
        // While the page shrinks into this card, or grows out of it, the page is the card.
        .opacity(browser.opening?.id == tab.id || browser.zoom?.tab.id == tab.id ? 0 : 1)
        if selecting {
          if selectable {
            Image(systemName: marked ? "checkmark.circle.fill" : "circle")
              .font(.title2).foregroundColor(marked ? BayColor.accent : .white)
              .background(Color.black.opacity(0.42), in: Circle())
              .padding(Space.sm).allowsHitTesting(false).accessibilityHidden(true)
          }
        } else {
          Button { dismiss(archive: false) } label: {
            BayIconView(.close, size: 12, color: .white)
              .frame(width: 22, height: 22)
              .background(Color.black.opacity(0.45), in: Circle())
              // The badge stays small on the card; the finger gets the room round it.
              .frame(width: 34, height: 34)
              .contentShape(Rectangle())
          }
          .buttonStyle(.plain)
          .accessibilityLabel(Text(verbatim: strings.t("tabs.closeLabel", ["title": title])))
          .accessibilityIdentifier("tab-close-\(index)")
        }
        // The card says it's private already; the badge shows it.
        if tab.private {
          BayIconView(.private, size: 12, color: PrivateColor.ink)
            .frame(width: 22, height: 22)
            .background(PrivateColor.surface, in: Circle())
            .padding(6)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .allowsHitTesting(false)
            .accessibilityIdentifier("tab-private-\(index)")
        }
      }
      HStack(spacing: 4) {
        if let groupColor { Circle().fill(groupColor).frame(width: 8, height: 8) }
        if !tab.url.isEmpty { SiteIcon(url: tab.url, size: 14) }
        BayText(site, variant: .caption, tone: .muted).lineLimit(1)
      }
      .accessibilityHidden(true)
    }
    .scaleEffect(carried == nil || reduceMotion ? 1 : (carryingOverTarget ? 0.6 : 0.86), anchor: .center)
    .scaleEffect(dismissing && slide == 0 && !reduceMotion ? 0.9 : 1)
    .offset(offset)
    .zIndex(carried != nil || slide != 0 ? 1 : 0)
    .opacity(dismissing ? 0 : selecting && !selectable ? 0.45 : carryingOverTarget ? 0.72 : 1)
    .disabled(selecting && !selectable)
    .onChange(of: carrying) { moving in
      if !moving {
        DispatchQueue.main.async {
          if cardDrag.source == tab.id || cardDrag.source == nil {
            cardDrag.cancel()
            browser.cardDragged(to: nil)
          }
          carried = nil
          if browser.panel == nil { held = false }
        }
      }
    }
    // Keep the slot stationary for the parent space gesture, even when the card moves past the finger's starting point.
    .background(GeometryReader { geometry in
      let slot = CGRect(origin: geometry.frame(in: .global).origin, size: CGSize(width: width, height: height))
      Color.clear
        .preference(key: TabTargetFrames.self, value: selectable ? [.card(tab.id): slot] : [:])
        .onAppear {
          frame = slot
          browser.cardFrames[tab.id] = slot
        }
        .onChange(of: slot) {
          frame = $0
          browser.cardFrames[tab.id] = $0
        }
        .onDisappear { browser.cardFrames[tab.id] = nil }
    })
    .allowsHitTesting(!dismissing)
    .accessibilityHidden(dismissing)
    // Swiped left, the card goes off that side and the tab goes to the archive; swiped right, it closes for good, as the
    // close button does. Short of far enough it comes back. Up and down scroll the tabs.
    .simultaneousGesture(
      DragGesture(minimumDistance: 16, coordinateSpace: .global)
        .onChanged { value in
          guard !selecting, !dismissing, !held, abs(value.translation.width) > abs(value.translation.height) else { return }
          swiping = true
          slide = value.translation.width
        }
        .onEnded { value in
          guard !selecting, !dismissing, !held, slide != 0 else { return }
          // After the lift's tap has gone by.
          DispatchQueue.main.async { swiping = false }
          let dx = value.translation.width
          let flung = value.predictedEndTranslation.width
          guard abs(dx) > abs(value.translation.height),
                abs(dx) > width * 0.4 || (abs(flung) > width && flung * dx > 0) else {
            withAnimation(reduceMotion ? nil : Motion.settle.animation) { slide = 0 }
            return
          }
          // Carry the release momentum out on the same side, even after a drag longer than the usual exit.
          let travel = max(width * 1.6, abs(dx) + width * 0.35)
          let momentum = max(0, (flung - dx) * (dx > 0 ? 1 : -1)) / width
          Haptics.commit()
          dismiss(archive: dx < 0, target: dx > 0 ? travel : -travel, duration: max(0.1, 0.18 - Double(momentum) * 0.04))
        })
  }

  @ViewBuilder private var picture: some View {
    if let snapshot = tab.snapshot {
      FileImage(uri: snapshot, points: max(width, height)) { image in
        image.resizable().scaledToFill().frame(width: width, height: height, alignment: .top).clipped()
      } placeholder: { failed in
        if failed, !tab.url.isEmpty { SiteIcon(url: tab.url, size: 32) } else { Color.clear }
      }
    } else if !tab.url.isEmpty {
      SiteIcon(url: tab.url, size: 32)
    } else {
      // A new tab shows the start page, so its card shows the wallpaper.
      ZStack(alignment: .bottom) {
        if !tab.private { WallpaperView(id: app.preferences.wallpaper) }
        BayIconView(.add, size: IconSize.small, color: BayColor.muted).padding(.bottom, Space.md)
      }
    }
  }

  private func dismiss(archive: Bool, target: CGFloat = 0, duration: Double = 0.14) {
    guard !dismissing else { return }
    let duration = reduceMotion ? 0.1 : duration
    withAnimation(.easeOut(duration: duration)) {
      dismissing = true
      if !reduceMotion { slide = target }
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + duration) {
      guard app.allTabs.contains(where: { $0.id == tab.id }) else { return }
      if archive { browser.archive(tab.id) } else { browser.discard(tab.id) }
    }
  }

  /// Holding the card: let go where it was for its sheet (pinning it, its space); moved, it follows the finger, and
  /// let go over a space in the bar below, the tab moves there.
  private var hold: some Gesture {
    LongPressGesture(minimumDuration: 0.45)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .updating($carrying) { value, state, _ in
        if case .second(true, _) = value { state = true }
      }
      .onChanged { value in
        guard !selecting, case .second(true, let drag) = value else { return }
        if !held {
          held = true
          Haptics.tick()
        }
        guard let drag else { return }
        if carried == nil {
          guard hypot(drag.translation.width, drag.translation.height) >= 10 else { return }
          liftOrigin = frame.origin
        }
        carried = drag.translation
        browser.cardDragged(to: drag.location)
        cardDrag.track(tab, at: drag.location)
      }
      .onEnded { value in
        guard !selecting, case .second(true, _) = value else { return }
        let target = browser.cardDropSpace
        browser.cardDragged(to: nil)
        if carried == nil {
          browser.showPinMenu(tab)
          return
        }
        cardDrag.drop(tab, onto: target, browser: browser)
        withAnimation(reduceMotion ? nil : Motion.settle.animation) { carried = nil }
        // The lift's tap, if it reached the card, is the hold's.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { held = false }
      }
  }
}

private struct TabSelectAction: ViewModifier {
  @EnvironmentObject private var strings: Strings
  let tab: BrowserTab
  let title: String
  @ObservedObject var browser: BrowserModel
  let archive: () -> Void

  @ViewBuilder func body(content: Content) -> some View {
    if browser.tabSelection != nil {
      content
    } else {
      let actions = content.accessibilityAction(
        named: Text(verbatim: strings.t("tabs.archiveLabel", ["title": title])), archive)
      if !tab.private && !tab.url.isEmpty {
        actions.accessibilityAction(named: Text(verbatim: strings.t("tabGroup.select"))) {
          browser.tabSelection = [tab.id]
        }
      } else {
        actions
      }
    }
  }
}

/// VoiceOver can't carry a card to a space, so each card offers the other spaces to move its tab to.
private struct MoveToSpaceActions: ViewModifier {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let tab: BrowserTab
  @ObservedObject var browser: BrowserModel

  func body(content: Content) -> some View {
    app.spaces.filter { $0.id != tab.spaceId && browser.tabSelection == nil }.reduce(AnyView(content)) { view, space in
      AnyView(view.accessibilityAction(named: Text(verbatim: strings.t("tabs.moveToSpace", ["name": spaceName(space, strings)]))) {
        browser.moveTab(tab, to: space.id)
      })
    }
  }
}
