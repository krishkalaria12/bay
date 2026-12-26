import SwiftUI

/// What VoiceOver calls the zoom control's three parts.
public struct ZoomWords: Sendable {
  let smaller: String
  let larger: String
  let reset: String

  public init(smaller: String, larger: String, reset: String) {
    self.smaller = smaller
    self.larger = larger
    self.reset = reset
  }
}

/// A page's zoom, a tenth at a time: smaller, the percentage, larger. A tap on the percentage goes back to the usual one.
public struct ZoomControl: View {
  /// The least and most a page zooms, and one step.
  public static let least = 80
  public static let most = 200
  public static let step = 10

  private let percent: Int
  private let usual: Int
  private let text: String
  private let words: ZoomWords
  /// `<id>-smaller`, `<id>-value` and `<id>-larger`, unless named otherwise.
  private let ids: (smaller: String, value: String, larger: String)
  private let change: (Int) -> Void

  public init(
    percent: Int, usual: Int, text: String, words: ZoomWords, ids: (smaller: String, value: String, larger: String), change: @escaping (Int) -> Void
  ) {
    self.percent = percent
    self.usual = usual
    self.text = text
    self.words = words
    self.ids = ids
    self.change = change
  }

  /// The next step up or down from a zoom that may sit between two.
  public static func next(_ percent: Int, up: Bool) -> Int {
    let nearest = Int((Double(percent) / Double(step)).rounded()) * step
    return min(most, max(least, nearest + (up ? step : -step)))
  }

  public var body: some View {
    HStack(spacing: 0) {
      stepButton(.minus, up: false, label: words.smaller, id: ids.smaller)
      Button { change(usual) } label: {
        BayText(text, variant: .subhead, weight: percent == usual ? .regular : .semibold, tone: percent == usual ? .muted : .default)
          .lineLimit(1)
          .fixedSize()
          .frame(minWidth: 52, minHeight: 44)
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .disabled(percent == usual)
      .accessibilityLabel(Text(verbatim: words.reset))
      .accessibilityValue(Text(verbatim: text))
      .accessibilityIdentifier(ids.value)
      stepButton(.add, up: true, label: words.larger, id: ids.larger)
    }
    .background(BayColor.fill, in: Capsule())
  }

  private func stepButton(_ icon: BayIcon, up: Bool, label: String, id: String) -> some View {
    let next = Self.next(percent, up: up)
    return Button { change(next) } label: {
      BayIconView(icon, size: IconSize.small).frame(width: 44, height: 44).contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .disabled(next == percent)
    .opacity(next == percent ? 0.35 : 1)
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityIdentifier(id)
  }
}
