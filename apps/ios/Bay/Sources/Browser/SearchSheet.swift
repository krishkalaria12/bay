import BayDesign
import SwiftUI

/// The search sheet's sizes, and what fits in it. Its field rests on the keyboard; everything else stacks upward.
enum SearchSheet {
  /// Between the field and the rows over it, and between it and the keyboard.
  static let gap = Space.sm
  static let maxRows = 8
  static let topInset = Space.md
  static let cornerRadius: CGFloat = 38
  /// The least of the page left to see over the sheet, which a tap closes search on.
  static let peek = BarSize.target
  /// All the sheet holds beside its rows and pins.
  static let chrome = topInset + gap + BarSize.button + gap

  static let pinIcon: CGFloat = 48
  static let pinStep: CGFloat = 76

  /// How long the card stays after search is left: the time it takes to go back into the bar.
  static let leaving: UInt64 = 450_000_000

  private static let row: CGFloat = 56

  /// A row's height: 56, and more at large text sizes for its two lines.
  static func rowHeight(_ typeSize: DynamicTypeSize) -> CGFloat {
    max(row, TextVariant.body.line(typeSize) + TextVariant.footnote.line(typeSize) + SearchLineFace.inset * 2)
  }

  /// How many rows fit in `room`: eight, or fewer where the keyboard leaves less. The one nearest the field always shows.
  static func rows(room: CGFloat, rowHeight: CGFloat) -> Int {
    min(maxRows, max(1, Int(room / rowHeight)))
  }

  /// How wide each pinned tile is, so that with more than fit the next one shows by half at the edge.
  static func pinWidth(room: CGFloat, count: Int) -> CGFloat {
    guard CGFloat(count) * pinStep > room else { return pinStep }
    let whole = max(1, (room / pinStep - 0.5).rounded(.down))
    return room / (whole + 0.5)
  }
}

extension TextVariant {
  /// One line's height at the phone's text size.
  func line(_ typeSize: DynamicTypeSize) -> CGFloat { lineHeight * scaledSize(typeSize) / size }
}
