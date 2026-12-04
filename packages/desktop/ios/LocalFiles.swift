import AppKit
import ExpoModulesCore

public class LocalFilesModule: Module {
  public func definition() -> ModuleDefinition {
    Name("BayLocalFiles")
    AsyncFunction("inspect") { (root: String, relative: String) -> [String: Any] in LocalFileBookmarks.shared.inspect(root, relative) }.runOnQueue(localFileQueue)
    AsyncFunction("list") { (root: String, relative: String) -> [String: Any] in LocalFileBookmarks.shared.list(root, relative) }.runOnQueue(localFileQueue)
    AsyncFunction("open") { (root: String, relative: String) -> [String: Any] in LocalFileBookmarks.shared.open(root, relative) }.runOnQueue(.main)
    // Hidden-instance acceptance only. These deliver NSURL pasteboards through the mounted native destinations.
    AsyncFunction("devDrop") { (windowId: String, paths: [String]) -> [String: Any] in
      LocalFileAcceptance.drop(windowId, paths)
    }.runOnQueue(.main)
    AsyncFunction("devUpload") { (windowId: String, root: String, relative: String, x: Double, y: Double, promise: Promise) in
      LocalFileAcceptance.upload(windowId, root, relative, NSPoint(x: x, y: y)) { promise.resolve($0) }
    }.runOnQueue(.main)
    AsyncFunction("reconnect") { (root: String, kind: String?, promise: Promise) in
      let panel = NSOpenPanel()
      panel.canChooseFiles = kind != "folder"
      panel.canChooseDirectories = kind != "file"
      panel.allowsMultipleSelection = false
      panel.message = "Choose the file or folder to make available on this Mac."
      panel.prompt = "Allow Access"
      panel.directoryURL = URL(fileURLWithPath: root).deletingLastPathComponent()
      panel.begin { result in
        guard result == .OK, let url = panel.url else { return promise.resolve(nil) }
        do { promise.resolve(try LocalFileBookmarks.shared.grant(url, alias: root)) }
        catch { promise.reject("ERR_LOCAL_FILE_ACCESS", error.localizedDescription) }
      }
    }.runOnQueue(.main)
    View(LocalFilesArea.self) {
      Events("onFilesDropped", "onFilesDropError", "onDropActive", "onActivate", "onContextMenu")
      Prop("dropEnabled") { (view: LocalFilesArea, enabled: Bool) in view.dropEnabled = enabled }
      Prop("rootPath") { (view: LocalFilesArea, path: String?) in view.rootPath = path }
      Prop("relativePath") { (view: LocalFilesArea, path: String?) in view.relativePath = path ?? "" }
    }
  }
}

final class LocalFilesArea: ExpoView, NSDraggingSource {
  let onFilesDropped = EventDispatcher()
  let onFilesDropError = EventDispatcher()
  let onDropActive = EventDispatcher()
  let onActivate = EventDispatcher()
  let onContextMenu = EventDispatcher()
  var dropEnabled = false {
    didSet {
      if dropEnabled { registerForDraggedTypes([.fileURL]) } else { unregisterDraggedTypes() }
    }
  }
  var rootPath: String?
  var relativePath = ""
  private var downAt: NSPoint?
  private var dragged = false

  override func hitTest(_ point: NSPoint) -> NSView? {
    let hit = super.hitTest(point)
    return rootPath != nil && hit != nil ? self : hit
  }

  private func droppedURLs(_ sender: NSDraggingInfo) -> [URL] {
    (sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]) ?? []
  }

  override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    guard dropEnabled, !droppedURLs(sender).isEmpty else { return [] }
    onDropActive(["active": true])
    return .copy
  }
  override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation { dropEnabled ? .copy : [] }
  override func draggingExited(_ sender: NSDraggingInfo?) { onDropActive(["active": false]) }
  override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { dropEnabled && !droppedURLs(sender).isEmpty }
  override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    onDropActive(["active": false])
    guard dropEnabled else { return false }
    var files: [[String: Any]] = []
    for url in droppedURLs(sender) {
      do { files.append(try LocalFileBookmarks.shared.grant(url)) }
      catch { onFilesDropError(["message": "Could not pin \(url.lastPathComponent): \(error.localizedDescription)"]) }
    }
    guard !files.isEmpty else { return false }
    onFilesDropped(["files": files])
    return true
  }

  override func mouseDown(with event: NSEvent) {
    guard rootPath != nil else { return super.mouseDown(with: event) }
    if event.modifierFlags.contains(.control) { onContextMenu([:]); return }
    downAt = event.locationInWindow
    dragged = false
  }
  override func mouseDragged(with event: NSEvent) {
    guard !dragged, let start = downAt, let rootPath,
          hypot(event.locationInWindow.x - start.x, event.locationInWindow.y - start.y) > 4,
          let item = LocalFileNativeDrag.item(rootPath, relativePath), let url = item.item as? URL else { return }
    dragged = true
    let point = convert(event.locationInWindow, from: nil)
    item.setDraggingFrame(NSRect(x: point.x - 16, y: point.y - 16, width: 32, height: 32), contents: NSWorkspace.shared.icon(forFile: url.path))
    beginDraggingSession(with: [item], event: event, source: self)
  }
  override func mouseUp(with event: NSEvent) {
    if downAt != nil, !dragged { onActivate([:]) }
    downAt = nil
  }
  override func rightMouseDown(with event: NSEvent) { onContextMenu([:]) }
  override func accessibilityPerformPress() -> Bool { onActivate([:]); return true }
  func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation { .copy }
  func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) { downAt = nil }
}

enum LocalFileAcceptance {
  private static var enabled: Bool { ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1" }

  private static func descendants(_ view: NSView) -> [NSView] {
    guard !view.isHidden, view.alphaValue > 0 else { return [] }
    return [view] + view.subviews.flatMap(descendants)
  }

  static func drop(_ windowId: String, _ paths: [String]) -> [String: Any] {
    guard enabled else { return ["error": "test instances only"] }
    guard let window = WindowManager.shared.windows[windowId], let root = window.contentView,
          let destination = descendants(root).compactMap({ $0 as? LocalFilesArea }).first(where: { $0.dropEnabled })
    else { return ["error": "no mounted Finder drop destination"] }
    guard !paths.isEmpty, paths.allSatisfy({ $0.hasPrefix("/") }) else { return ["error": "absolute file paths required"] }
    let items = paths.map { NSDraggingItem(pasteboardWriter: NSURL(fileURLWithPath: $0)) }
    guard let board = LocalFileNativeDrag.pasteboard(items) else { return ["error": "cannot write file pasteboard"] }
    defer { board.releaseGlobally() }
    let point = destination.convert(NSPoint(x: destination.bounds.midX, y: destination.bounds.midY), to: nil)
    let info = LocalFileTestDraggingInfo(window: window, board: board, point: point, source: nil, items: items)
    let entered = destination.draggingEntered(info)
    let prepared = destination.prepareForDragOperation(info)
    let performed = !entered.isEmpty && prepared && destination.performDragOperation(info)
    destination.concludeDragOperation(info)
    return ["destinationClass": String(describing: type(of: destination)), "entered": entered.rawValue,
            "prepared": prepared, "performed": performed, "types": board.types?.map(\.rawValue) ?? [], "count": items.count]
  }

  static func upload(_ windowId: String, _ root: String, _ relative: String, _ point: NSPoint, completion: @escaping ([String: Any]) -> Void) {
    guard enabled else { return completion(["error": "test instances only"]) }
    guard let window = WindowManager.shared.windows[windowId], let content = window.contentView,
          let item = LocalFileNativeDrag.item(root, relative), let board = LocalFileNativeDrag.pasteboard([item])
    else { return completion(["error": "window or authorized native file source unavailable"]) }
    let frame = content.superview ?? content
    let location = NSPoint(x: point.x, y: frame.bounds.height - point.y)
    let hit = frame.hitTest(location)
    var chain: [NSView] = []
    var cursor = hit
    while let view = cursor { chain.append(view); cursor = view.superview }
    // WebContentsViewCocoa owns Chromium's drop implementation. Prefer the hit's ancestor; only consider
    // another mounted web-contents view when it actually contains the requested window point.
    let candidates = chain + descendants(content).filter { view in
      view.bounds.contains(view.convert(location, from: nil))
    }
    guard let destination = candidates.first(where: { String(describing: type(of: $0)) == "WebContentsViewCocoa" })
      ?? candidates.first(where: { String(describing: type(of: $0)) == "RenderWidgetHostViewCocoa" })
    else { board.releaseGlobally(); return completion(["error": "no Chromium drop destination", "hitClass": hit.map { String(describing: type(of: $0)) } ?? "nil"]) }
    let source = descendants(content).compactMap { $0 as? LocalFilesArea }.first { $0.rootPath == root && $0.relativePath == relative }
    let info = LocalFileTestDraggingInfo(window: window, board: board, point: location, source: source, items: [item])
    let entered = destination.draggingEntered(info)
    var attempts = 0
    var finish: (() -> Void)?
    finish = {
      attempts += 1
      let updated = destination.draggingUpdated(info)
      // The renderer replies to dragenter/dragover asynchronously. Give its chosen operation time to return.
      if updated.isEmpty, attempts < 12 {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { finish?() }
        return
      }
      let prepared = destination.prepareForDragOperation(info)
      let performed = prepared && destination.performDragOperation(info)
      destination.concludeDragOperation(info)
      completion(["destinationClass": String(describing: type(of: destination)), "hitClass": hit.map { String(describing: type(of: $0)) } ?? "nil",
                  "sourceMounted": source != nil, "entered": entered.rawValue, "updated": updated.rawValue,
                  "prepared": prepared, "performed": performed, "types": board.types?.map(\.rawValue) ?? [], "attempts": attempts])
      board.releaseGlobally()
      finish = nil
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { finish?() }
  }
}
