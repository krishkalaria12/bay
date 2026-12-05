import Foundation

enum SharedFolderWatch {
  static var sources: [String: DispatchSourceFileSystemObject] = [:]
  static var wanted = Set<String>()
  static var retry: DispatchSourceTimer?

  /// Whether a test instance may watch the folder: only inside its own data folder.
  static func allowed(_ path: String) -> Bool {
    guard path.hasPrefix("/") else { return false }
    guard TestInstance.isOne else { return true }
    guard let root = ProcessInfo.processInfo.environment["BAY_DATA_DIR"] else { return false }
    let file = URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    let base = URL(fileURLWithPath: root).resolvingSymlinksInPath().standardizedFileURL.path
    return file == base || file.hasPrefix(base + "/")
  }

  static func follow(_ paths: [String]) {
    wanted = Set(paths.filter(allowed))
    for (path, source) in sources where !wanted.contains(path) {
      source.cancel()
      sources[path] = nil
    }
    for path in wanted where sources[path] == nil {
      let fd = open(path, O_EVTONLY)
      guard fd >= 0 else { continue }
      let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .delete, .rename, .extend, .revoke], queue: .main)
      source.setEventHandler { [weak source] in
        guard let source else { return }
        let gone = !source.data.intersection([.delete, .rename, .revoke]).isEmpty
        if gone {
          sources[path] = nil
          source.cancel()
        }
        MacServices.emit("sharing.folderChanged", ["path": path])
        if gone { follow(Array(wanted)) }
      }
      source.setCancelHandler { close(fd) }
      sources[path] = source
      source.resume()
      MacServices.emit("sharing.folderChanged", ["path": path])
    }
    // An offline or missing folder has no vnode to watch. Retry only those paths; content updates stay event driven.
    if wanted.contains(where: { sources[$0] == nil }) {
      if retry == nil {
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(deadline: .now() + 2, repeating: 2)
        timer.setEventHandler { follow(Array(wanted)) }
        retry = timer
        timer.resume()
      }
    } else {
      retry?.cancel()
      retry = nil
    }
  }
}
