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
  @State private var copying = false
  @State private var choosing = false
  @State private var saving = false
  @State private var reading = false
  @State private var review: SpaceReview?
  @State private var file: SpaceFile?
  @State private var status: String?

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      RowGroup {
        ActionRow(strings.t("spaceCopy.save"), testID: "space-copy-save", disabled: reading) { copying = true }
        RowDivider()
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
    .baySheet(isPresented: $copying) {
      SpaceCopySheet(spaceID: spaceID, folderID: nil) { copying = false }
        .environmentObject(app)
        .environmentObject(strings)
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

/// The same sheet reviews both directions. Keep Undo beside the result, and
/// never pass an edited copy back for removal until its new tree is shown.
struct SpaceCopySheet: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  let spaceID: String
  let folderID: String?
  let close: () -> Void
  @State private var preview: SpaceCopyPreview?
  @State private var undo: SpaceCopyUndo?
  @State private var reviewing = false
  @State private var failed = false
  @State private var busy = true

  var body: some View {
    let title = strings.t(folderID == nil ? "spaceCopy.save" : "spaceCopy.create")
    PanelSheet(title: title, testID: "space-copy", words: strings.sheetWords(title), onClose: cancel) {
      if failed {
        BayText(strings.t("spaceCopy.error"), tone: .danger)
        ActionRow(strings.t("find.done"), testID: "space-copy-done", action: close)
      } else if let p = preview {
        VStack(alignment: .leading, spacing: Space.md) {
          BayText(p.name, variant: .headline)
          if undo != nil && !reviewing {
            BayText(strings.t("spaceCopy.created"))
            RowGroup {
              ActionRow(strings.t("toast.undo"), testID: "space-copy-undo", icon: .undo, disabled: busy, action: apply)
              RowDivider()
              ActionRow(strings.t("find.done"), testID: "space-copy-done", disabled: busy, action: close)
            }
          } else {
            BayText(strings.t(reviewing ? "spaceCopy.edited" : folderID == nil ? "spaceCopy.reverse" : "spaceCopy.forward"),
                    tone: reviewing ? .danger : .default)
            BayText(strings.t("spaceCopy.summary", [
              "pins": String(p.pins), "folders": String(p.folders), "skipped": String(p.skipped)
            ]), variant: .subhead, tone: .muted)
            LazyVStack(alignment: .leading, spacing: Space.sm) {
              ForEach(p.rows.indices, id: \.self) { index in
                let row = p.rows[index]
                HStack(alignment: .top, spacing: Space.sm) {
                  BayIconView(row.url == nil ? .folder : .link, size: IconSize.inline)
                  VStack(alignment: .leading) {
                    if !row.title.isEmpty { BayText(row.title) }
                    if let url = row.url { BayText(url, variant: .footnote, tone: .muted) }
                  }
                }
                .padding(.leading, Space.md * CGFloat(row.depth))
              }
            }
            RowGroup {
              ActionRow(reviewing ? strings.t("spaceCopy.remove") : title, testID: "space-copy-confirm",
                        destructive: reviewing, disabled: busy, action: apply)
              RowDivider()
              ActionRow(strings.t("tabs.cancel"), testID: "space-copy-cancel", disabled: busy, action: cancel)
            }
          }
        }
      } else {
        ProgressView()
      }
    }
    .task {
      let store = app.store
      let space = spaceID
      let folder = folderID
      preview = await Task.detached { store.previewSpaceCopy(spaceId: space, folderId: folder) }.value
      busy = false
      if preview == nil { fail() }
    }
  }

  private func record(_ outcome: String) {
    if !app.showingPrivate { app.telemetry.featureOutcome("space_copy_result", outcome) }
  }

  private func cancel() {
    guard !busy else { return }
    if !failed && undo == nil { record("skipped") }
    close()
  }

  private func fail() {
    failed = true
    record("failed")
  }

  private func apply() {
    guard !busy, let preview, !app.showingPrivate else { return }
    busy = true
    let store = app.store
    let now = AppModel.now()
    Task {
      defer { busy = false }
      if let undo {
        if await Task.detached(operation: { store.undoSpaceCopy(undo: undo, now: now) }).value {
          record("undone")
          close()
        } else if let updated = await Task.detached(operation: { store.reviewSpaceCopyUndo(undo: undo) }).value {
          self.undo = updated
          self.preview = updated.preview()
          reviewing = true
        } else {
          fail()
        }
      } else if let created = await Task.detached(operation: { store.commitSpaceCopy(preview: preview, now: now) }).value {
        undo = created
        record("created")
      } else {
        fail()
      }
    }
  }
}
