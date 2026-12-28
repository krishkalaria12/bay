import BayCore
import BayDesign
import SwiftUI
import UniformTypeIdentifiers

/// Preferences on their way into or out of a file, each one to be kept or left.
struct PreferenceReview {
  let plan: PreferencePlan
  let importing: Bool
  let rows: [PreferenceRow]
}

/// A JSON file for a space or a selection of preferences.
struct PreferencesFile: FileDocument {
  static var readableContentTypes: [UTType] { [.json] }
  let bytes: Data

  init(bytes: Data) { self.bytes = bytes }
  init(configuration: ReadConfiguration) throws {
    guard let data = configuration.file.regularFileContents else { throw CocoaError(.fileReadCorruptFile) }
    bytes = data
  }

  func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
    FileWrapper(regularFileWithContents: bytes)
  }
}

/// What a file holds beside what is set now, each preference with a switch.
struct PreferenceReviewSheet: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var settings: SettingsModel
  let review: PreferenceReview
  let close: () -> Void
  /// The ones left out.
  @State private var left: Set<String> = []

  var body: some View {
    let title = strings.t(review.importing ? "preferences.review" : "preferences.export")
    let kept = review.rows.map(\.key).filter { !left.contains($0) }
    PanelSheet(title: title, testID: "preferences-sheet", words: strings.sheetWords(title), onClose: close) {
      if review.rows.isEmpty {
        note("preferences.unchanged")
      } else {
        RowGroup {
          ForEach(Array(review.rows.enumerated()), id: \.element.key) { index, row in
            if index > 0 { RowDivider(afterIcon: false) }
            ActionRow(
              row.label, testID: "preferences-choice-\(row.key)", detail: row.before.map { "\($0) → \(row.value)" } ?? row.value,
              toggle: !left.contains(row.key)
            ) {
              if left.remove(row.key) == nil { left.insert(row.key) }
            }
          }
        }
      }
      if review.plan.skipped() > 0 { note("preferences.skipped", ["count": "\(review.plan.skipped())"]) }
      VStack(spacing: Space.sm) {
        if !review.rows.isEmpty {
          SheetButton(strings.t(review.importing ? "preferences.apply" : "save.done")) { settings.finish(review, keys: kept) }
            .disabled(kept.isEmpty)
            .opacity(kept.isEmpty ? 0.4 : 1)
            .accessibilityIdentifier("preferences-confirm")
        }
        SheetButton(strings.t("save.cancel"), action: close).accessibilityIdentifier("preferences-cancel")
      }
      .padding(.top, Space.section)
    }
  }

  private func note(_ key: String, _ values: [String: String] = [:]) -> some View {
    BayText(strings.t(key, values), variant: .footnote, tone: .muted).padding(.horizontal, Space.lg).padding(.top, Space.sm)
  }
}

/// The files app's own screens, to choose a file of preferences and to save one.
struct PreferenceFiles: ViewModifier {
  @ObservedObject var settings: SettingsModel

  func body(content: Content) -> some View {
    content
      .fileImporter(isPresented: $settings.choosingFile, allowedContentTypes: [.json]) { settings.importPreferences(try? $0.get()) }
      .background(
        // Two of these on one view and only the last one works, before iOS 17.
        Color.clear.fileExporter(
          isPresented: Binding(get: { settings.savingFile != nil }, set: { if !$0 { settings.savingFile = nil } }),
          document: settings.savingFile, contentType: .json, defaultFilename: "Bay preferences"
        ) { result in
          if case .success = result { settings.exported(true) } else { settings.exported(false) }
        })
  }
}

/// Moving preferences: each step says in its own row how it went.
extension SettingsModel {
  /// Reads the file chosen and brings up what it would change. The store applies what is kept as one edit.
  func importPreferences(_ url: URL?) {
    guard let url else { return report("importPreferences", .failed, strings.t("preferences.invalid")) }
    report("importPreferences", .busy)
    Task {
      let bytes = await Task.detached(priority: .userInitiated) { PreferencesFile.read(url) }.value
      guard let bytes, let plan = app.store.preferencePreview(bytes: bytes) else {
        return report("importPreferences", .failed, strings.t("preferences.invalid"))
      }
      report("importPreferences", nil)
      review(plan, importing: true)
    }
  }

  func finish(_ review: PreferenceReview, keys: [String]) {
    leaveSheet { [weak self] in
      guard let self else { return }
      if !review.importing {
        self.savingFile = review.plan.exportFile(keys: keys).map(PreferencesFile.init(bytes:))
      } else if self.app.store.applyPreferences(plan: review.plan, keys: keys) {
        self.report("importPreferences", .done, self.strings.t("preferences.applied"))
        self.browser.count(.preferencesImported)
      } else {
        self.report("importPreferences", .failed, self.strings.t("preferences.stale"))
      }
    }
  }

  func exported(_ saved: Bool) {
    report("exportPreferences", saved ? .done : .failed, strings.t(saved ? "preferences.saved" : "preferences.failed"))
    if saved { browser.count(.preferencesExported) }
  }
}

extension PreferencesFile {
  /// More than any file of Bay's own holds.
  private static let limit = 64 * 1024

  nonisolated fileprivate static func read(_ url: URL) -> Data? {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    guard let file = try? FileHandle(forReadingFrom: url) else { return nil }
    defer { try? file.close() }
    var bytes = Data()
    do {
      while let part = try file.read(upToCount: limit + 1 - bytes.count), !part.isEmpty {
        bytes.append(part)
        if bytes.count > limit { return nil }
      }
      return bytes
    } catch { return nil }
  }
}
