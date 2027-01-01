import AppKit

/// What Apple Intelligence does for Bay: Tidy Downloads' names (packages/desktop/macos/TidyNames.swift), Tidy Tabs'
/// groups (TidyTabs.swift) and Ask on Page's answers (AskPage.swift).
func registerTidyServices() {
  MacServices.on(.tidyNamesAvailable) { _, reply in reply(TidyNames.available) }
  MacServices.onAsync(.tidyNamesSuggest) { args in
    await TidyNames.suggest(
      filename: args["filename"] as? String ?? "", pageTitle: args["pageTitle"] as? String ?? "", pageUrl: args["pageUrl"] as? String ?? "")
  }
  MacServices.on(.tidyTabsStatus) { _, reply in reply(TidyTabs.status()) }
  MacServices.onAsync(.tidyTabsGroup) { args in await TidyTabs.group(args["prompt"] as? String ?? "") }
  MacServices.on(.askPageStatus) { _, reply in reply(AskPage.status()) }
  MacServices.onAsync(.askPageAsk) { args in
    await AskPage.ask(
      title: args["title"] as? String ?? "", url: args["url"] as? String ?? "", text: args["text"] as? String ?? "",
      question: args["question"] as? String ?? "")
  }
}
