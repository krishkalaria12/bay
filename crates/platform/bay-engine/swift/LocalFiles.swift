import AppKit
import UniformTypeIdentifiers

// Spotlight may not have indexed a new file yet, or indexing may be disabled
// for the selected folder. Read the same metadata directly in that case.
private func isScreenCapture(_ url: URL) -> Bool {
  let key = "kMDItemIsScreenCapture"
  if let flag = NSMetadataItem(url: url)?.value(forAttribute: key) as? Bool { return flag }
  var buffer = [UInt8](repeating: 0, count: 512)
  let count = buffer.withUnsafeMutableBytes { bytes in
    getxattr(url.path, "com.apple.metadata:" + key, bytes.baseAddress, bytes.count, 0, XATTR_NOFOLLOW)
  }
  guard count > 0, let flag = try? PropertyListSerialization.propertyList(
    from: Data(buffer.prefix(count)), options: [], format: nil) else { return false }
  return (flag as? Bool) == true || (flag as? String) == "1"
}

/// Finder files in the sidebar (packages/desktop/macos/LocalFileAccess.swift): the access a drop or the file picker gave,
/// the folders' entries and their changes, and files dragged out of a row.
func registerLocalFileServices() {
  func path(_ args: [String: Any]) -> (String, String) { (args["root"] as? String ?? "", args["relative"] as? String ?? "") }
  func onQueue(_ name: String, _ work: @escaping (String, String) -> Any) {
    MacServices.on(name) { args, reply in
      let (root, relative) = path(args)
      localFileQueue.async { reply(work(root, relative)) }
    }
  }
  // Read only direct children of the folder selected in Library. Index lookups
  // run on the file queue. A screenshot-like filename never qualifies by itself.
  MacServices.on("localFiles.screenshots") { args, reply in
    guard let root = args["root"] as? String, root.hasPrefix("/"), let since = args["since"] as? Double else {
      return reply(nil)
    }
    localFileQueue.async {
      let folder = URL(fileURLWithPath: root, isDirectory: true)
      let keys: Set<URLResourceKey> = [.creationDateKey, .isRegularFileKey, .isSymbolicLinkKey, .contentTypeKey]
      let files: [URL]
      do {
        guard try folder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink == false else {
          return reply(["error": "access"])
        }
        files = try FileManager.default.contentsOfDirectory(
          at: folder, includingPropertiesForKeys: Array(keys), options: [.skipsHiddenFiles])
      } catch {
        let failure = error as NSError
        let denied = (failure.domain == NSCocoaErrorDomain && failure.code == NSFileReadNoPermissionError)
          || (failure.domain == NSPOSIXErrorDomain && [EACCES, EPERM].contains(Int32(failure.code)))
        return reply(["error": denied ? "access" : "temporary"])
      }
      let rows: [[String: Any]] = files.compactMap { url in
        guard let info = try? url.resourceValues(forKeys: keys),
              info.isRegularFile == true, info.isSymbolicLink == false,
              let created = info.creationDate?.timeIntervalSince1970, created * 1000 >= since,
              info.contentType?.conforms(to: .image) == true,
              isScreenCapture(url),
              let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let number = attributes[.systemFileNumber] as? NSNumber else { return nil }
        return ["id": number.stringValue, "created": Int64(created * 1000), "path": url.path]
      }
      reply(rows)
    }
  }
  onQueue("localFiles.inspect") { LocalFileBookmarks.shared.inspect($0, $1) }
  onQueue("localFiles.list") { LocalFileBookmarks.shared.list($0, $1) }
  MacServices.on("localFiles.open") { args, reply in
    let (root, relative) = path(args)
    guard TestInstance.isOne else { return reply(LocalFileBookmarks.shared.open(root, relative)) }
    let access = LocalFileBookmarks.shared.inspect(root, relative)
    if access["status"] as? String == "available", access["browserReadable"] as? Bool != true {
      TestInstance.log("open \(access["path"] ?? "") in its app")
    }
    reply(access)
  }
  // Only for paths AppKit gave: files dropped on the sidebar.
  MacServices.on("localFiles.grant") { args, reply in
    var files: [[String: Any]] = []
    var errors: [String] = []
    for path in args["paths"] as? [String] ?? [] {
      let url = URL(fileURLWithPath: path)
      do { files.append(try LocalFileBookmarks.shared.grant(url, alias: args["alias"] as? String)) } catch {
        errors.append("Couldn’t pin \(url.lastPathComponent): \(error.localizedDescription)")
      }
    }
    reply(["files": files, "errors": errors])
  }
  MacServices.on("localFiles.reconnect") { args, reply in
    let root = args["root"] as? String ?? ""
    guard !TestInstance.isOne else {
      TestInstance.log("ask where \(root) is")
      return reply(["located": false])
    }
    let panel = NSOpenPanel()
    panel.canChooseFiles = args["kind"] as? String != "folder"
    panel.canChooseDirectories = args["kind"] as? String != "file"
    panel.allowsMultipleSelection = false
    panel.message = "Choose the file or folder to make available on this Mac."
    panel.prompt = "Allow Access"
    panel.directoryURL = URL(fileURLWithPath: root).deletingLastPathComponent()
    panel.begin { result in
      guard result == .OK, let url = panel.url else { return reply(["located": false]) }
      do {
        _ = try LocalFileBookmarks.shared.grant(url, alias: root)
        reply(["located": true])
      } catch { reply(["located": false, "error": error.localizedDescription]) }
    }
  }
  // The folders the sidebar lists now: a change in one is told as "localFiles.changed".
  MacServices.on("localFiles.watch") { args, reply in
    FolderWatch.follow((args["folders"] as? [[String]] ?? []).filter { $0.count == 2 })
    reply(nil)
  }
  // A file or folder dragged out of the window, from its row (a pin's) or a download's card (its own path).
  MacServices.on("localFiles.drag") { args, reply in
    let (root, relative) = path(args)
    let item = args["pinned"] as? Bool == true
      ? LocalFileNativeDrag.item(root, relative)
      : FileManager.default.fileExists(atPath: root) ? NSDraggingItem(pasteboardWriter: NSURL(fileURLWithPath: root)) : nil
    reply(item.map { FileDragSource.shared.begin($0, windowId: args["window"] as? String ?? "") } ?? false)
  }
  // Later, out of the harness's call: GPUI drops the drag's events while the app is busy with it.
  MacServices.on("localFiles.devDrop") { args, reply in
    DispatchQueue.main.async {
      LocalFileDrop.run(
        windowId: args["window"] as? String ?? "", paths: args["paths"] as? [String] ?? [],
        point: NSPoint(x: args["x"] as? Double ?? 0, y: args["y"] as? Double ?? 0), perform: args["perform"] as? Bool == true, reply)
    }
  }
}

/// Files dragged from GPUI's view: its window is Chrome's and can't be the drag's source itself.
final class FileDragSource: NSObject, NSDraggingSource {
  static let shared = FileDragSource()

  func begin(_ item: NSDraggingItem, windowId: String) -> Bool {
    guard let url = item.item as? URL, let window = WindowManager.shared.windows[windowId], let view = WindowManager.shared.root(of: window) else {
      return false
    }
    guard !TestInstance.isOne else {
      TestInstance.log("drag \(url.path)")
      return true
    }
    guard let event = NSApp.currentEvent, event.window === window else { return false }
    let point = view.convert(event.locationInWindow, from: nil)
    item.setDraggingFrame(
      NSRect(x: point.x - 16, y: point.y - 16, width: 32, height: 32), contents: NSWorkspace.shared.icon(forFile: url.path))
    view.beginDraggingSession(with: [item], event: event, source: self)
    return true
  }

  // Chromium pages are inside Bay too. They need .copy to accept a file URL as an upload.
  func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
    context == .outsideApplication ? [.copy, .generic] : .copy
  }
}

/// Watches the folders given, telling of a change once things settle.
enum FolderWatch {
  private static var sources: [[String]: DispatchSourceFileSystemObject] = [:]
  private static var due = false

  static func follow(_ folders: [[String]]) {
    let wanted = Set(folders)
    for (key, source) in sources where !wanted.contains(key) {
      source.cancel()
      sources[key] = nil
    }
    for key in wanted where sources[key] == nil {
      guard let url = LocalFileBookmarks.shared.authorizedURL(key[0], key[1]) else { continue }
      let file = open(url.path, O_EVTONLY)
      guard file >= 0 else { continue }
      let source = DispatchSource.makeFileSystemObjectSource(
        fileDescriptor: file, eventMask: [.write, .delete, .rename], queue: .main)
      source.setEventHandler { [weak source] in
        // A folder moved or replaced is another file: the next follow opens it again.
        if let source, !source.data.isDisjoint(with: [.delete, .rename]) {
          source.cancel()
          sources[key] = nil
        }
        changed()
      }
      source.setCancelHandler { close(file) }
      sources[key] = source
      source.resume()
    }
  }

  private static func changed() {
    guard !due else { return }
    due = true
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
      due = false
      MacServices.emit("localFiles.changed")
    }
  }
}

/// Files dropped at a point of a test instance's window (points from its content's top-left), through the AppKit
/// destination there with a pasteboard of its own: GPUI's view, which hands a page its drops.
enum LocalFileDrop {
  static func run(windowId: String, paths: [String], point: NSPoint, perform: Bool, _ reply: @escaping MacServices.Reply) {
    guard TestInstance.isOne else { return reply(["error": "test instances only"]) }
    guard let window = WindowManager.shared.windows[windowId], let content = WindowManager.shared.root(of: window) else {
      return reply(["error": "no window \(windowId)", "windows": Array(WindowManager.shared.windows.keys)])
    }
    guard let destination = gpuiView(content) else { return reply(["error": "no GPUI view in \(windowId)"]) }
    let items = paths.map { NSDraggingItem(pasteboardWriter: NSURL(fileURLWithPath: $0)) }
    guard let board = LocalFileNativeDrag.pasteboard(items) else { return reply(["error": "cannot write file pasteboard"]) }
    let location = content.convert(NSPoint(x: point.x, y: content.isFlipped ? point.y : content.bounds.height - point.y), to: nil)
    let info = LocalFileTestDraggingInfo(window: window, board: board, point: location, source: nil, items: items)
    let entered = destination.draggingEntered(info)
    var attempts = 0
    func step() {
      attempts += 1
      let updated = destination.draggingUpdated(info)
      // A page answers the drag asynchronously: its operation gets time to come back.
      if attempts < 4 || (updated.isEmpty && attempts < 12) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { step() }
        return
      }
      // Without `perform`, the drag leaves instead: GPUI's drop activates the app, which a test instance never does.
      var performed = false
      if perform {
        performed = destination.prepareForDragOperation(info) && destination.performDragOperation(info)
        destination.concludeDragOperation(info)
      } else {
        destination.draggingExited(info)
      }
      board.releaseGlobally()
      reply([
        "destination": String(describing: type(of: destination)), "entered": entered.rawValue, "updated": updated.rawValue,
        "performed": performed,
      ])
    }
    step()
  }

  private static func gpuiView(_ view: NSView) -> NSView? {
    // AccessKit subclasses GPUI's view at run time.
    if let gpui = NSClassFromString("GPUIView"), view.isKind(of: gpui) { return view }
    for child in view.subviews { if let found = gpuiView(child) { return found } }
    return nil
  }
}
