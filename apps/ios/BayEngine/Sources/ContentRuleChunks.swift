import Foundation

/// The Rust converter emits a UTF-8 JSON array of rule objects. Find object boundaries without
/// materializing their dictionaries or changing escapes, numbers or rule order. WebKit validates each rule.
struct ContentRuleChunks {
  let lists: [String]
  let count: Int

  init?(_ bytes: UnsafeRawBufferPointer, limit: Int = 50_000) {
    var index = 0
    func skipWhitespace() {
      while index < bytes.count {
        switch bytes[index] {
        case 9, 10, 13, 32: index += 1
        default: return
        }
      }
    }

    skipWhitespace()
    guard limit > 0, index < bytes.count, bytes[index] == UInt8(ascii: "[") else { return nil }
    index += 1
    skipWhitespace()
    var start = index
    var count = 0
    var lists: [String] = []
    while index < bytes.count, bytes[index] != UInt8(ascii: "]") {
      guard bytes[index] == UInt8(ascii: "{") else { return nil }
      var depth = 1
      index += 1
      while index < bytes.count, depth > 0 {
        let byte = bytes[index]
        index += 1
        switch byte {
        case UInt8(ascii: "\""): // Skip a string, including escaped quotes and backslashes.
          while index < bytes.count, bytes[index] != UInt8(ascii: "\"") {
            index += bytes[index] == UInt8(ascii: "\\") ? 2 : 1
          }
          guard index < bytes.count else { return nil }
          index += 1
        case UInt8(ascii: "{"): depth += 1
        case UInt8(ascii: "}"): depth -= 1
        default: break
        }
      }
      guard depth == 0 else { return nil }
      count += 1
      let end = index
      skipWhitespace()
      guard index < bytes.count else { return nil }
      let last = bytes[index] == UInt8(ascii: "]")
      let full = count.isMultiple(of: limit)
      if full || last {
        let length = end - start
        lists.append(String(unsafeUninitializedCapacity: length + 2) { buffer in
          buffer[0] = UInt8(ascii: "[")
          bytes[start..<end].copyBytes(to: UnsafeMutableBufferPointer(rebasing: buffer[1...]))
          buffer[length + 1] = UInt8(ascii: "]")
          return length + 2
        })
      }
      if last { break }
      guard bytes[index] == UInt8(ascii: ",") else { return nil }
      index += 1
      skipWhitespace()
      guard index < bytes.count, bytes[index] == UInt8(ascii: "{") else { return nil }
      if full { start = index }
    }
    guard index < bytes.count else { return nil }
    index += 1
    skipWhitespace()
    guard index == bytes.count else { return nil }
    self.lists = lists
    self.count = count
  }
}
