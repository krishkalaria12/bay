import BayCore
import BayDesign
import SwiftUI

/// The spaces, each with its icon: one or two with their names, from three on only the one showing. Tap one to go there,
/// swipe the row for the one beside, or hold it and slide to any. With more than fit, the row keeps the one showing in
/// view and a part of the next one past it, so that there is more is seen.
struct SpacesRow: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.layoutDirection) private var direction
  @Environment(\.accessibilityReduceMotion) private var reduced
  @ObservedObject var browser: BrowserModel
  /// Where the strip of spaces starts in the row, and how long both are.
  @State private var start: CGFloat = 0
  @State private var strip: CGFloat = 0
  @State private var room: CGFloat = 0
  /// Each space's place along the strip.
  @State private var cells: [String: ClosedRange<CGFloat>] = [:]
  /// A held finger on the screen, and the space whose name the row keeps meanwhile: a name coming and going under the
  /// finger would move every space beside it.
  @State private var finger: CGPoint?
  @State private var kept: String?
  /// This drag has gone to the space beside already.
  @State private var swiped = false
  /// A hold or a swipe is under way or just over, so its lift isn't a tap.
  @State private var dragging = false
  @State private var slide: Task<Void, Never>?

  private static let space = "spaces-strip"
  /// The width a name may take in a row that slides.
  private static let nameRoom: CGFloat = 132
  /// How far the row is swiped for the space beside, and how far a finger held at its end slides it each frame.
  private static let swipe: CGFloat = 40
  private static let step: CGFloat = 6
  /// How much of the next space shows past the one showing.
  private static let peek = BarSize.target / 2

  private var several: Bool { app.spaces.count > 2 }

  var body: some View {
    HStack(spacing: 0) {
      ForEach(app.spaces, id: \.id) { space in
        cell(space, named: !several || space.id == (kept ?? app.activeSpaceId))
      }
    }
    .fixedSize(horizontal: several, vertical: false)
    .background(GeometryReader { proxy in
      Color.clear.onAppear { strip = proxy.size.width }.onChange(of: proxy.size.width) { strip = $0 }
    })
    .coordinateSpace(name: Self.space)
    .offset(x: several ? start - rest : 0)
    .frame(minWidth: 0, maxWidth: several ? strip : nil, alignment: .leading)
    .background(GeometryReader { proxy in
      let frame = proxy.frame(in: .global)
      Color.clear
        .onAppear { measured(frame) }
        .onChange(of: frame) { measured($0) }
    })
    .clipShape(Capsule())
    .contentShape(Capsule())
    .padding(.horizontal, Space.xs)
    .frame(height: BarSize.height)
    .bayCapsule()
    .animation(reduced ? nil : Motion.snap.animation, value: kept ?? app.activeSpaceId)
    .simultaneousGesture(swipeBeside)
    .simultaneousGesture(scrub)
    .onChange(of: cells) { _ in reveal() }
    .onChange(of: app.activeSpaceId) { _ in reveal() }
    .onChange(of: edge) { slideAlong($0) }
    .onDisappear { slide?.cancel() }
    .overlay(alignment: .top) { scrubLabel }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("bar-spaces")
    #if BAY_LAB
    .background(MotionProbe(name: "bar"))
    #endif
  }

  /// Where the strip stands before it slides: at the row's leading end.
  private var rest: CGFloat { direction == .rightToLeft ? room - strip : 0 }

  private func measured(_ frame: CGRect) {
    browser.spaceRowFrame = frame
    room = frame.width
    reveal()
  }

  /// The space showing stays in view, with a part of the ones beside it. Not under a held finger, which slides the row.
  private func reveal() {
    guard several, finger == nil, room > 0, let cell = cells[app.activeSpaceId] else { return }
    let next = Self.revealed(start, cell: cell, room: room, strip: strip, peek: Self.peek)
    guard next != start else { return }
    withAnimation(reduced ? nil : Motion.snap.animation) { start = next }
  }

  nonisolated static func revealed(_ start: CGFloat, cell: ClosedRange<CGFloat>, room: CGFloat, strip: CGFloat, peek: CGFloat) -> CGFloat {
    var start = start
    if start + cell.upperBound + peek > room { start = room - cell.upperBound - peek }
    if start + cell.lowerBound - peek < 0 { start = peek - cell.lowerBound }
    return min(0, max(room - strip, start))
  }

  // MARK: Sliding

  /// What slides the row, for a held finger or a card carried by one.
  private var edge: Int { finger.map(browser.spaceRowEdge) ?? browser.cardDragEdge }

  private func slideAlong(_ edge: Int) {
    slide?.cancel()
    guard edge != 0, several else { return }
    slide = Task {
      while !Task.isCancelled {
        let next = min(0, max(room - strip, start - CGFloat(edge) * Self.step))
        guard next != start else { return }
        start = next
        try? await Task.sleep(nanoseconds: 16_000_000)
        guard !Task.isCancelled else { return }
        // Another space is under the finger now, though it hasn't moved.
        if finger != nil { reach() } else { browser.cardDragged(to: browser.cardDragPoint) }
      }
    }
  }

  private func reach() {
    guard let finger, let over = browser.spaceDropFrames.first(where: { $0.value.minX <= finger.x && finger.x < $0.value.maxX })?.key,
          over != app.activeSpaceId else { return }
    Haptics.selection()
    browser.selectSpace(over)
  }

  // MARK: Gestures

  private var swipeBeside: some Gesture {
    DragGesture(minimumDistance: 16, coordinateSpace: .global)
      .onChanged { value in
        dragging = true
        let dx = value.translation.width
        guard finger == nil, !swiped, abs(dx) >= Self.swipe else { return }
        swiped = true
        guard let next = app.store.adjacentSpace(forward: (dx < 0) != (direction == .rightToLeft)) else { return }
        Haptics.selection()
        browser.selectSpace(next.id)
      }
      .onEnded { _ in
        swiped = false
        rest(after: 0)
      }
  }

  /// Hold the spaces, then slide: the space under the finger shows, with a tick as each one comes.
  private var scrub: some Gesture {
    LongPressGesture(minimumDuration: 0.22)
      .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
      .onChanged { value in
        guard app.spaces.count > 1, case .second(true, let drag) = value, let drag else { return }
        if finger == nil {
          kept = app.activeSpaceId
          dragging = true
          Haptics.tick()
        }
        finger = drag.location
        reach()
      }
      .onEnded { _ in
        finger = nil
        kept = nil
        rest(after: 0.1)
      }
  }

  /// The lift's tap goes by before taps count again.
  private func rest(after delay: Double) {
    DispatchQueue.main.asyncAfter(deadline: .now() + delay) { if finger == nil { dragging = false } }
  }

  // MARK: Drawing

  @ViewBuilder private var scrubLabel: some View {
    if finger != nil, let space = browser.activeSpace {
      BayText(spaceName(space, strings), variant: .footnote, weight: .semibold).lineLimit(1).fixedSize()
        .padding(.horizontal, Space.md)
        .padding(.vertical, Space.xs)
        .baySurface(radius: Radius.control)
        .offset(y: -44)
        .accessibilityIdentifier("bar-space-scrub-label")
    }
  }

  private func cell(_ space: BrowserSpace, named: Bool) -> some View {
    let name = spaceName(space, strings)
    let active = space.id == app.activeSpaceId
    // A tab card dragged over it lights it in its colour: let go, and the tab moves here.
    let dropping = browser.cardDropSpace == space.id
    return Button {
      if !dragging { browser.selectSpace(space.id) }
    } label: {
      HStack(spacing: Space.xs) {
        SpaceGlyph(space: space, name: name, size: IconSize.control)
        if named {
          BayText(name, variant: .callout, weight: active ? .semibold : .regular).lineLimit(1)
            .frame(maxWidth: several ? Self.nameRoom : nil)
            .fixedSize(horizontal: several, vertical: false)
        }
      }
      .padding(.horizontal, Space.md)
      .frame(minWidth: BarSize.target)
      .frame(height: BarSize.height - 2 * Space.xs)
      .background(
        dropping ? spaceColor(space.color).opacity(0.35) : active && app.spaces.count > 1 ? BayColor.fill : .clear, in: Capsule())
      .frame(height: BarSize.height)
      .contentShape(Rectangle())
      .background(GeometryReader { proxy in
        let screen = proxy.frame(in: .global)
        let along = proxy.frame(in: .named(Self.space))
        Color.clear
          .onAppear {
            browser.spaceDropFrames[space.id] = screen
            cells[space.id] = along.minX...along.maxX
          }
          .onChange(of: screen) { browser.spaceDropFrames[space.id] = $0 }
          .onChange(of: along) { cells[space.id] = $0.minX...$0.maxX }
          .onDisappear {
            browser.spaceDropFrames[space.id] = nil
            cells[space.id] = nil
          }
      })
      .scaleEffect(dropping ? 1.12 : 1)
      .animation(Motion.snap.animation, value: dropping)
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: active ? strings.t("spaces.current", ["space": name]) : strings.t("tabs.switchSpace", ["name": name])))
    .accessibilityHint(Text(verbatim: strings.t("tabs.scrubSpacesHint")))
    .accessibilityAddTraits(active ? .isSelected : [])
    .accessibilityIdentifier("bar-space-\(space.id)")
  }
}

/// How near the row's end a finger slides it, and what way: -1 near its left end, 1 near its right.
func rowEdge(_ row: CGRect, at point: CGPoint, within edge: CGFloat = 28) -> Int {
  guard !row.isEmpty, point.y > row.minY - edge, point.y < row.maxY + edge else { return 0 }
  if abs(point.x - row.maxX) < edge { return 1 }
  if abs(point.x - row.minX) < edge { return -1 }
  return 0
}
