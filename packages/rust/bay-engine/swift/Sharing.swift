import AppKit

/// The share sheet (Capture.swift's CaptureFiles.share and shareQuote, SharedFoldersModule's share) and the shared
/// folders' watch (SharedFoldersModule.watch). A test instance notes what it would share and never opens the sheet; it
/// watches only folders inside its own data folder.
func registerSharingServices() {
  // A file under its own name (a capture, an Easel's PNG, a quote card with its link): {path, name, url?, windowId,
  // anchor?: [x, y, width, height] in the window's content from its top-left}.
  MacServices.on("sharing.file") { args, reply in
    guard let path = args["path"] as? String, path.hasPrefix("/"), FileManager.default.fileExists(atPath: path) else {
      return reply(false)
    }
    let name = (args["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "Image"
    let link = (args["url"] as? String).flatMap { URL(string: $0) }
    if TestInstance.isOne {
      TestInstance.log("share \(name) (\(path)) \(link?.absoluteString ?? "")")
      return reply(true)
    }
    reply(SharingSheet.file(path: path, name: name, link: link, windowId: args["windowId"] as? String, anchor: args["anchor"] as? [Double]))
  }
  // A folder, where iCloud Drive's Collaborate invites people to it (Invite People…): {path, windowId}.
  MacServices.on("sharing.folder") { args, reply in
    guard let path = args["path"] as? String, path.hasPrefix("/") else { return reply(false) }
    var directory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: path, isDirectory: &directory), directory.boolValue else { return reply(false) }
    if TestInstance.isOne {
      TestInstance.log("invite people to \(path)")
      return reply(true)
    }
    reply(SharingSheet.show([URL(fileURLWithPath: path) as NSURL], windowId: args["windowId"] as? String, anchor: nil))
  }
  // The folders to watch, all at once: {paths}. Each change is "sharing.folderChanged" {path}.
  MacServices.on("sharing.watch") { args, reply in
    SharedFolderWatch.follow(args["paths"] as? [String] ?? [])
    reply(true)
  }
}

private enum SharingSheet {
  static var picker: NSSharingServicePicker?

  static func file(path: String, name: String, link: URL?, windowId: String?, anchor: [Double]?) -> Bool {
    // Shared under its name, not the temporary file's.
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("Bay Shared Captures", isDirectory: true)
    try? FileManager.default.removeItem(at: dir)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let ext = URL(fileURLWithPath: path).pathExtension.isEmpty ? "png" : URL(fileURLWithPath: path).pathExtension
    let base = name.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: ".")
    let file = dir.appendingPathComponent(base).appendingPathExtension(ext)
    guard (try? FileManager.default.copyItem(at: URL(fileURLWithPath: path), to: file)) != nil else { return false }
    var items: [Any] = [NSPreviewRepresentingActivityItem(item: file as NSURL, title: name, image: NSImage(contentsOf: file), icon: nil)]
    if let link { items.append(link as NSURL) }
    return show(items, windowId: windowId, anchor: anchor)
  }

  static func show(_ items: [Any], windowId: String?, anchor: [Double]?) -> Bool {
    guard let window = windowId.flatMap({ WindowManager.shared.windows[$0] }) ?? NSApp.keyWindow,
          let view = window.contentView else { return false }
    var rect = NSRect(x: view.bounds.midX - 1, y: 40, width: 2, height: 2)
    if let a = anchor, a.count == 4 { rect = NSRect(x: a[0], y: a[1], width: max(a[2], 1), height: max(a[3], 1)) }
    if !view.isFlipped { rect.origin.y = view.bounds.height - rect.maxY }
    let current = NSSharingServicePicker(items: items)
    picker = current
    current.show(relativeTo: rect, of: view, preferredEdge: view.isFlipped ? .maxY : .minY)
    return true
  }
}

private enum SharedFolderWatch {
  static var sources: [String: DispatchSourceFileSystemObject] = [:]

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
    let wanted = Set(paths.filter(allowed))
    for (path, source) in sources where !wanted.contains(path) {
      source.cancel()
      sources[path] = nil
    }
    for path in wanted where sources[path] == nil {
      let fd = open(path, O_EVTONLY)
      guard fd >= 0 else { continue }
      let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .delete, .rename, .extend], queue: .main)
      source.setEventHandler { MacServices.emit("sharing.folderChanged", ["path": path]) }
      source.setCancelHandler { close(fd) }
      sources[path] = source
      source.resume()
    }
  }
}
