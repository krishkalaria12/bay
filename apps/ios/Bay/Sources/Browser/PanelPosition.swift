import SwiftUI
import UIKit

/// Keep only the session's row fingerprints and offsets, never query text or history URLs.
private struct PanelKey: Hashable {
  let panel: String
  let filter: Int
}

@MainActor
private final class PanelPositions {
  static let sessions = NSMapTable<BrowserModel, PanelPositions>(keyOptions: [.weakMemory, .objectPointerPersonality], valueOptions: .strongMemory)

  static func session(_ browser: BrowserModel) -> PanelPositions {
    if let positions = sessions.object(forKey: browser) { return positions }
    let positions = PanelPositions()
    sessions.setObject(positions, forKey: browser)
    return positions
  }

  private var recent: [PanelKey] = []
  private var positions: [PanelKey: PanelPosition] = [:]

  func position(_ key: PanelKey, cleared: Bool) -> PanelPosition {
    if cleared {
      recent.removeAll { $0.panel == key.panel }
      positions = positions.filter { $0.key.panel != key.panel }
    }
    recent.removeAll { $0 == key }
    recent.append(key)
    if recent.count > 32 { positions.removeValue(forKey: recent.removeFirst()) }
    let position = positions[key] ?? PanelPosition()
    positions[key] = position
    return position
  }
}

@MainActor
private final class PanelPosition {
  var top: CGFloat = 0
  var rows: [Int: CGFloat] = [:]

  func restoredTop(_ next: [Int: CGFloat]) -> CGFloat {
    guard top > 0, !rows.isEmpty, rows != next else { return top }
    let ordered = rows.sorted { $0.value < $1.value }
    let at = ordered.lastIndex { $0.value <= top } ?? 0
    let offset = top - ordered[at].value
    // If the original row disappeared, prefer the following row in a tie.
    for distance in ordered.indices {
      for i in [at + distance, at - distance] where ordered.indices.contains(i) {
        if let y = next[ordered[i].key] { return max(0, y + offset) }
      }
    }
    return 0
  }
}

private struct PanelRows: PreferenceKey {
  static let defaultValue: [Int: CGFloat] = [:]
  static func reduce(value: inout [Int: CGFloat], nextValue: () -> [Int: CGFloat]) {
    value.merge(nextValue(), uniquingKeysWith: { _, new in new })
  }
}

extension View {
  func panelRow(_ id: String) -> some View {
    background(GeometryReader { geometry in
      Color.clear.preference(key: PanelRows.self, value: [id.hashValue: geometry.frame(in: .named("panel-content")).minY])
    })
  }

  /// Attach to the scrollable content so row positions don't change during a drag.
  @MainActor func panelPosition(_ browser: BrowserModel, panel: String, query: String = "", cleared: Bool = false, focus: String? = nil) -> some View {
    let key = PanelKey(panel: panel, filter: query.trimmingCharacters(in: .whitespaces).lowercased().hashValue)
    let positions = PanelPositions.session(browser)
    return coordinateSpace(name: "panel-content").backgroundPreferenceValue(PanelRows.self) { rows in
      PanelScrollProbe(positions: positions, key: key, rows: rows, cleared: cleared, focus: focus?.hashValue).allowsHitTesting(false)
    }
  }
}

/// ScrollViewReader cannot restore a partial row on iOS 15. Observe the existing scroll view without replacing
/// its delegate, so SwiftUI keeps ownership of keyboard adjustments, accessibility and gestures.
private struct PanelScrollProbe: UIViewRepresentable {
  let positions: PanelPositions
  let key: PanelKey
  let rows: [Int: CGFloat]
  let cleared: Bool
  let focus: Int?

  func makeUIView(context: Context) -> Probe { Probe() }

  func updateUIView(_ view: Probe, context: Context) {
    view.prepare(self)
  }

  final class Probe: UIView {
    private var pending: PanelScrollProbe?
    private var focusedRow: Int?
    private var key: PanelKey?
    private var observation: NSKeyValueObservation?
    private var scheduled = false

    override func didMoveToWindow() {
      super.didMoveToWindow()
      if window != nil { schedule() } else { observation = nil }
    }

    func prepare(_ update: PanelScrollProbe) {
      // A new filter can shrink the scroll view before the next layout. Its clamp belongs to the new list.
      if key != update.key { observation = nil }
      pending = update
      schedule()
    }

    private func schedule() {
      guard !scheduled else { return }
      scheduled = true
      DispatchQueue.main.async { [weak self] in
        guard let self else { return }
        scheduled = false
        apply()
      }
    }

    private func apply() {
      guard window != nil, let pending, pending.cleared || !pending.rows.isEmpty else { return }
      var parent = superview
      while let view = parent, !(view is UIScrollView) { parent = view.superview }
      guard let scroll = parent as? UIScrollView else { return }
      let position = pending.positions.position(pending.key, cleared: pending.cleared)
      let destination = pending.focus != focusedRow ? pending.focus.flatMap { pending.rows[$0] } : nil
      guard destination != nil || key != pending.key || position.rows != pending.rows || observation == nil else { return }
      observation = nil
      key = pending.key
      let top = destination.map { max(0, $0 - scroll.bounds.height / 3) } ?? position.restoredTop(pending.rows)
      if destination != nil || pending.focus == nil { focusedRow = pending.focus }
      position.rows = pending.rows
      scroll.layoutIfNeeded()
      let inset = scroll.adjustedContentInset
      let maxY = max(-inset.top, scroll.contentSize.height - scroll.bounds.height + inset.bottom)
      let y = min(maxY, top - inset.top)
      if !scroll.isDragging && !scroll.isDecelerating && abs(scroll.contentOffset.y - y) > 0.5 {
        scroll.setContentOffset(CGPoint(x: scroll.contentOffset.x, y: y), animated: false)
      }
      observation = scroll.observe(\.contentOffset, options: [.initial, .new]) { scroll, _ in
        MainActor.assumeIsolated {
          position.top = max(0, scroll.contentOffset.y + scroll.adjustedContentInset.top)
        }
      }
    }
  }
}
