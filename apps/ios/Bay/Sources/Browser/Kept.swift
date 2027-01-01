import SwiftUI

/// What was last read for a key, and only read again for another: a list asks for its rows on every redraw.
@MainActor
final class Kept<Key: Equatable, Value> {
  private var last: (key: Key, value: Value)?

  func value(for key: Key, read: () -> Value) -> Value {
    if let last, last.key == key { return last.value }
    let value = read()
    last = (key, value)
    return value
  }
}

/// Where a list's rows sit, for a drag to find the one it's over. A class, not view state: scrolling moves every row
/// each frame, and nothing drawn follows from it.
@MainActor
final class RowFrames {
  var rects: [String: CGRect] = [:]
}
