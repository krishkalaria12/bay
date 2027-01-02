import Foundation

/// The page scripts Bay runs in pages: one copy of each, shared with Android (packages/mobile-pagescripts, D13),
/// bundled as `pagescripts.json`. A script that takes arguments reads them from `args`.
public enum PageScript: String, CaseIterable, Sendable {
  case clearSiteData = "clear-site-data"
  case closeReader = "close-reader"
  case comparisonLinks = "comparison-links"
  case favicon
  case findClear = "find-clear"
  case forceDark = "force-dark"
  case hideElements = "hide-elements"
  case imageBackdrop = "image-backdrop"
  case inspect
  case keepPreview = "keep-preview"
  case linkActivation = "link-activation"
  case markdown
  case markdownDocument = "markdown-document"
  case openReader = "open-reader"
  case pageColor = "page-color"
  case pageOutline = "page-outline"
  case pageFont = "page-font"
  case pageTweaks = "page-tweaks"
  case pauseMedia = "pause-media"
  case pickParent = "pick-parent"
  case pipMedia = "pip-media"
  case readerHighlights = "reader-highlights"
  case seekMedia = "seek-media"
  case startPicker = "start-picker"
  case stopPicker = "stop-picker"
  case toggleMedia = "toggle-media"
  case updateReader = "update-reader"
  case watchActivity = "watch-activity"
  case watchImages = "watch-images"
  case discoverSite = "discover-site"
  case watchReading = "watch-reading"
  case watchSelection = "watch-selection"
  case watchMedia = "watch-media"

  fileprivate static let sources: [String: String] = {
    guard let url = Bundle(for: EngineView.self).url(forResource: "pagescripts", withExtension: "json"),
          let data = try? Data(contentsOf: url),
          let table = try? JSONDecoder().decode([String: String].self, from: data)
    else { return [:] }
    return table
  }()

  /// The script's text, with `args` declared ahead of it as JSON when it takes arguments.
  func source(args: [String: Any]? = nil) throws -> String {
    try scriptSource(rawValue, args)
  }
}

private enum ScriptError: Error { case missing(String), invalidArguments }

private enum SharedScript: String {
  case readability
}

private func preambles(for key: String) -> [SharedScript] {
  switch key {
  case PageScript.openReader.rawValue, PageScript.markdown.rawValue: return [.readability]
  default: return []
  }
}

private func scriptSource(_ key: String, _ args: [String: Any]?) throws -> String {
  guard let body = PageScript.sources[key], !body.isEmpty else { throw ScriptError.missing(key) }
  let shared = try preambles(for: key).map { script -> String in
    guard let text = PageScript.sources[script.rawValue], !text.isEmpty else { throw ScriptError.missing(script.rawValue) }
    return text
  }
  let combined = shared.isEmpty ? body : (shared + [body]).joined(separator: "\n")
  guard let args else { return combined }
  guard JSONSerialization.isValidJSONObject(args) else { throw ScriptError.invalidArguments }
  let data = try JSONSerialization.data(withJSONObject: args)
  return "const args = \(String(decoding: data, as: UTF8.self));\n\(combined)"
}

private enum TypedScript: String {
  case find
  case findStep = "find-step"
  case editElements = "edit-elements"
  case translatePage = "translate-page"
}

public enum FindDirection: Sendable { case previous, next }

public enum TranslationRequest: Sendable {
  case probe(id: String, url: String, hintOnly: Bool)
  case batch(id: String, sequence: Int, values: [String])
  case restore(id: String)
}

public enum ElementEdit: Equatable, Sendable {
  public enum Axis: String, CaseIterable, Sendable { case x, y, width, height }
  public enum Direction: Int, Sendable { case decrease = -1, increase = 1 }
  case preview(String), step(Axis, Direction)
  case clear, begin, save, hide
}

extension EngineView {
  /// Runs one of Bay's page scripts and answers with its result as JSON text (see `evaluate`).
  public func runScript(_ script: PageScript, args: [String: Any]? = nil) async throws -> String {
    try await evaluate(script.source(args: args))
  }
}

public enum ElementEditResult: Equatable, Sendable {
  case accepted, rejected, rule(String)

  public var ruleJSON: String? {
    if case let .rule(json) = self { return json }
    return nil
  }
}

extension EngineView {
  private func runTyped(_ script: TypedScript, _ args: [String: Any]) async throws -> String {
    try await evaluate(scriptSource(script.rawValue, args))
  }

  public func findMatches(query: String, matchCase: Bool, wholeWords: Bool) async throws -> String {
    try await runTyped(.find, ["query": query, "matchCase": matchCase, "wholeWords": wholeWords])
  }

  public func stepMatch(_ direction: FindDirection) async throws -> String {
    try await runTyped(.findStep, ["step": direction == .next ? 1 : -1])
  }

  public func translate(_ request: TranslationRequest) async throws -> String {
    switch request {
    case let .probe(id, url, hintOnly):
      try await runTyped(.translatePage, ["op": "probe", "id": id, "url": url, "hintOnly": hintOnly])
    case let .batch(id, sequence, values):
      try await runTyped(.translatePage, ["op": "batch", "id": id, "sequence": sequence, "values": values])
    case let .restore(id):
      try await runTyped(.translatePage, ["op": "restore", "id": id])
    }
  }

  public func editElement(_ edit: ElementEdit, selector: String, labels: [String]) async throws -> ElementEditResult {
    var args: [String: Any] = ["selector": selector, "labels": labels]
    switch edit {
    case let .preview(rule): args["op"] = "preview"; args["rule"] = rule
    case let .step(axis, direction): args["op"] = axis.rawValue; args["delta"] = direction.rawValue
    case .clear: args["op"] = "clear"
    case .begin: args["op"] = "begin"
    case .save: args["op"] = "save"
    case .hide: args["op"] = "hide"
    }
    let result = try await runTyped(.editElements, args)
    switch edit {
    case .hide, .save: return result.hasPrefix("{") ? .rule(result) : .rejected
    default: return result == "true" ? .accepted : .rejected
    }
  }
}
