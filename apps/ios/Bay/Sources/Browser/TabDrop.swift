import BayCore
import BayDesign
import SwiftUI

enum TabTarget: Hashable {
  case pair(right: Bool, beside: String)
  case top, folder(String), pin(String), group(String), card(String)
}

struct TabTargetFrames: PreferenceKey {
  static let defaultValue: [TabTarget: CGRect] = [:]
  static func reduce(value: inout [TabTarget: CGRect], nextValue: () -> [TabTarget: CGRect]) {
    value.merge(nextValue()) { $1 }
  }
}

extension View {
  func tabTarget(_ key: TabTarget) -> some View {
    background(GeometryReader { proxy in
      Color.clear.preference(key: TabTargetFrames.self, value: [key: proxy.frame(in: .global)])
    })
  }
}

/// Resolve the scroll view once, so a held card can nudge it by points, without jumping whole rows.
struct TabScrollHost: UIViewRepresentable {
  let drag: TabDrop
  func makeUIView(context: Context) -> UIView { Locator(drag: drag) }
  func updateUIView(_ view: UIView, context: Context) {}

  private final class Locator: UIView {
    weak var drag: TabDrop?

    init(drag: TabDrop) {
      self.drag = drag
      super.init(frame: .zero)
      isUserInteractionEnabled = false
    }
    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
      super.didMoveToWindow()
      var parent = superview
      while let view = parent {
        if let scroll = view as? UIScrollView { drag?.scroll = scroll; break }
        parent = view.superview
      }
    }
  }
}

/// Lifetime is one switcher. Geometry and finger positions are both in screen coordinates.
/// Until release only the marker and the scroll offset change.
@MainActor
final class TabDrop: ObservableObject {
  weak var scroll: UIScrollView?
  var frames: [TabTarget: CGRect] = [:] { didSet { updateTarget() } }
  @Published private(set) var target: TabTarget?
  @Published private(set) var after = false
  @Published private(set) var source: String?
  private var finger: CGPoint?
  private var task: Task<Void, Never>?

  func track(_ tab: BrowserTab, at point: CGPoint) {
    guard tab.organizable else { return }
    if source != tab.id { source = tab.id }
    finger = point
    updateTarget()
    if task == nil {
      task = Task { [weak self] in
        while !Task.isCancelled, self?.finger != nil {
          self?.step()
          try? await Task.sleep(nanoseconds: 24_000_000)
        }
      }
    }
  }

  private func step() {
    guard let scroll, let finger else { return }
    let bounds = scroll.convert(scroll.bounds, to: nil)
    let top = bounds.minY + 56
    let bottom = bounds.maxY - 106
    let speed = min(1, max(-1, (min(0, finger.y - top) + max(0, finger.y - bottom)) / 52))
    guard speed != 0 else { return }
    let upper = -scroll.adjustedContentInset.top
    let lower = max(upper, scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom)
    let next = max(upper, min(lower, scroll.contentOffset.y + speed * 14))
    if next != scroll.contentOffset.y { scroll.setContentOffset(CGPoint(x: scroll.contentOffset.x, y: next), animated: false) }
  }

  private func updateTarget() {
    guard let source, let finger else { return }
    let edge = frames.first { key, rect in
      if case .pair = key { return rect.contains(finger) }
      return false
    }
    let entry = edge ?? frames.first { key, rect in
      key != .card(source) && rect.contains(finger)
    }
    let below = entry.map { finger.y >= $0.value.midY } ?? false
    if target != entry?.key { target = entry?.key }
    if after != below { after = below }
  }

  func cancel() {
    task?.cancel()
    task = nil
    finger = nil
    target = nil
    source = nil
    after = false
  }

  func drop(_ tab: BrowserTab, onto space: String?, browser: BrowserModel) {
    defer { cancel() }
    if let space {
      Haptics.commit()
      browser.moveTab(tab, to: space)
      return
    }
    guard source == tab.id, let target else { return }
    let app = browser.app
    Haptics.commit()
    switch target {
    case .pair(let right, let beside):
      guard app.activeTabId == beside else { return }
      browser.pairTabs(right ? beside : tab.id, right ? tab.id : beside)
    case .top:
      let first = app.pins.first { $0.kind == .row && $0.folderId == nil }
      browser.pinCards([tab.id], beside: first?.id, dropped: true)
    case .pin(let id):
      guard let pin = app.pins.first(where: { $0.id == id }) else { return }
      browser.pinCards([tab.id], folder: pin.folderId, beside: id, after: after, dropped: true)
    case .folder(let id):
      browser.pinCards([tab.id], folder: id, dropped: true)
    case .card(let id):
      if let group = browser.group(for: id) { add(tab.id, to: group, browser: browser) }
      else if id != tab.id { browser.groupDraft = TabGroupDraft(ids: [tab.id, id]) }
    case .group(let id):
      guard let group = app.tabGroups.first(where: { $0.id == id }) else { return }
      add(tab.id, to: group, browser: browser)
    }
  }

  private func add(_ id: String, to group: TabGroup, browser: BrowserModel) {
    guard !group.tabIds.contains(id) else { return }
    browser.saveGroup(TabGroupDraft(ids: [id], group: group), title: group.title, color: group.color, collapsed: group.collapsed)
  }
}

struct TabGridItem: Identifiable {
  let id: String
  var pair: TabPair?
  var group: TabGroup?
  var tab: BrowserTab?
  var index = 0

  static func items(_ tabs: [BrowserTab], groups: [TabGroup], pairs: [TabPair]) -> [TabGridItem] {
    let stacks = Dictionary(uniqueKeysWithValues: groups.flatMap { group in group.tabIds.map { ($0, group) } })
    var pairIndex: [String: Int] = [:]
    if !pairs.isEmpty {
      // A single pair needs at most two scans and no set of every tab ID.
      let ids = pairs.count == 1 ? nil : Set(tabs.map(\.id))
      func visible(_ id: String) -> Bool {
        stacks[id] == nil && (ids?.contains(id) ?? tabs.contains { $0.id == id })
      }
      pairIndex.reserveCapacity(min(tabs.count, pairs.count * 2))
      // If pairs overlap, the first valid pair wins independently for each tab.
      for index in pairs.indices.reversed() {
        let pair = pairs[index]
        guard visible(pair.leftId), visible(pair.rightId) else { continue }
        pairIndex[pair.leftId] = index
        pairIndex[pair.rightId] = index
      }
    }
    var result: [TabGridItem] = []
    if groups.isEmpty { result.reserveCapacity(tabs.count - pairIndex.count / 2) }
    for (index, tab) in tabs.enumerated() {
      if let match = pairIndex[tab.id] {
        let pair = pairs[match]
        if tab.id == pair.leftId { result.append(TabGridItem(id: "pair-" + pair.leftId, pair: pair)) }
        continue
      }
      let group = stacks[tab.id]
      if let group {
        if tab.id == group.tabIds.first { result.append(TabGridItem(id: "stack-" + group.id, group: group)) }
        if group.collapsed { continue }
      }
      result.append(TabGridItem(id: tab.id, group: group, tab: tab, index: index))
    }
    return result
  }
}
