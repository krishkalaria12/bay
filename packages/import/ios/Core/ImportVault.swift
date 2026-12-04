import Foundation

// What an import read that must not reach JS (cookie values, card numbers), kept in memory until the app writes it
// into a profile or drops it. Entries go after ten minutes; dropping the last reference wipes the secrets (SecretBytes).
final class ImportVault: @unchecked Sendable {
  struct Entry {
    var cookies: [Cookie]
    var addresses: [ImportedAddress]
    var cards: [ImportedCard]
    var kept: Date
  }

  private static let lifetime: TimeInterval = 600
  private let lock = NSLock()
  private var entries: [String: Entry] = [:]

  func keep(cookies: [Cookie], addresses: [ImportedAddress], cards: [ImportedCard]) -> String? {
    guard !cookies.isEmpty || !addresses.isEmpty || !cards.isEmpty else { return nil }
    let token = UUID().uuidString
    lock.withLock {
      purge()
      entries[token] = Entry(cookies: cookies, addresses: addresses, cards: cards, kept: Date())
    }
    DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + Self.lifetime + 1) { [weak self] in
      self?.lock.withLock { self?.purge() }
    }
    return token
  }

  func take(_ token: String) -> Entry? {
    lock.withLock {
      purge()
      return entries.removeValue(forKey: token)
    }
  }

  func discard(_ token: String) { _ = take(token) }
  func discardAll() { lock.withLock { entries.removeAll() } }

  private func purge() {
    let cutoff = Date().addingTimeInterval(-Self.lifetime)
    entries = entries.filter { $0.value.kept > cutoff }
  }
}

