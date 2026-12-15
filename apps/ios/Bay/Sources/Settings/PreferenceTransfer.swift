import BayCore
import BayDesign
import SwiftUI
import UniformTypeIdentifiers

private struct PreferencesFile: FileDocument {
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

/// The file picker only builds a preview. The store applies the selected rows as one edit.
struct PreferenceTransfer: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @State private var choosing = false
  @State private var saving = false
  @State private var reading = false
  @State private var document: PreferencesFile?
  @State private var plan: PreferencePlan?
  @State private var importing = false
  @State private var rows: [PreferenceRow] = []
  @State private var selected: Set<String> = []
  @State private var status: String?

  var body: some View {
    VStack(spacing: Space.md) {
      if let plan {
        RowGroup(strings.t(importing ? "preferences.review" : "preferences.export")) {
          ForEach(rows, id: \.key) { row in
            ActionRow(
              row.label, testID: "preferences-choice-\(row.key)",
              detail: row.before.map { "\($0) → \(row.value)" } ?? row.value,
              toggle: selected.contains(row.key)
            ) {
              if !selected.insert(row.key).inserted { selected.remove(row.key) }
            }
          }
        }
        if rows.isEmpty { BayText(strings.t("preferences.unchanged"), tone: .muted) }
        if plan.skipped() > 0 {
          BayText(strings.t("preferences.skipped", ["count": String(plan.skipped())]), variant: .footnote, tone: .muted)
        }
        HStack {
          PillButton(strings.t("save.cancel")) { self.plan = nil }
            .accessibilityIdentifier("preferences-cancel")
          if !rows.isEmpty {
            PillButton(strings.t(importing ? "preferences.apply" : "save.done")) { finish(plan) }
              .disabled(selected.isEmpty)
              .accessibilityIdentifier("preferences-confirm")
          }
        }
      } else {
        RowGroup {
          ActionRow(strings.t("preferences.import"), testID: "preferences-import", disabled: reading) {
            status = nil
            choosing = true
          }
          RowDivider(afterIcon: false)
          ActionRow(strings.t("preferences.export"), testID: "preferences-export", disabled: reading) {
            review(app.store.preferenceExport(), importing: false)
          }
        }
        if reading { ProgressView() }
      }
      if let status {
        BayText(strings.t(status), variant: .footnote, tone: .muted)
          .accessibilityIdentifier("preferences-status")
      }
    }
    .fileImporter(isPresented: $choosing, allowedContentTypes: [.json]) { result in
      guard case .success(let url) = result else {
        status = "preferences.invalid"
        return
      }
      reading = true
      Task {
        let bytes = await Task.detached(priority: .userInitiated) { Self.read(url) }.value
        reading = false
        guard let bytes, let preview = app.store.preferencePreview(bytes: bytes) else {
          status = "preferences.invalid"
          return
        }
        review(preview, importing: true)
      }
    }
    .fileExporter(isPresented: $saving, document: document, contentType: .json, defaultFilename: "Bay preferences") { result in
      document = nil
      if case .success = result {
        plan = nil
        status = "preferences.saved"
        record(.preferencesExported)
      } else {
        status = "preferences.failed"
      }
    }
  }

  private func review(_ preview: PreferencePlan, importing: Bool) {
    self.importing = importing
    status = nil
    rows = preview.rows(locale: strings.locale)
    selected = Set(rows.map(\.key))
    plan = preview
  }

  private func finish(_ preview: PreferencePlan) {
    if importing {
      let applied = app.store.applyPreferences(plan: preview, keys: Array(selected))
      plan = nil
      status = applied ? "preferences.applied" : "preferences.stale"
      if applied { record(.preferencesImported) }
    } else if let bytes = preview.exportFile(keys: Array(selected)) {
      document = PreferencesFile(bytes: bytes)
      saving = true
    }
  }

  private func record(_ action: BrowserAction) {
    if app.tabs.first(where: { $0.id == app.activeTabId })?.private == false {
      app.telemetry.browserAction(action: action, nowMs: AppModel.now())
    }
  }

  nonisolated private static func read(_ url: URL) -> Data? {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    guard let file = try? FileHandle(forReadingFrom: url) else { return nil }
    defer { try? file.close() }
    let limit = 64 * 1024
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
