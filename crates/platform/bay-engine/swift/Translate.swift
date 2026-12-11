import Foundation

/// Apple's on-device translation for pages (packages/desktop/macos/PageTranslation.swift). What can fail answers
/// `{"error": …}`, else `{"value": …}`.
func registerTranslateServices() {
  MacServices.on("translate.available") { _, reply in reply(PageTranslation.available) }
  MacServices.on("translate.userLanguages") { _, reply in reply(Locale.preferredLanguages) }
  MacServices.on("translate.languageName") { args, reply in
    reply(PageTranslation.languageName(args["language"] as? String ?? ""))
  }
  MacServices.onAsync("translate.detect") { args in PageTranslation.detect(args["text"] as? String ?? "") }
  MacServices.onAsync("translate.status") { args in
    await PageTranslation.status(source: args["source"] as? String ?? "", target: args["target"] as? String ?? "")
  }
  MacServices.onAsync("translate.supportedLanguages") { _ in await PageTranslation.supportedLanguages() }
  MacServices.onAsync("translate.prepare") { args in
    await answer { try await PageTranslation.prepare(source: args["source"] as? String ?? "", target: args["target"] as? String ?? "") }
  }
  MacServices.onAsync("translate.blocks") { args in
    let blocks = await PageTranslation.translateBlocks(
      source: args["source"] as? String ?? "", target: args["target"] as? String ?? "", blocks: args["blocks"] as? [[String]] ?? [])
    return blocks.map { $0 as Any? ?? NSNull() }
  }
  MacServices.onAsync("translate.texts") { args in
    await answer {
      try await PageTranslation.translate(
        source: args["source"] as? String ?? "", target: args["target"] as? String ?? "", texts: args["texts"] as? [String] ?? [])
    }
  }
}

private func answer(_ work: () async throws -> Any) async -> Any? {
  do {
    let value = try await work()
    return ["value": value is Void ? NSNull() : value]
  } catch {
    return ["error": error.localizedDescription]
  }
}
