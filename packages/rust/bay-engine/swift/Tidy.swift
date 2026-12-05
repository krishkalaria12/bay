import AppKit

/// What Apple Intelligence does for Bay: Tidy Downloads' names (packages/desktop/ios/TidyNames.swift), Tidy Tabs'
/// groups (TidyTabs.swift) and Ask on Page's answers (AskPage.swift).
func registerTidyServices() {
  MacServices.on("tidyNames.available") { _, reply in reply(TidyNames.available) }
  MacServices.onAsync("tidyNames.suggest") { args in
    await TidyNames.suggest(
      filename: args["filename"] as? String ?? "", pageTitle: args["pageTitle"] as? String ?? "", pageUrl: args["pageUrl"] as? String ?? "")
  }
  MacServices.on("tidyTabs.status") { _, reply in reply(TidyTabs.status()) }
  MacServices.onAsync("tidyTabs.group") { args in await TidyTabs.group(args["prompt"] as? String ?? "") }
  MacServices.on("tidyTabs.reduceMotion") { _, reply in reply(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) }
  MacServices.on("askPage.status") { _, reply in reply(AskPage.status()) }
  MacServices.onAsync("askPage.ask") { args in
    await AskPage.ask(
      title: args["title"] as? String ?? "", url: args["url"] as? String ?? "", text: args["text"] as? String ?? "",
      question: args["question"] as? String ?? "")
  }
}
