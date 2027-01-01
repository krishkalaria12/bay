import Foundation

// Compiled with swift/{SharedFolderWatch,ServiceNames.g}.swift against a temporary directory.
enum TestInstance { static let isOne = true }
enum MacServices {
  static var changes: [String] = []
  static func emit(_ event: MacEvent, _ args: [String: String]) {
    if event == .sharingFolderChanged, let path = args["path"] { changes.append(path) }
  }
}

@main
struct SharedFolderWatchTests {
  static func settle(_ seconds: TimeInterval = 0.35) {
    RunLoop.main.run(until: Date().addingTimeInterval(seconds))
  }

  static func main() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    setenv("BAY_DATA_DIR", root.path, 1)
    let folder = root.appendingPathComponent("shared")
    SharedFolderWatch.follow([folder.path])
    precondition(SharedFolderWatch.sources.isEmpty)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    settle(2.3)
    precondition(SharedFolderWatch.sources[folder.path] != nil, "a folder missing at launch must recover")
    MacServices.changes.removeAll()
    try Data("one".utf8).write(to: folder.appendingPathComponent("one.url"))
    settle()
    precondition(MacServices.changes.contains(folder.path), "recovered folders must publish changes")
    try FileManager.default.moveItem(at: folder, to: root.appendingPathComponent("old"))
    settle()
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    settle(2.3)
    MacServices.changes.removeAll()
    try Data("two".utf8).write(to: folder.appendingPathComponent("two.url"))
    settle()
    precondition(MacServices.changes.contains(folder.path), "a replaced folder must watch its new vnode")
    SharedFolderWatch.follow([])
    settle()
    MacServices.changes.removeAll()
    try Data("three".utf8).write(to: folder.appendingPathComponent("three.url"))
    settle()
    precondition(MacServices.changes.isEmpty, "unbinding must cancel the watch and retry")
    print("shared folder watcher recovery passed")
  }
}
