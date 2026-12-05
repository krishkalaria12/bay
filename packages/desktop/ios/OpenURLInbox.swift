import Foundation

public enum OpenURLInbox {
  struct Batch {
    let urls: [String]
    let sourceApp: String?
  }

  static var pending: [Batch] = []
  static var deliver: ((Batch) -> Void)?

  public static func receive(_ urls: [URL], sourceApp: String? = nil) {
    let batch = Batch(urls: urls.map(\.absoluteString), sourceApp: sourceApp)
    if let deliver { deliver(batch) } else { pending.append(batch) }
  }
}
