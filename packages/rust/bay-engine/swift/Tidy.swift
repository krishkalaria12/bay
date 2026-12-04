/// Tidy Downloads' on-device names (packages/desktop/ios/TidyNames.swift).
func registerTidyServices() {
  MacServices.on("tidyNames.available") { _, reply in reply(TidyNames.available) }
  MacServices.onAsync("tidyNames.suggest") { args in
    await TidyNames.suggest(
      filename: args["filename"] as? String ?? "", pageTitle: args["pageTitle"] as? String ?? "", pageUrl: args["pageUrl"] as? String ?? "")
  }
}
