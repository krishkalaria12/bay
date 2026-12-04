import AppKit
import UniformTypeIdentifiers

let localFileQueue = DispatchQueue(label: "bay.local-files", qos: .userInitiated)

// This file is never part of a session or sync payload. A path arriving through sync does not grant access.
// Keep one security-scope lease per root for the process: Chromium reads tabs/uploads asynchronously.
final class LocalFileBookmarks {
  static let shared = LocalFileBookmarks()
  private var bookmarks: [String: Data] = [:]
  private var resolved: [String: URL] = [:]
  private var leases: [String: URL] = [:]
  private let lock = NSRecursiveLock()
  private var terminationObserver: NSObjectProtocol?

  private init() {
    if let url = try? ShellModule.documentURL("local-file-access.plist"),
       let data = try? Data(contentsOf: url),
       let saved = try? PropertyListDecoder().decode([String: Data].self, from: data) {
      bookmarks = saved
    }
    terminationObserver = NotificationCenter.default.addObserver(
      forName: NSApplication.willTerminateNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.releaseAll() }
  }

  deinit {
    if let terminationObserver { NotificationCenter.default.removeObserver(terminationObserver) }
    releaseAll()
  }

  private func releaseAll() {
    lock.lock()
    defer { lock.unlock() }
    for url in leases.values { url.stopAccessingSecurityScopedResource() }
    leases.removeAll()
    resolved.removeAll()
  }

  private func save() throws {
    let url = try ShellModule.documentURL("local-file-access.plist")
    try PropertyListEncoder().encode(bookmarks).write(to: url, options: .atomic)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
  }

  // Called only with URLs from AppKit's drop/picker, never with an untrusted JS path.
  func grant(_ url: URL, alias: String? = nil) throws -> [String: Any] {
    lock.lock()
    defer { lock.unlock() }
    guard url.isFileURL else { throw CocoaError(.fileReadUnsupportedScheme) }
    let url = url.standardizedFileURL
    let temporaryAccess = url.startAccessingSecurityScopedResource()
    defer { if temporaryAccess { url.stopAccessingSecurityScopedResource() } }
    let values = try url.resourceValues(forKeys: [.isDirectoryKey, .isReadableKey])
    guard values.isReadable != false else { throw CocoaError(.fileReadNoPermission) }
    let data = try url.bookmarkData(options: [.withSecurityScope, .securityScopeAllowOnlyReadAccess], includingResourceValuesForKeys: nil, relativeTo: nil)
    let keys = Set([url.path, alias ?? url.path])
    let previous = bookmarks
    for key in keys { bookmarks[key] = data }
    do { try save() } catch { bookmarks = previous; throw error }
    // Reconnecting a root replaces its lease too. The alias keeps existing pins and undo snapshots valid.
    for key in keys {
      if let old = leases.removeValue(forKey: key) { old.stopAccessingSecurityScopedResource() }
      resolved.removeValue(forKey: key)
    }
    return ["path": url.path, "name": url.lastPathComponent, "kind": values.isDirectory == true ? "folder" : "file"]
  }

  private func root(_ path: String) -> URL? {
    // Grants are keyed by the standardized path (/private/var/… is stored as /var/…).
    let path = bookmarks[path] == nil ? URL(fileURLWithPath: path).standardizedFileURL.path : path
    if let cached = resolved[path], FileManager.default.fileExists(atPath: cached.path) { return cached }
    if let old = leases.removeValue(forKey: path) { old.stopAccessingSecurityScopedResource() }
    resolved.removeValue(forKey: path)
    guard let data = bookmarks[path] else { return nil }
    var stale = false
    guard let url = try? URL(resolvingBookmarkData: data, options: [.withSecurityScope, .withoutUI], relativeTo: nil, bookmarkDataIsStale: &stale) else { return nil }
    let accessing = url.startAccessingSecurityScopedResource()
    if accessing { leases[path] = url }
    resolved[path] = url
    // A non-App-Sandbox build may not need a scope, but the native bookmark is still required.
    if stale, let refreshed = try? url.bookmarkData(options: [.withSecurityScope, .securityScopeAllowOnlyReadAccess], includingResourceValuesForKeys: nil, relativeTo: nil) {
      let previous = bookmarks
      bookmarks[path] = refreshed
      do { try save() } catch { bookmarks = previous }
    }
    return url
  }

  // Reject traversal and symlink escapes. A folder bookmark is authority only for that folder's descendants.
  func authorizedURL(_ path: String, _ relative: String) -> URL? {
    lock.lock()
    defer { lock.unlock() }
    guard !relative.hasPrefix("/"), !relative.split(separator: "/").contains(".."), let root = root(path) else { return nil }
    let base = root.resolvingSymlinksInPath().standardizedFileURL
    let url = relative.isEmpty ? base : base.appendingPathComponent(relative).resolvingSymlinksInPath().standardizedFileURL
    guard url.path == base.path || url.path.hasPrefix(base.path.hasSuffix("/") ? base.path : base.path + "/") else { return nil }
    return url
  }

  func inspect(_ path: String, _ relative: String) -> [String: Any] {
    lock.lock()
    defer { lock.unlock() }
    guard let url = authorizedURL(path, relative) else {
      // No local grant means inaccessible even if an unrelated file happens to occupy the same synced path.
      return ["status": FileManager.default.fileExists(atPath: path) ? "inaccessible" : "missing"]
    }
    do {
      let values = try url.resourceValues(forKeys: [.isDirectoryKey, .isReadableKey, .contentTypeKey])
      guard values.isReadable != false else { return ["status": "inaccessible"] }
      let directory = values.isDirectory == true
      let type = values.contentType
      let readable = !directory && (type?.conforms(to: .pdf) == true || type?.conforms(to: .image) == true || type?.conforms(to: .html) == true)
      return ["status": "available", "path": url.path, "name": url.lastPathComponent,
              "kind": directory ? "folder" : "file", "url": url.absoluteString, "browserReadable": readable]
    } catch {
      let nsError = error as NSError
      let missing = nsError.domain == NSCocoaErrorDomain && [NSFileNoSuchFileError, NSFileReadNoSuchFileError].contains(nsError.code)
      return ["status": missing ? "missing" : "inaccessible"]
    }
  }

  func list(_ path: String, _ relative: String) -> [String: Any] {
    lock.lock()
    defer { lock.unlock() }
    let access = inspect(path, relative)
    guard access["status"] as? String == "available", access["kind"] as? String == "folder",
          let url = authorizedURL(path, relative) else { return ["access": access, "entries": []] }
    do {
      let urls = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey], options: [.skipsHiddenFiles])
      let entries: [[String: Any]] = urls.compactMap { child in
        let relativePath = relative.isEmpty ? child.lastPathComponent : relative + "/" + child.lastPathComponent
        guard authorizedURL(path, relativePath) != nil,
              let values = try? child.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey]) else { return nil }
        // A symlink back to an ancestor must not create an infinitely expandable tree.
        if values.isSymbolicLink == true,
           (try? child.resolvingSymlinksInPath().resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true { return nil }
        return ["path": child.path, "relativePath": relativePath, "name": child.lastPathComponent, "kind": values.isDirectory == true ? "folder" : "file"]
      }.sorted {
        let lhsFolder = $0["kind"] as? String == "folder", rhsFolder = $1["kind"] as? String == "folder"
        if lhsFolder != rhsFolder { return lhsFolder }
        return ($0["name"] as? String ?? "").localizedStandardCompare($1["name"] as? String ?? "") == .orderedAscending
      }
      return ["access": access, "entries": entries]
    } catch { return ["access": ["status": "inaccessible"], "entries": []] }
  }

  func open(_ path: String, _ relative: String) -> [String: Any] {
    lock.lock()
    defer { lock.unlock() }
    let access = inspect(path, relative)
    guard access["status"] as? String == "available", let url = authorizedURL(path, relative) else { return access }
    if access["browserReadable"] as? Bool != true, !NSWorkspace.shared.open(url) { return ["status": "inaccessible"] }
    return access
  }
}

// Shared by the actual row drag and the hidden-instance upload check. Never turn a synced path into a grant.
enum LocalFileNativeDrag {
  static func item(_ root: String, _ relative: String) -> NSDraggingItem? {
    guard LocalFileBookmarks.shared.inspect(root, relative)["status"] as? String == "available",
          let url = LocalFileBookmarks.shared.authorizedURL(root, relative) else { return nil }
    return NSDraggingItem(pasteboardWriter: url as NSURL)
  }

  static func pasteboard(_ items: [NSDraggingItem]) -> NSPasteboard? {
    let writers = items.compactMap { $0.item as? NSPasteboardWriting }
    guard !writers.isEmpty, writers.count == items.count else { return nil }
    let board = NSPasteboard.withUniqueName()
    guard board.writeObjects(writers) else { board.releaseGlobally(); return nil }
    return board
  }
}

// AppKit's drag destination API accepts this protocol. The acceptance hook supplies real native pasteboard data,
// then Chromium itself creates DOM drag/drop events and File objects in the renderer.
final class LocalFileTestDraggingInfo: NSObject, NSDraggingInfo {
  let draggingDestinationWindow: NSWindow?
  let draggingPasteboard: NSPasteboard
  let draggingLocation: NSPoint
  let draggingSource: Any?
  let draggingSequenceNumber = Int(ProcessInfo.processInfo.systemUptime * 1000)
  let draggingSourceOperationMask: NSDragOperation = .copy
  var draggedImageLocation: NSPoint { draggingLocation }
  var draggedImage: NSImage? { nil }
  var draggingFormation: NSDraggingFormation = .none
  var animatesToDestination = false
  var numberOfValidItemsForDrop: Int
  var springLoadingHighlight: NSSpringLoadingHighlight { .none }
  private let items: [NSDraggingItem]

  init(window: NSWindow?, board: NSPasteboard, point: NSPoint, source: Any?, items: [NSDraggingItem]) {
    draggingDestinationWindow = window
    draggingPasteboard = board
    draggingLocation = point
    draggingSource = source
    self.items = items
    numberOfValidItemsForDrop = items.count
  }

  func slideDraggedImage(to screenPoint: NSPoint) {}
  override func namesOfPromisedFilesDropped(atDestination dropDestination: URL) -> [String]? { nil }
  func resetSpringLoading() {}
  func enumerateDraggingItems(
    options: NSDraggingItemEnumerationOptions = [], for view: NSView?, classes classArray: [AnyClass],
    searchOptions: [NSPasteboard.ReadingOptionKey: Any] = [:],
    using block: (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
  ) {
    var stop: ObjCBool = false
    for (index, item) in items.enumerated() {
      block(item, index, &stop)
      if stop.boolValue { break }
    }
  }
}
