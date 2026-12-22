import WebKit

func removeWebKitProfileStore(_ identifier: UUID, completion: @escaping (Error?) -> Void) {
  // Cleanup on launch can be the first use of WebKit. On macOS 27, removal then crashes dispatching
  // its completion to an uninitialized run loop. Initialize it without opening the store being deleted.
  _ = WKWebsiteDataStore.nonPersistent()
  WKWebsiteDataStore.remove(forIdentifier: identifier, completionHandler: completion)
}
