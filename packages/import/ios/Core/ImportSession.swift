import Foundation

/// One import run. Ending it rejects queued work, wipes keys and drops secrets even when no native read started.
final class ImportSession {
  let importer: Importer?
  let cancellation = Cancellation()
  private let lock = NSLock()
  private let vault = ImportVault()
  private var ended = false

  init(importer: Importer?) { self.importer = importer }

  func keep(cookies: [Cookie], addresses: [ImportedAddress], cards: [ImportedCard]) throws -> String? {
    try lock.withLock {
      guard !ended else { throw ImportError.cancelled }
      return vault.keep(cookies: cookies, addresses: addresses, cards: cards)
    }
  }

  func take(_ token: String) -> ImportVault.Entry? {
    lock.withLock { ended ? nil : vault.take(token) }
  }

  func end() {
    lock.withLock {
      ended = true
      cancellation.cancel()
      importer?.forgetKeys()
      vault.discardAll()
    }
  }
}

