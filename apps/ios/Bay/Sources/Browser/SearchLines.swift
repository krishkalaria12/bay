import BayCore
import BayDesign
import SwiftUI

/// One line of the search sheet. Lines are kept best first: the first stands nearest the field and is read first.
struct SearchLine: Identifiable {
  struct Act {
    let icon: BayIcon
    let label: String
    var detail: String?
    var destructive = false
    let run: () -> Void
  }

  enum Kind {
    case suggestion(Suggestion, index: Int)
    /// The page whose address is being edited.
    case page(BrowserTab)
    case act(Act)
    /// Words between the lines, which do nothing.
    case label(String)
  }

  let id: String
  let kind: Kind

  /// What Return and the arrow keys can be on.
  var opens: Bool {
    switch kind {
    case .suggestion, .act: return true
    case .page, .label: return false
    }
  }
}

/// Which line a hardware keyboard is on. The list reads upward from the field, so up goes further from it.
enum SearchKeys {
  /// The line after `current` that opens something; nil back in the field, or when there is none.
  static func moved(_ current: Int?, up: Bool, opens: [Bool]) -> Int? {
    let start = current ?? -1
    let next = up ? opens.indices.first { $0 > start && opens[$0] } : opens.indices.last { $0 < start && opens[$0] }
    return next ?? (up ? current : nil)
  }
}

/// Arrows, Escape and Return's line from a hardware keyboard, which SwiftUI's fields give up from iOS 17.
struct SearchKeyMoves: ViewModifier {
  let move: (Bool) -> Void
  let escape: () -> Void

  func body(content: Content) -> some View {
    if #available(iOS 17, *) {
      content
        .onKeyPress(.upArrow) { move(true); return .handled }
        .onKeyPress(.downArrow) { move(false); return .handled }
        .onKeyPress(.escape) { escape(); return .handled }
    } else {
      content
    }
  }
}

/// The lines stacked upward from the field. More than fit scroll, starting at the ones nearest it.
struct SearchLineStack<Row: View>: View {
  let lines: [SearchLine]
  /// The height they may take.
  let room: CGFloat
  let rowHeight: CGFloat
  /// What is searched: other words start at the field again.
  let query: String
  @ViewBuilder let row: (Int, SearchLine) -> Row

  private var height: CGFloat { CGFloat(lines.filter(\.tall).count) * rowHeight }

  var body: some View {
    if height > room {
      ScrollViewReader { reader in
        ScrollView(showsIndicators: false) { stack }
          .frame(height: max(rowHeight, room))
          .onAppear { reader.scrollTo(lines.first?.id, anchor: .bottom) }
          .onChange(of: query) { _ in reader.scrollTo(lines.first?.id, anchor: .bottom) }
      }
    } else {
      stack
    }
  }

  private var stack: some View {
    VStack(alignment: .leading, spacing: 0) {
      ForEach(Array(lines.enumerated().reversed()), id: \.element.id) { index, line in
        row(index, line)
          // Drawn upward, but read from the best match, the one nearest the field.
          .accessibilitySortPriority(SearchLine.priority(index))
      }
    }
  }
}

extension SearchLine {
  /// A label is only as tall as its words.
  var tall: Bool {
    if case .label = kind { return false }
    return true
  }

  /// Where VoiceOver comes to a line: the best match first. The pinned tabs come right after it.
  static func priority(_ index: Int) -> Double { Double(1000 - index) }
  static let pinsPriority = 999.5
}
