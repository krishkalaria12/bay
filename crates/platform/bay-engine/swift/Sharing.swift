import AppKit
import UniformTypeIdentifiers

/// The share sheet (Capture.swift's CaptureFiles.share and shareQuote, SharedFoldersModule's share, a tab's link) and
/// the shared folders' watch (SharedFoldersModule.watch). A test instance notes what it would share and never opens the
/// sheet; it watches only folders inside its own data folder.
func registerSharingServices() {
  if !TestInstance.isOne { SharedCopy.removeLeftovers() }
  // ShellModule.openTextFile: one UTF-8 file, up to a megabyte; cancellation has no result.
  MacServices.on("sharing.openText") { args, reply in
    func read(_ url: URL) {
      guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= 1_000_000,
        let text = try? String(contentsOf: url, encoding: .utf8) else { return reply(NSNull()) }
      reply(text)
    }
    if TestInstance.isOne {
      guard let root = ProcessInfo.processInfo.environment["BAY_DATA_DIR"] else { return reply(NSNull()) }
      return read(URL(fileURLWithPath: root).appendingPathComponent("boost-import.json"))
    }
    let panel = NSOpenPanel()
    panel.allowsMultipleSelection = false
    panel.canChooseDirectories = false
    panel.allowedContentTypes = (args["extensions"] as? [String] ?? []).compactMap { UTType(filenameExtension: $0) }
    panel.begin { response in
      guard response == .OK, let url = panel.url else { return reply(NSNull()) }
      read(url)
    }
  }
  MacServices.on("sharing.saveText") { args, reply in
    guard let name = args["name"] as? String, let text = args["text"] as? String else { return reply(false) }
    let leaf = URL(fileURLWithPath: name).lastPathComponent
    let target: URL
    if TestInstance.isOne {
      guard let root = ProcessInfo.processInfo.environment["BAY_DOWNLOADS_DIR"] else { return reply(false) }
      let folder = URL(fileURLWithPath: root, isDirectory: true)
      guard (try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)) != nil else { return reply(false) }
      let base = (leaf as NSString).deletingPathExtension
      let ext = (leaf as NSString).pathExtension
      var file = folder.appendingPathComponent(leaf)
      var number = 1
      while FileManager.default.fileExists(atPath: file.path) {
        file = folder.appendingPathComponent("\(base) (\(number))").appendingPathExtension(ext)
        number += 1
      }
      target = file
    } else {
      let panel = NSSavePanel()
      panel.nameFieldStringValue = leaf
      panel.canCreateDirectories = true
      guard panel.runModal() == .OK, let url = panel.url else { return reply(NSNull()) }
      target = url
    }
    do { try text.write(to: target, atomically: true, encoding: .utf8); reply(true) }
    catch { reply(false) }
  }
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
  // A page's link under its title, wherever its tab is and whether or not it's loaded: {url, title, windowId, anchor?}
  // as for a file. The sheet opens once the event that asked is over.
  MacServices.on("sharing.link") { args, reply in
    guard let link = (args["url"] as? String).flatMap({ URL(string: $0) }), let host = link.host else { return reply(false) }
    let title = (args["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? host
    if TestInstance.isOne {
      TestInstance.log("share \(title) (\(link.absoluteString))")
      return reply(true)
    }
    guard let windowId = args["windowId"] as? String, WindowManager.shared.windows[windowId] != nil else { return reply(false) }
    let anchor = args["anchor"] as? [Double]
    DispatchQueue.main.async {
      let item = NSPreviewRepresentingActivityItem(item: link as NSURL, title: title, image: nil, icon: nil)
      _ = SharingSheet.show([item], windowId: windowId, anchor: anchor)
    }
    reply(true)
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
    guard let copy = SharedCopy(of: URL(fileURLWithPath: path), name: name) else { return false }
    var items: [Any] = [NSPreviewRepresentingActivityItem(item: copy.file as NSURL, title: name, image: NSImage(contentsOf: copy.file), icon: nil)]
    if let link { items.append(link as NSURL) }
    guard show(items, windowId: windowId, anchor: anchor, copy: copy) else {
      copy.remove()
      return false
    }
    return true
  }

  static func show(_ items: [Any], windowId: String?, anchor: [Double]?, copy: SharedCopy? = nil) -> Bool {
    guard let window = windowId.flatMap({ WindowManager.shared.windows[$0] }) ?? NSApp.keyWindow,
          let view = window.contentView else { return false }
    var rect = NSRect(x: view.bounds.midX - 1, y: 40, width: 2, height: 2)
    if let a = anchor, a.count == 4 { rect = NSRect(x: a[0], y: a[1], width: max(a[2], 1), height: max(a[3], 1)) }
    if !view.isFlipped { rect.origin.y = view.bounds.height - rect.maxY }
    let current = NSSharingServicePicker(items: items)
    current.delegate = copy
    picker = current
    current.show(relativeTo: rect, of: view, preferredEdge: view.isFlipped ? .maxY : .minY)
    return true
  }
}

/// The copy a file is shared from, under its name and not the temporary file's. It goes when the sheet closes without a
/// service, when the service is done or fails, and as Bay quits; the next launch removes one that was left.
private final class SharedCopy: NSObject, NSSharingServicePickerDelegate, NSSharingServiceDelegate {
  private static let folder = FileManager.default.temporaryDirectory.appendingPathComponent("Bay Shared Captures", isDirectory: true)
  /// The copies on disk: a picker doesn't keep its delegate.
  private static var kept = Set<SharedCopy>()
  /// An app that took the file may still be reading it as its service says it's done.
  private static let readingTime: TimeInterval = 60

  let file: URL
  private let own: URL
  private var quitting: NSObjectProtocol?

  init?(of source: URL, name: String) {
    own = Self.folder.appendingPathComponent(UUID().uuidString, isDirectory: true)
    let ext = source.pathExtension.isEmpty ? "png" : source.pathExtension
    let base = name.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: ".")
    file = own.appendingPathComponent(base).appendingPathExtension(ext)
    super.init()
    do {
      try FileManager.default.createDirectory(at: own, withIntermediateDirectories: true)
      try FileManager.default.copyItem(at: source, to: file)
    } catch {
      try? FileManager.default.removeItem(at: own)
      return nil
    }
    quitting = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: nil) { [weak self] _ in
      self?.remove()
    }
    Self.kept.insert(self)
  }

  func remove() {
    try? FileManager.default.removeItem(at: own)
    if let quitting { NotificationCenter.default.removeObserver(quitting) }
    quitting = nil
    Self.kept.remove(self)
  }

  /// What an earlier run left: its copies, and a recovery kit's PDF it was still writing.
  static func removeLeftovers() {
    let files = FileManager.default
    try? files.removeItem(at: folder)
    let temporary = files.temporaryDirectory
    for name in (try? files.contentsOfDirectory(atPath: temporary.path)) ?? [] where name.hasPrefix("bay-recovery-kit-") && name.hasSuffix(".pdf") {
      try? files.removeItem(at: temporary.appendingPathComponent(name))
    }
  }

  func sharingServicePicker(_ picker: NSSharingServicePicker, didChoose service: NSSharingService?) {
    if service == nil { remove() }
  }

  func sharingServicePicker(_ picker: NSSharingServicePicker, delegateFor service: NSSharingService) -> NSSharingServiceDelegate? { self }

  func sharingService(_ service: NSSharingService, didShareItems items: [Any]) {
    DispatchQueue.main.asyncAfter(deadline: .now() + Self.readingTime) { self.remove() }
  }

  func sharingService(_ service: NSSharingService, didFailToShareItems items: [Any], error: Error) { remove() }
}
