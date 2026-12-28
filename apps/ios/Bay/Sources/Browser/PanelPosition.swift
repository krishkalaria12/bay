import SwiftUI
import UIKit

@MainActor
private final class PanelPosition {
  private static let sessions = NSMapTable<BrowserModel, PanelPosition>(
    keyOptions: [.weakMemory, .objectPointerPersonality], valueOptions: .strongMemory)

  static func session(_ browser: BrowserModel) -> PanelPosition {
    if let position = sessions.object(forKey: browser) { return position }
    let position = PanelPosition()
    sessions.setObject(position, forKey: browser)
    return position
  }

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
  @MainActor func panelPosition(_ browser: BrowserModel) -> some View {
    let position = PanelPosition.session(browser)
    return coordinateSpace(name: "panel-content").backgroundPreferenceValue(PanelRows.self) { rows in
      PanelScrollProbe(position: position, rows: rows).allowsHitTesting(false)
    }
  }
}

/// ScrollViewReader cannot restore a partial row on iOS 15. Observe the existing scroll view without replacing
/// its delegate, so SwiftUI keeps ownership of keyboard adjustments, accessibility and gestures.
private struct PanelScrollProbe: UIViewRepresentable {
  let position: PanelPosition
  let rows: [Int: CGFloat]

  func makeUIView(context: Context) -> Probe { Probe() }

  func updateUIView(_ view: Probe, context: Context) {
    view.prepare(self)
  }

  final class Probe: UIView {
    private var pending: PanelScrollProbe?
    private var position: PanelPosition?
    private var observation: NSKeyValueObservation?
    private var scheduled = false

    override func didMoveToWindow() {
      super.didMoveToWindow()
      if window != nil { schedule() } else { observation = nil }
    }

    func prepare(_ update: PanelScrollProbe) {
      if position !== update.position { observation = nil }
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
      guard window != nil, let pending, !pending.rows.isEmpty else { return }
      var parent = superview
      while let view = parent, !(view is UIScrollView) { parent = view.superview }
      guard let scroll = parent as? UIScrollView else { return }
      let position = pending.position
      guard self.position !== position || position.rows != pending.rows || observation == nil else { return }
      observation = nil
      self.position = position
      let top = position.restoredTop(pending.rows)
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
