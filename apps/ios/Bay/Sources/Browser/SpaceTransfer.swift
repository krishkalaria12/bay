import BayCore
import BayDesign
import SwiftUI
import UniformTypeIdentifiers

private struct SpaceFile: FileDocument {
  static let readableContentTypes: [UTType] = [.json]
  let bytes: Data

  init(_ document: String) { bytes = Data(document.utf8) }
  init(configuration: ReadConfiguration) throws {
    guard let data = configuration.file.regularFileContents else { throw CocoaError(.fileReadCorruptFile) }
    bytes = data
  }

  func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
    FileWrapper(regularFileWithContents: bytes)
  }
}

private struct SpaceReview: Identifiable {
  let id = UUID()
  let preview: SpacePreview
  let exporting: Bool
}

/// The picker supplies the bytes once. Neither preview nor confirmation loads any pages.
struct SpaceTransfer: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  let spaceID: String
  @State private var choosing = false
  @State private var saving = false
  @State private var reading = false
  @State private var review: SpaceReview?
  @State private var file: SpaceFile?
  @State private var status: String?

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      RowGroup {
        ActionRow(strings.t("spaceTransfer.export"), testID: "space-export", disabled: reading) {
          show(app.store.previewSpaceExport(spaceId: spaceID), exporting: true)
        }
        RowDivider()
        ActionRow(strings.t("spaceTransfer.import"), testID: "space-import", disabled: reading) {
          status = nil
          choosing = true
        }
      }
      if reading { ProgressView() }
      if let status { BayText(strings.t(status), variant: .footnote) }
    }
    .fileImporter(isPresented: $choosing, allowedContentTypes: [.json]) { result in
      guard case .success(let url) = result else { return }
      reading = true
      Task {
        let document = await Task.detached(priority: .userInitiated) { Self.read(url) }.value
        reading = false
        show(document.flatMap { app.store.previewSpaceImport(document: $0) }, exporting: false)
      }
    }
    .baySheet(isPresented: Binding(get: { review != nil }, set: { if !$0 { review = nil } }), onClosed: { if file != nil { saving = true } }) {
      if let review { confirmation(review) }
    }
    .fileExporter(isPresented: $saving, document: file, contentType: .json, defaultFilename: "Bay Space") { result in
      file = nil
      switch result {
      case .success: app.telemetry.browserAction(action: .spaceExport, nowMs: AppModel.now())
      case .failure: status = "spaceTransfer.error"
      }
    }
    .onChange(of: saving) { if !$0 { file = nil } }
  }

  private func show(_ preview: SpacePreview?, exporting: Bool) {
    status = nil
    guard let preview else { status = "spaceTransfer.error"; return }
    review = SpaceReview(preview: preview, exporting: exporting)
  }

  nonisolated private static func read(_ url: URL) -> String? {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
    defer { try? handle.close() }
    let limit = 2 * 1024 * 1024
    guard let data = try? handle.read(upToCount: limit + 1), data.count <= limit else { return nil }
    return String(data: data, encoding: .utf8)
  }

  private func confirmation(_ item: SpaceReview) -> some View {
    let p = item.preview
    let summary = strings.t("spaceTransfer.summary", [
      "tabs": String(p.tabs), "pins": String(p.pins), "folders": String(p.folders),
      "groups": String(p.groups), "layouts": String(p.layouts), "skipped": String(p.skipped),
      "flattened": String(p.flattened)
    ])
    return PanelSheet(title: p.name, testID: "space-transfer", words: strings.sheetWords(p.name), onClose: { review = nil }) {
      VStack(spacing: Space.md) {
        LazyVStack(alignment: .leading, spacing: Space.md) {
          BayText(summary, variant: .subhead, tone: .muted)
          BayText(strings.t(item.exporting ? "spaceTransfer.share" : "spaceTransfer.copy"))
          if !p.review.isEmpty {
            BayText(strings.t("spaceTransfer.review"), variant: .headline, tone: .danger)
            ForEach(p.review.indices, id: \.self) { BayText(p.review[$0], variant: .footnote) }
          }
          if !p.addresses.isEmpty {
            BayText(strings.t("spaceTransfer.other"), variant: .headline)
            ForEach(p.addresses.indices, id: \.self) { BayText(p.addresses[$0], variant: .footnote) }
          }
        }
        RowGroup {
          ActionRow(strings.t(item.exporting ? "save.done" : "spaceTransfer.add"), testID: "space-transfer-confirm") {
            if item.exporting {
              file = SpaceFile(p.document)
            } else if app.store.importSpace(document: p.document, expectedName: p.name, now: AppModel.now()) {
              status = "spaceTransfer.done"
              app.telemetry.browserAction(action: .spaceImport, nowMs: AppModel.now())
            } else {
              status = "spaceTransfer.error"
            }
            review = nil
          }
          RowDivider()
          ActionRow(strings.t("tabs.cancel"), testID: "space-transfer-cancel") { review = nil }
        }
      }
    }
  }
}
