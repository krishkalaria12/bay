import Foundation
import Photos
import UIKit

/// Answers a save once: done, or why not.
typealias Reply = (Result<Void, Error>) -> Void

// Saving images (B13): fetched, then added to the user's photo library, as Safari's image menu does.
enum BayImages {
  static func save(_ urlString: String, promise: @escaping Reply) {
    guard
      let url = URL(string: urlString),
      let scheme = url.scheme?.lowercased(),
      scheme == "http" || scheme == "https"
    else {
      promise(.failure(EngineError.imageAddress))
      return
    }
    // Some CDNs answer only a browser; URLSession's own agent gets 403s, so Bay presents as it loads the page.
    var request = URLRequest(url: url)
    request.setValue("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1", forHTTPHeaderField: "User-Agent")
    URLSession.shared.dataTask(with: request) { data, _, error in
      guard error == nil, let data, let image = UIImage(data: data) else {
        DispatchQueue.main.async { promise(.failure(EngineError.imageFetch)) }
        return
      }
      let adding = PHPhotoLibrary.authorizationStatus(for: .addOnly)
      if adding == .authorized || adding == .limited {
        add(image, promise: promise)
      } else {
        PHPhotoLibrary.requestAuthorization(for: .addOnly) { status in
          DispatchQueue.main.async {
            if status == .authorized || status == .limited { add(image, promise: promise) }
            else { promise(.failure(EngineError.photosDenied)) }
          }
        }
      }
    }.resume()
  }

  private static func add(_ image: UIImage, promise: @escaping Reply) {
    PHPhotoLibrary.shared().performChanges {
      PHAssetChangeRequest.creationRequestForAsset(from: image)
    } completionHandler: { done, _ in
      DispatchQueue.main.async {
        promise(done ? .success(()) : .failure(EngineError.photosSave))
      }
    }
  }
}

// Snapshots outlive their views so closed and archived tabs can retain thumbnails.
enum BayEngineSnapshots {
  static var directory: URL? {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
      .appendingPathComponent("bay-engine-snapshots", isDirectory: true)
  }

  /// Deletes snapshots that aren't in `keep` (file URLs). Recent files stay: their tab may not have been told yet.
  static func prune(keeping keep: [String]) {
    guard let directory else { return }
    let names = Set(keep.compactMap { URL(string: $0)?.lastPathComponent })
    let cutoff = Date().addingTimeInterval(-30)
    let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
    for file in files where !names.contains(file.lastPathComponent) {
      let modified = (try? file.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantFuture
      if modified < cutoff { try? FileManager.default.removeItem(at: file) }
    }
  }
}

/// Tab state files (B6): WebKit's `interactionState` archived per tab id, in the caches directory, so a relaunch or a
/// remounted tab gets its history, scroll position and form text back. Private tabs never write one.
final class BayEngineTabStates {
  static let shared = BayEngineTabStates {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
      .appendingPathComponent("bay-engine-tab-states", isDirectory: true)
  }

  private let directory: @Sendable () -> URL?
  private let queue: DispatchQueue
  private let lock = NSLock()
  private var pending: [String: Save] = [:]

  init(queue: DispatchQueue = DispatchQueue(label: "bay.tab-states", qos: .utility, autoreleaseFrequency: .workItem),
       directory: @escaping @Sendable () -> URL?) {
    self.queue = queue
    self.directory = directory
  }

  private final class Save {
    var state: Any
    var profile: String

    init(_ state: Any, _ profile: String) {
      self.state = state
      self.profile = profile
    }
  }

  // Only the pending slots are shared. Never hold the lock while archiving or touching disk.
  func save(_ state: Any, key: String, profile: String) {
    lock.lock()
    defer { lock.unlock() }
    if let save = pending[key] {
      save.state = state
      save.profile = profile
      return
    }
    let save = Save(state, profile)
    pending[key] = save
    queue.async {
      self.lock.lock()
      if self.pending[key] === save { self.pending[key] = nil }
      self.lock.unlock()
      self.write(save.state, key: key, profile: save.profile)
    }
  }

  // Freeze earlier saves in place. A later save must never move ahead of a read, removal or flush.
  private func ordered(_ work: @escaping @Sendable () -> Void) {
    lock.lock()
    pending.removeAll()
    queue.async(execute: work)
    lock.unlock()
  }

  func flush() {
    lock.lock()
    pending.removeAll()
    lock.unlock()
    queue.sync {}
  }

  /// Tab ids are the key; anything else is refused, so a key can never name a file outside the directory.
  private func isSafeKey(_ key: String) -> Bool {
    !key.isEmpty && key.count <= 120 && key.range(of: "^[A-Za-z0-9._-]+$", options: .regularExpression) != nil
  }

  private func file(for key: String) -> URL? {
    guard isSafeKey(key), let directory = directory() else { return nil }
    return directory.appendingPathComponent("\(key).state")
  }

  /// A tab ID survives a move. Never give WebKit a history or form archive from another Space.
  private struct SavedPage: Codable {
    let profile: String
    let interaction: Data
  }

  func discard(key: String) {
    ordered {
      if let file = self.file(for: key) { try? FileManager.default.removeItem(at: file) }
    }
  }

  private func write(_ state: Any, key: String, profile: String) {
    guard let file = file(for: key) else { return }
    do {
      try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      // WebKit's state is its own opaque archive, so secure coding can't be required to read it back.
      let interaction = try NSKeyedArchiver.archivedData(withRootObject: state, requiringSecureCoding: false)
      let data = try PropertyListEncoder().encode(SavedPage(profile: profile, interaction: interaction))
      try data.write(to: file, options: .atomic)
    } catch {
      NSLog("BayEngineTabStates: couldn't save %@: %@", key, error.localizedDescription)
    }
  }

  func load(key: String, profile: String, completion: @escaping (Any?) -> Void) {
    ordered {
      let state = self.read(key: key, profile: profile)
      DispatchQueue.main.async { completion(state) }
    }
  }

  private func read(key: String, profile: String) -> Any? {
    guard let file = file(for: key), let data = try? Data(contentsOf: file) else { return nil }
    // A pre-profile archive cannot prove ownership. The tab still opens its saved URL.
    guard let page = try? PropertyListDecoder().decode(SavedPage.self, from: data), page.profile == profile else {
      try? FileManager.default.removeItem(at: file)
      return nil
    }
    return try? NSKeyedUnarchiver.unarchiveTopLevelObjectWithData(page.interaction)
  }

  /// Deletes states whose tab ids aren't in `keep`. Recent files stay: their tab may not have been told yet.
  func prune(keeping keep: [String]) {
    ordered { self.removeOldStates(keeping: keep) }
  }

  private func removeOldStates(keeping keep: [String]) {
    guard let directory = directory() else { return }
    let names = Set(keep.filter(isSafeKey))
    let cutoff = Date().addingTimeInterval(-30)
    let files = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
    for file in files where !names.contains(file.deletingPathExtension().lastPathComponent) {
      let modified = (try? file.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantFuture
      if modified < cutoff { try? FileManager.default.removeItem(at: file) }
    }
  }

  @MainActor func clear() async throws {
    try await withCheckedThrowingContinuation { (result: CheckedContinuation<Void, Error>) in
      ordered {
        result.resume(with: Result {
          if let directory = self.directory(), FileManager.default.fileExists(atPath: directory.path) {
            try FileManager.default.removeItem(at: directory)
          }
        })
      }
    }
  }
}
