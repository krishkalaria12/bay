import AppKit
import NaturalLanguage
import SwiftUI
@_weakLinked import Translation

/// Apple's on-device translation, for a page's text: the languages the Mac has, a text's own language, and texts
/// translated. macOS 26 and later; `prepare` asks the person to download the languages it needs.
enum PageTranslation {
  static var available: Bool {
    if #available(macOS 26.0, *) { return true }
    return false
  }

  static func languageName(_ identifier: String) -> String {
    Locale.current.localizedString(forIdentifier: identifier) ?? identifier
  }

  static func detect(_ text: String) -> String? {
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(text)
    guard let (language, confidence) = recognizer.languageHypotheses(withMaximum: 1).first, confidence >= 0.5 else { return nil }
    return language.rawValue
  }

  static func status(source: String, target: String) async -> String {
    guard #available(macOS 26.0, *) else { return "unsupported" }
    switch await LanguageAvailability().status(from: Locale.Language(identifier: source), to: Locale.Language(identifier: target)) {
    case .installed: return "installed"
    case .supported: return "supported"
    default: return "unsupported"
    }
  }

  static func supportedLanguages() async -> [String] {
    guard #available(macOS 26.0, *) else { return [] }
    return await LanguageAvailability().supportedLanguages.map { $0.minimalIdentifier }
  }

  static func prepare(source: String, target: String) async throws {
    guard #available(macOS 26.0, *) else { throw TranslateError.unavailable }
    try await DownloadPrompt.run(source: Locale.Language(identifier: source), target: Locale.Language(identifier: target))
    await TranslationSessionCache.shared.invalidate(source: source, target: target)
  }

  static func translateBlocks(source: String, target: String, blocks: [[String]]) async -> [[String]?] {
    guard #available(macOS 26.4, *) else { return blocks.map { _ in nil } }
    guard !blocks.isEmpty else { return [] }
    let attributedBlocks: [AttributedString] = blocks.map { pieces in
      var text = AttributedString()
      for (i, piece) in pieces.enumerated() {
        var run = AttributedString(piece)
        run.link = URL(string: "nn-piece:\(i)")
        text += run
      }
      return text
    }
    let requests = attributedBlocks.enumerated().map {
      TranslationSession.Request(sourceText: $0.element, clientIdentifier: String($0.offset))
    }
    var out: [[String]?] = blocks.map { _ in nil }
    let session = await Self.session(source: source, target: target)
    if let responses = try? await session.translations(from: requests) {
      for response in responses {
        guard let b = response.clientIdentifier.flatMap(Int.init),
              out.indices.contains(b),
              let translated = response.attributedTargetText
        else { continue }
        out[b] = Self.extractPieces(from: translated, pieces: blocks[b])
      }
      return out
    }
    // A single bad block or a stale XPC session fails the batch: refresh the cached session and
    // isolate per block so valid passages still translate.
    await TranslationSessionCache.shared.invalidate(source: source, target: target)
    let fresh = await Self.session(source: source, target: target)
    for (b, text) in attributedBlocks.enumerated() {
      guard let translated = try? await fresh.translate(text).attributedTargetText else { continue }
      out[b] = Self.extractPieces(from: translated, pieces: blocks[b])
    }
    return out
  }

  static func translate(source: String, target: String, texts: [String]) async throws -> [String] {
    guard #available(macOS 26.0, *) else { throw TranslateError.unavailable }
    guard !texts.isEmpty else { return [] }
    let session = await Self.session(source: source, target: target)
    let requests = texts.enumerated().map { TranslationSession.Request(sourceText: $0.element, clientIdentifier: String($0.offset)) }
    var out = texts
    do {
      for response in try await session.translations(from: requests) {
        if let i = response.clientIdentifier.flatMap(Int.init), out.indices.contains(i) { out[i] = response.targetText }
      }
    } catch {
      await TranslationSessionCache.shared.invalidate(source: source, target: target)
      throw error
    }
    return out
  }
}

extension PageTranslation {
  @available(macOS 26.0, *)
  static func session(source: String, target: String) async -> TranslationSession {
    await TranslationSessionCache.shared.session(source: source, target: target)
  }

  @available(macOS 26.4, *)
  private static func extractPieces(from translated: AttributedString, pieces: [String]) -> [String]? {
    guard !pieces.isEmpty else { return nil }
    var parts = Array(repeating: "", count: pieces.count)
    var order: [Int] = []
    var last = 0
    for run in translated.runs {
      let words = String(translated[run.range].characters)
      if let link = run.link, link.scheme == "nn-piece", let i = Int(link.absoluteString.dropFirst("nn-piece:".count)), parts.indices.contains(i) {
        order.append(i)
        last = i
        parts[i] += words
      } else {
        parts[last] += words
      }
    }
    guard !order.isEmpty else { return nil }
    if zip(order, order.dropFirst()).contains(where: { $0 > $1 }) {
      parts = Self.distribute(String(translated.characters), over: pieces)
    }
    return parts
  }
}

@available(macOS 26.0, *)
private actor TranslationSessionCache {
  static let shared = TranslationSessionCache()

  private struct Key: Hashable {
    let source: String
    let target: String
  }

  private static let maxEntries = 8
  private var sessions: [Key: TranslationSession] = [:]
  private var order: [Key] = []

  func session(source: String, target: String) async -> TranslationSession {
    let key = Key(source: source, target: target)
    if let cached = sessions[key] {
      return cached
    }
    let from = Locale.Language(identifier: source), to = Locale.Language(identifier: target)
    let created: TranslationSession
    if #available(macOS 26.4, *), await LanguageAvailability(preferredStrategy: .lowLatency).status(from: from, to: to) == .installed {
      created = TranslationSession(installedSource: from, target: to, preferredStrategy: .lowLatency)
    } else {
      created = TranslationSession(installedSource: from, target: to)
    }
    if let existing = sessions[key] {
      return existing
    }
    if order.count >= Self.maxEntries {
      let evicted = order.removeFirst()
      sessions.removeValue(forKey: evicted)
    }
    sessions[key] = created
    order.append(key)
    return created
  }

  func invalidate(source: String, target: String) {
    let key = Key(source: source, target: target)
    sessions.removeValue(forKey: key)
    order.removeAll { $0 == key }
  }
}

extension PageTranslation {
  static func distribute(_ text: String, over pieces: [String]) -> [String] {
    let chars = Array(text)
    let total = max(1, pieces.reduce(0) { $0 + $1.count })
    var out: [String] = []
    var start = 0
    var seen = 0
    for (i, piece) in pieces.enumerated() {
      seen += piece.count
      var end = i == pieces.count - 1 ? chars.count : min(chars.count, Int((Double(seen) / Double(total) * Double(chars.count)).rounded()))
      if end < chars.count, end > start {
        let window = 12
        nearestSpace: for distance in 0...window {
          for position in [end + distance, end - distance] {
            guard position > start, position < chars.count, chars[position] == " " else { continue }
            end = position + 1
            break nearestSpace
          }
        }
      }
      end = max(start, end)
      out.append(String(chars[start..<end]))
      start = end
    }
    return out
  }
}

enum TranslateError: LocalizedError {
  case unavailable, noWindow
  var errorDescription: String? {
    switch self {
    case .unavailable: return "needs macOS 26"
    case .noWindow: return "no window to ask in"
    }
  }
}

@available(macOS 26.0, *)
@MainActor
enum DownloadPrompt {
  static func run(source: Locale.Language, target: Locale.Language) async throws {
    guard let content = (NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first { $0.isVisible })?.contentView else {
      throw TranslateError.noWindow
    }
    try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
      weak var host: NSView?
      var finished = false
      let view = DownloadPromptView(configuration: .init(source: source, target: target)) { result in
        guard !finished else { return }
        finished = true
        host?.removeFromSuperview()
        continuation.resume(with: result)
      }
      let hosting = NSHostingView(rootView: view)
      hosting.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
      host = hosting
      content.addSubview(hosting)
    }
  }
}

@available(macOS 26.0, *)
private struct DownloadPromptView: View {
  let configuration: TranslationSession.Configuration
  let done: (Result<Void, Error>) -> Void
  var body: some View {
    Color.clear.translationTask(configuration) { session in
      do {
        try await session.prepareTranslation()
        done(.success(()))
      } catch {
        done(.failure(error))
      }
    }
  }
}
