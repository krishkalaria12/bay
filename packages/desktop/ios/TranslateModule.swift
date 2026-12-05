import ExpoModulesCore

/// `PageTranslation` for the React Native app.
public class TranslateModule: Module {
  public func definition() -> ModuleDefinition {
    Name("BayTranslate")

    Constant("available") { () -> Bool in PageTranslation.available }

    Function("userLanguages") { () -> [String] in Locale.preferredLanguages }

    Function("languageName") { (identifier: String) -> String in PageTranslation.languageName(identifier) }

    AsyncFunction("detect") { (text: String) -> String? in PageTranslation.detect(text) }

    AsyncFunction("status") { (source: String, target: String) async -> String in
      await PageTranslation.status(source: source, target: target)
    }

    AsyncFunction("supportedLanguages") { () async -> [String] in await PageTranslation.supportedLanguages() }

    AsyncFunction("prepare") { (source: String, target: String) async throws in
      try await PageTranslation.prepare(source: source, target: target)
    }

    AsyncFunction("translateBlocks") { (source: String, target: String, blocks: [[String]]) async -> [[String]?] in
      await PageTranslation.translateBlocks(source: source, target: target, blocks: blocks)
    }

    AsyncFunction("translate") { (source: String, target: String, texts: [String]) async throws -> [String] in
      try await PageTranslation.translate(source: source, target: target, texts: texts)
    }
  }
}
