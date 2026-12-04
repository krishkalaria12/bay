import Foundation
@_weakLinked import FoundationModels

/// Tidy Downloads' on-device half: Apple Intelligence proposes a short, readable name for a finished download.
///
/// The app's local cleaner (packages/core/src/tidyDownloads.ts) always runs first and gives an instant answer. On
/// Macs where the system model is available this refines that answer with the page's title and address. Neither
/// half sends anything off the Mac, and every rename can be undone.
enum TidyNames {
  /// Whether this macOS has the model at all: `suggest` answers nil while Apple Intelligence is off or still downloading.
  static var available: Bool {
    if #available(macOS 26.0, *) { return true }
    return false
  }

  static func suggest(filename: String, pageTitle: String, pageUrl: String) async -> String? {
    guard #available(macOS 26.0, *) else { return nil }
    guard SystemLanguageModel.default.availability == .available else { return nil }
    let session = LanguageModelSession(instructions: instructions)
    let site = URL(string: pageUrl)?.host ?? ""
    do {
      let response = try await session.respond(
        to: "Rename: \(filename), \(pageTitle), \(site)", options: GenerationOptions(temperature: 0.3, maximumResponseTokens: 32))
      guard let name = clean(response.content) else { return nil }
      return borrowsExample(name, from: [filename, pageTitle, site]) ? nil : name
    } catch {
      // The model can refuse or be unready; the local cleaner's answer stands.
      return nil
    }
  }

  // The examples are what make it good: told only the rules, this model answered "Invoice", and "Cra" for Cra-0.1.30.dmg.
  private static let instructions = """
    You rename files as they finish downloading, so they are helpful, concise and readable: two to five words in title case.
    For a name that says nothing (image.png, download.pdf, IDs), use what the page's title says.
    Keep names that already say what the file is mostly as they are, and keep a version number. Add who a file is from when the page says so.
    A page's title may be about something else, like an inbox: use it only when it says what the file is.
    Remove machine-made cruft such as IDs, (1), copy, final, master, stock-photo prefixes and seconds in times; write dates short and human ("Aug 14"); fix casing and spacing.
    Answer with the new name only: no file extension, no quotes, no slash or colon, no sentence.

    Examples, as file, page title, site → new name:
    Bay-0.1.30.dmg, Bay · A fast browser, bay.app → Bay 0.1.30
    invoice_884213_2026-10-02.pdf, Your invoice from Acme Hosting - Gmail, mail.google.com → Acme Hosting Invoice Oct 2
    IMG_20260912_141533.jpg, Photos from the beach trip - Google Drive, drive.google.com → Beach Trip Sep 12
    image.png, Logo feedback - Slack, app.slack.com → Logo Feedback
    spoon-knife-main.zip, octocat/Spoon-Knife: a demo repository, github.com → Spoon Knife
    budget_final_2.xlsx, Inbox (3) - Gmail, mail.google.com → Budget
    annual-report-final(1).pdf, Annual report 2025 | Nordic Rail, nordicrail.com → Nordic Rail Annual Report 2025

    The names in these examples are made up: never put one in an answer unless the file, title or site says it.
    """

  /// Who and what the examples above are about. The model sometimes copies one into an unrelated answer
  /// (Annual_Report_2026_FINAL.pdf became "Nordic Rail Annual Report 2026"), so an answer naming one the download
  /// doesn't mention is dropped and the local cleaner's name stands.
  private static let exampleNames = [
    "acme hosting", "acme", "nordic rail", "beach trip", "logo feedback", "spoon knife", "octocat",
  ]

  /// Whether `name` uses one of the examples' names that none of `sources` (file, page title, site) contains.
  static func borrowsExample(_ name: String, from sources: [String]) -> Bool {
    let words = squash(name, separator: " ")
    let given = squash(sources.joined(separator: " "), separator: "")
    return exampleNames.contains { example in
      " \(words) ".contains(" \(example) ") && !given.contains(example.replacingOccurrences(of: " ", with: ""))
    }
  }

  /// Lowercased letters and digits, with each run of anything else turned into `separator`.
  private static func squash(_ text: String, separator: String) -> String {
    text.lowercased()
      .components(separatedBy: CharacterSet.alphanumerics.inverted)
      .filter { !$0.isEmpty }
      .joined(separator: separator)
  }

  private static func clean(_ answer: String) -> String? {
    let line = answer.split(whereSeparator: { $0.isNewline }).first.map(String.init) ?? answer
    var text = line.trimmingCharacters(in: .whitespacesAndNewlines)
    text = text.trimmingCharacters(in: CharacterSet(charactersIn: "\"'“”‘’"))
    text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    if text.isEmpty { return nil }
    text = text.replacingOccurrences(of: "/", with: " ").replacingOccurrences(of: ":", with: " ")
    text = text.replacingOccurrences(of: "\n", with: " ")
    text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty, text.count <= 100 else { return nil }
    return text
  }
}
