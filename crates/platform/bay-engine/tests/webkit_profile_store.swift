import WebKit

// Creation and removal must run in separate processes. Even checking for the store before removal
// can initialize WebKit and hide the startup crash.
@main
struct WebKitProfileStoreTests {
  static func main() {
    let mode = CommandLine.arguments[1]
    let identifier = UUID(uuidString: CommandLine.arguments[2])!
    func checkStore(present: Bool) {
      WKWebsiteDataStore.fetchAllDataStoreIdentifiers { ids in
        precondition(ids.contains(identifier) == present, "unexpected store state after \(mode)")
        exit(0)
      }
    }

    switch mode {
    case "create":
      let store = WKWebsiteDataStore(forIdentifier: identifier)
      store.fetchDataRecords(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes()) { _ in
        checkStore(present: true)
      }
    case "remove":
      removeWebKitProfileStore(identifier) { error in
        precondition(error == nil, "store removal failed: \(String(describing: error))")
        checkStore(present: false)
      }
    default:
      fatalError("expected create or remove")
    }
    RunLoop.main.run(until: Date().addingTimeInterval(15))
    fatalError("timed out waiting for WebKit")
  }
}
