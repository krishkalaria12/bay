import Foundation
@_weakLinked import FoundationModels

/// Tidy Tabs on the Mac's own Apple Intelligence model: free, and nothing leaves the Mac. It reads a list of tab titles
/// and proposes named groups; packages/core/src/tidyTabs.ts writes that list and checks the answer. Where the model
/// can't run the app groups by site instead.
enum TidyTabs {
  static func group(_ prompt: String) async -> [[String: Any]]? {
    guard status() == "available", #available(macOS 26.0, *) else { return nil }
    do {
      let session = LanguageModelSession(instructions: instructions)
      let answer = try await session.respond(to: prompt, generating: TidyTabsAnswer.self, options: GenerationOptions(sampling: .greedy))
      return answer.content.groups.map { ["name": $0.name, "tabs": $0.tabs] }
    } catch {
      // The model can refuse, be busy or find the list too long; the app falls back on grouping by site.
      return nil
    }
  }

  /// Where Apple Intelligence stands on this Mac. BAY_TIDY_MODEL_STATUS stands in another answer in a test copy.
  static func status() -> String {
    if let forced = ProcessInfo.processInfo.environment["BAY_TIDY_MODEL_STATUS"] { return forced }
    guard #available(macOS 26.0, *) else { return "needsNewerMacOS" }
    switch SystemLanguageModel.default.availability {
    case .available: return "available"
    case .unavailable(.appleIntelligenceNotEnabled): return "off"
    case .unavailable(.modelNotReady): return "preparing"
    case .unavailable(.deviceNotEligible): return "ineligible"
    case .unavailable: return "unavailable"
    }
  }

  // The worked example matters: without it this model made a group per tab, or filed everything left over in the last.
  private static let instructions = """
    You sort a person's open browser tabs into groups, like tidying loose papers into labelled folders.
    Read each tab's title and put tabs about the same subject, task or project together, even when they come from different websites.
    Make two to six groups. Every group holds at least two tabs. A tab that is alone on its subject belongs in no group: leave its id out.
    Never put a tab in a group because there was nowhere else for it.
    Name each group with its subject in one to three words, never a website's name.

    Example tabs:
    0: Hotels in Rome (booking.com)
    1: Sprint board (trello.com)
    2: Rome in 3 days (lonelyplanet.com)
    3: Fix login bug · Pull Request #12 (github.com)
    4: Weather (weather.com)
    5: Login crash report (sentry.io)
    Example answer: "Trip to Rome" has 0 and 2; "Login Bug" has 3 and 5. Tabs 1 and 4 are in no group.
    """
}

@available(macOS 26.0, *)
@Generable
struct TidyTabsAnswer {
  @Guide(description: "The groups, each with a name and the ids of its tabs")
  var groups: [TidyTabsGroup]
}

@available(macOS 26.0, *)
@Generable
struct TidyTabsGroup {
  @Guide(description: "What the tabs have in common, like a folder name: 'Planets', 'Trip to Lisbon', 'Bay Pull Requests'")
  var name: String
  @Guide(description: "Ids of every tab that belongs in this group")
  var tabs: [Int]
}
