import ActivityKit
import Foundation

@available(iOS 16.2, *)
struct DownloadAttributes: ActivityAttributes {
  struct ContentState: Codable, Hashable {
    enum Phase: String, Codable { case active, completed, interrupted }
    let phase: Phase
    let received: Int64
    let total: Int64

    var fraction: Double? {
      guard total > 0 else { return nil }
      return min(1, Double(max(0, received)) / Double(total))
    }

    var bytes: String { ByteCountFormatter.string(fromByteCount: max(0, received), countStyle: .file) }
  }

  // The engine generates an unrelated UUID for each download. No file or site metadata.
  let id: String
  let downloading: String
  let completed: String
  let interrupted: String
  let stale: String
}
