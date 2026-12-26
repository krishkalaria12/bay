import BayCore
import BayDesign
import BayEngine
import SwiftUI
import UIKit

extension TabPair {
  func contains(_ id: String) -> Bool { leftId == id || rightId == id }

  var preferred: String { focusedRight ? rightId : leftId }

  /// The same choices as canPair, in grid order, without rebuilding selectableTabs for each card.
  static func choices(for held: String, tabs: [BrowserTab], pinTabs: [String: String], pairs: [TabPair]) -> [BrowserTab] {
    var excluded = Set(pinTabs.values)
    for pair in pairs {
      excluded.insert(pair.leftId)
      excluded.insert(pair.rightId)
    }
    guard !excluded.contains(held) else { return [] }

    var foundHeld = false
    var choices: [BrowserTab] = []
    for tab in tabs where tab.pickable && !excluded.contains(tab.id) {
      if tab.id == held {
        foundHeld = true
      } else {
        choices.append(tab)
      }
    }
    return foundHeld ? choices : []
  }
}

extension BrowserModel {
  var activePair: TabPair? { app.tabPairs.first { $0.contains(app.activeTabId) } }

  func needsRecovery(_ id: String) -> Bool {
    failures[id] != nil || recovering.contains(id) || rendererStopped.contains(id)
  }

  var companionId: String? {
    guard widePairs, let pair = activePair else { return nil }
    return pair.leftId == app.activeTabId ? pair.rightId : pair.leftId
  }

  func updatePairWidth(_ width: CGFloat) {
    let wide = tabPairRatio(width: width, tablet: UIDevice.current.userInterfaceIdiom == .pad, ratio: 0.5) > 0
    guard widePairs != wide else { return }
    widePairs = wide
    refreshMounted()
    pauseMediaLeft()
  }

  func canPair(_ first: String, _ second: String) -> Bool {
    guard first != second, !app.tabPairs.contains(where: { $0.contains(first) || $0.contains(second) }) else { return false }
    let cards = selectableTabs
    return cards.contains { $0.id == first } && cards.contains { $0.id == second }
  }

  func pairTabs(_ left: String, _ right: String) {
    guard widePairs, canPair(left, right), app.dispatch(.pairTabs(leftId: left, rightId: right)) else { return }
    tabSelection = nil
    activate(app.activeTabId == right ? right : left)
    app.telemetry.browserAction(action: .tabPaired, nowMs: AppModel.now())
  }

  func changePair(_ pair: TabPair, ratio: Double?) {
    app.dispatch(.changeTabPair(leftId: pair.leftId, rightId: pair.rightId, ratio: ratio))
    refreshMounted()
  }
}

/// Follow the initial touch without delaying or taking a drag, form edit or link tap from WebKit.
final class PaneTouch: UIGestureRecognizer {
  var focus: (@MainActor (CGFloat) -> Void)?

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    if let touch = touches.first { focus?(touch.location(in: view).x) }
    state = .failed
  }
}

struct PaneLayout {
  let pair: TabPair
  let ratio: CGFloat

  func frame(for id: String, in bounds: CGRect) -> CGRect {
    let x = (bounds.width * ratio).rounded()
    if id == pair.leftId {
      return CGRect(x: 0, y: 0, width: max(0, x - 4), height: bounds.height)
    }
    return CGRect(x: x + 4, y: 0, width: max(0, bounds.width - x - 4), height: bounds.height)
  }
}

/// The same UIKit host owns both pages through focus changes, rotations and narrow windows.
struct PairPages: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let shown: Bool
  let readable: Bool
  let cover: EngineView.Cover
  @GestureState private var drag: CGFloat = 0

  var body: some View {
    GeometryReader { proxy in
      let width = proxy.size.width
      let pair = browser.fullscreen ? nil : app.tabPairs.first(where: { $0.contains(app.activeTabId) })
      let ratio = pair.map { constrained($0.ratio, width) } ?? 0
      let wide = ratio > 0
      let current = drag == 0 ? ratio : constrained(ratio + Double(drag / max(1, width)), width)
      let layout = wide ? pair.map { PaneLayout(pair: $0, ratio: current) } : nil
      VStack(spacing: 0) {
        if let pair, shown {
          PairHeader(browser: browser, pair: pair, width: width, ratio: current)
        }
        PagesHost(browser: browser, shown: shown, readable: readable, cover: cover, split: layout)
          .overlay {
            if let pair, shown {
              let ids = wide ? [pair.leftId, pair.rightId] : [app.activeTabId]
              ForEach(ids.filter { browser.needsRecovery($0) }, id: \.self) { id in
                if let tab = app.tabs.first(where: { $0.id == id }) {
                  GeometryReader { bounds in
                    let area = CGRect(origin: .zero, size: bounds.size)
                    let frame = layout?.frame(for: id, in: area) ?? area
                    PageRecovery(browser: browser, tab: tab)
                      .frame(width: frame.width, height: frame.height)
                      .clipped()
                      .contentShape(Rectangle())
                      .position(x: frame.midX, y: frame.midY)
                  }
                }
              }
              if let layout { divider(layout, width: width, base: ratio) }
            }
          }
      }
    }
  }

  private func constrained(_ ratio: Double, _ width: CGFloat) -> Double {
    tabPairRatio(width: width, tablet: UIDevice.current.userInterfaceIdiom == .pad, ratio: ratio)
  }

  private func divider(_ layout: PaneLayout, width: CGFloat, base: Double) -> some View {
    let pair = layout.pair
    return ZStack {
      BayColor.surface.frame(width: 8)
      Capsule().fill(BayColor.muted).frame(width: 4, height: 42)
        .frame(width: 44, height: 80)
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .global)
          .updating($drag) { value, offset, _ in offset = value.translation.width }
          .onEnded { value in
            let next = constrained(base + Double(value.translation.width / width), width)
            if next > 0 { browser.changePair(pair, ratio: next) }
          })
        .accessibilityElement()
        .accessibilityLabel(Text(verbatim: strings.t("tabPair.resize")))
        .accessibilityValue(Text(verbatim: "\(Int((layout.ratio * 100).rounded()))%"))
        .accessibilityAdjustableAction { step in
          browser.changePair(pair, ratio: constrained(base + (step == .increment ? 0.05 : -0.05), width))
        }
        .accessibilityIdentifier("tab-pair-resize")
    }
    .offset(x: width * (layout.ratio - 0.5))
  }
}

private struct PairHeader: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let pair: TabPair
  let width: CGFloat
  let ratio: Double

  var body: some View {
    HStack(spacing: 0) {
      side(pair.leftId, edge: .leftArrow)
        .frame(width: max(0, width * CGFloat(ratio > 0 ? ratio : 0.5) - 22))
      Button { browser.changePair(pair, ratio: nil) } label: {
        Image(systemName: "arrow.left.and.right").frame(width: 44, height: 44)
      }
      .accessibilityLabel(Text(verbatim: strings.t("tabPair.separate")))
      .accessibilityIdentifier("tab-pair-separate")
      side(pair.rightId, edge: .rightArrow)
    }
    .buttonStyle(.plain)
    .background(BayColor.surface)
    .environment(\.layoutDirection, .leftToRight)
  }

  @ViewBuilder private func side(_ id: String, edge: KeyEquivalent) -> some View {
    if let tab = app.tabs.first(where: { $0.id == id }) {
      let title = pageTitle(title: tab.title, url: tab.url)
      let selected = id == app.activeTabId
      HStack(spacing: 0) {
        Button { browser.activate(id) } label: {
          HStack(spacing: Space.sm) {
            SiteIcon(url: tab.url, size: 20)
            BayText(title, variant: .footnote, weight: .medium).lineLimit(1)
          }.padding(.leading, Space.sm).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
        }
        .keyboardShortcut(edge, modifiers: [.command, .option])
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("tab-pair-focus-\(id)")
        Button { browser.discard(id) } label: {
          BayIconView(.close, size: IconSize.small).frame(width: 44, height: 44)
        }
        .accessibilityLabel(Text(verbatim: strings.t("tabs.closeLabel", ["title": title])))
        .accessibilityIdentifier("tab-pair-close-\(id)")
      }
      .background(selected ? BayColor.accent.opacity(0.12) : Color.clear)
      .overlay(alignment: .bottom) { if selected { BayColor.accent.frame(height: 2) } }
    }
  }
}

struct PairDropEdges: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var drag: TabDrop
  @ObservedObject var browser: BrowserModel

  var body: some View {
    if browser.widePairs, let source = drag.source, browser.canPair(source, browser.app.activeTabId) {
      HStack(spacing: 0) {
        edge(false)
        Spacer(minLength: 0)
        edge(true)
      }
      .environment(\.layoutDirection, .leftToRight)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
    }
  }

  private func edge(_ right: Bool) -> some View {
    let key = TabTarget.pair(right: right, beside: browser.app.activeTabId)
    return VStack(spacing: Space.sm) {
      Image(systemName: "rectangle.split.2x1")
      BayText(strings.t("tabPair.create"), variant: .caption, weight: .semibold).multilineTextAlignment(.center)
    }
    .padding(.horizontal, Space.xs)
    .frame(width: 80).frame(maxHeight: .infinity)
    .background(BayColor.accent.opacity(drag.target == key ? 0.36 : 0.1))
    .background(.regularMaterial)
    .tabTarget(key)
  }
}

/// Outside selection mode a pair occupies one slot. Selecting exposes the original independent cards.
struct PairCard: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let pair: TabPair
  let width: CGFloat
  let height: CGFloat

  var body: some View {
    VStack(spacing: Space.xs) {
      HStack(spacing: 2) {
        page(pair.leftId)
        page(pair.rightId)
      }
      .frame(width: width, height: height)
      .background(BayColor.surface)
      .clipShape(RoundedRectangle(cornerRadius: Radius.tile))
      .overlay(RoundedRectangle(cornerRadius: Radius.tile)
        .stroke(pair.contains(app.activeTabId) ? BayColor.accent : BayColor.fill, lineWidth: 2))
      .background(GeometryReader { proxy in
        let frame = proxy.frame(in: .global)
        Color.clear.onAppear { record(frame) }.onChange(of: frame) { record($0) }.onDisappear { record(nil) }
      })
      Button { browser.changePair(pair, ratio: nil) } label: {
        Label(strings.t("tabPair.separate"), systemImage: "arrow.left.and.right").font(.caption).frame(minHeight: 44)
      }.accessibilityIdentifier("tab-pair-separate-\(pair.leftId)")
    }
    .environment(\.layoutDirection, .leftToRight)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("tab-pair-\(pair.leftId)")
  }

  private func record(_ frame: CGRect?) {
    browser.cardFrames[pair.leftId] = frame
    browser.cardFrames[pair.rightId] = frame
  }

  @ViewBuilder private func page(_ id: String) -> some View {
    if let tab = app.tabs.first(where: { $0.id == id }) {
      let title = pageTitle(title: tab.title, url: tab.url)
      let half = max(1, width / 2 - 1)
      Button { browser.activate(id) } label: {
        VStack(spacing: Space.sm) {
          if let uri = tab.snapshot {
            FileImage(uri: uri, points: height) { image in
              image.resizable().scaledToFill().frame(width: half, height: height - 48, alignment: .top).clipped()
            } placeholder: { _ in SiteIcon(url: tab.url) }
          } else {
            SiteIcon(url: tab.url)
          }
          BayText(title, variant: .caption, weight: .medium).lineLimit(1)
        }
        .frame(width: half, height: height)
        .background(pair.preferred == id ? BayColor.accent.opacity(0.12) : BayColor.fill)
      }
      .buttonStyle(.plain)
      .accessibilityLabel(Text(verbatim: title))
      .accessibilityAddTraits(pair.preferred == id ? .isSelected : [])
      .accessibilityIdentifier("tab-pair-open-\(id)")
    }
  }
}
