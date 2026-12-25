import BayCore
import BayDesign
import BayEngine
import NaturalLanguage
import SwiftUI
import Translation

/// One document owns its undo state. The native side keeps only the current provider batch.
@MainActor
final class PageTranslation: ObservableObject {
  enum Status { case checking, installed, download, unavailable, failed, running }
  let id = UUID().uuidString
  let tab: String
  let url: String
  private let view: EngineView
  @Published var source = ""
  @Published var target: String
  @Published var languages = locales().map { String($0.id.prefix(2)) }
  @Published var status = Status.checking
  @Published var wake = 0
  private var reported = false

  init(view: EngineView, tab: String, url: String, target: String) {
    self.view = view
    self.tab = tab
    self.url = url
    self.target = String(target.prefix(2))
  }

  var fallback: String? { translationFallback(url: url, target: target, privately: view.isPrivate) }

  func restore() {
    Task { _ = try? await view.runScript(.translatePage, args: ["op": "restore", "id": id]) }
  }

  @available(iOS 18, *)
  private nonisolated static func supportedLanguages() async -> [String] {
    await LanguageAvailability().supportedLanguages.compactMap { $0.languageCode?.identifier }
  }

  func check() async {
    struct Probe: Decodable { let language: String; let sample: String }
    status = .checking
    guard #available(iOS 18, *) else { status = .unavailable; return }
    guard let json = try? await view.runScript(.translatePage, args: ["op": "probe", "id": id]),
          let probe = try? JSONDecoder().decode(Probe.self, from: Data(json.utf8)), !Task.isCancelled
    else { status = .failed; return }
    if source.isEmpty {
      let detected = NLLanguageRecognizer.dominantLanguage(for: probe.sample)?.rawValue ?? ""
      let language = probe.language.isEmpty ? detected : probe.language
      source = String(language.prefix(while: { $0 != "-" && $0 != "_" })).lowercased()
      let supported = await Self.supportedLanguages()
      guard !Task.isCancelled else { return }
      languages = Set(languages + supported).sorted()
    }
    guard !source.isEmpty, source != target else { status = .unavailable; return }
    let availability = await LanguageAvailability().status(from: .init(identifier: source), to: .init(identifier: target))
    guard !Task.isCancelled else { return }
    switch availability {
    case .installed: status = .installed
    case .supported: status = .download
    default: status = .unavailable
    }
  }

  struct Batch: Decodable {
    let sequence: Int
    let texts: [String]
    let applied: Int
  }

  func next(_ sequence: Int, _ values: [String]) async throws -> Batch {
    try Task.checkCancellation()
    let args: [String: Any] = ["op": "batch", "id": id, "sequence": sequence, "values": values]
    let json = try await view.runScript(.translatePage, args: args)
    return try JSONDecoder().decode(Batch.self, from: Data(json.utf8))
  }

  func applied(_ browser: BrowserModel) {
    guard !reported else { return }
    reported = true
    if !view.isPrivate { browser.app.telemetry.browserAction(action: .translationApplied, nowMs: AppModel.now()) }
  }
}

/// Keep the system's translation task on the browser, so closing the options sheet doesn't end it.
@available(iOS 18, *)
struct TranslationWorker: View {
  let browser: BrowserModel
  @ObservedObject var page: PageTranslation

  var body: some View {
    if page.status == .running {
      Color.clear.frame(width: 0, height: 0)
        .translationTask(source: .init(identifier: page.source), target: .init(identifier: page.target),
                         action: Self.translate(page, browser))
        .id(page.wake)
    }
  }
  // Keep TranslationSession and its non-Sendable request and response types on the
  // provider executor. Only text batches and UI updates cross to the main actor.
  private nonisolated static func translate(_ page: PageTranslation, _ browser: BrowserModel) -> (TranslationSession) async -> Void {
    { session in
      do {
        try await session.prepareTranslation()
        var batch = try await page.next(0, [])
        while !batch.texts.isEmpty {
          let requests = batch.texts.map { TranslationSession.Request(sourceText: $0) }
          let responses = try await session.translations(from: requests)
          guard responses.count == requests.count else { throw TranslationError.internalError }
          let values = responses.map(\.targetText)
          batch = try await page.next(batch.sequence, values)
          if batch.applied > 0 { await page.applied(browser) }
        }
      } catch {
        await MainActor.run {
          guard !Task.isCancelled, browser.translations[page.tab] === page else { return }
          page.restore()
          page.status = .failed
          if browser.app.activeTabId == page.tab && browser.panel == nil { browser.panel = .translation }
        }
      }
    }
  }

}

struct TranslationPanel: View {
  @EnvironmentObject private var strings: Strings
  let browser: BrowserModel
  @ObservedObject var page: PageTranslation
  @State private var choosing: Side?
  @State private var revision = 0

  /// Which language is being picked.
  private enum Side { case source, target }

  private func name(_ code: String) -> String {
    if code.isEmpty { return strings.t("translation.choose") }
    return Locale(identifier: strings.locale).localizedString(forLanguageCode: code) ?? code
  }

  var body: some View {
    SheetLevels(choosing, depth: choosing == nil ? 0 : 1) {
      if let choosing { languages(choosing) } else { main }
    }
    .task(id: revision) { if page.status == .checking { await page.check() } }
  }

  private func languages(_ side: Side) -> some View {
    let title = strings.t(side == .source ? "translation.source" : "translation.target")
    return ChoiceSheet(
      title: title, testID: "translation", words: strings.sheetWords(title),
      choices: page.languages.sorted { name($0) < name($1) }.map { Choice(id: $0, label: name($0), testID: "translation-language-\($0)") },
      selected: side == .source ? page.source : page.target, onClose: { browser.panel = nil }, onBack: { choosing = nil }
    ) { code in
      if side == .source { page.source = code } else { page.target = code }
      choosing = nil
      page.status = .checking
      revision += 1
    }
  }

  private var main: some View {
    let title = strings.t("pageMenu.translatePage")
    return PanelSheet(title: title, testID: "translation", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      RowGroup {
        if #available(iOS 18, *) {
          ActionRow(strings.t("translation.source"), testID: "translation-source", value: name(page.source), choice: true) { choosing = .source }
          RowDivider()
        }
        ActionRow(strings.t("translation.target"), testID: "translation-target", value: name(page.target), choice: true) { choosing = .target }
      }
      switch page.status {
      case .checking: ProgressView().padding(.top, Space.md)
      case .installed, .download:
        RowGroup {
          ActionRow(strings.t(page.status == .download ? "translation.download" : "translation.local"), testID: "translation-start", icon: .translate) {
            guard browser.translations[page.tab] === page, browser.app.activeTabId == page.tab else { return }
            page.status = .running
            browser.panel = nil
          }
        }.padding(.top, Space.md)
      case .failed, .unavailable:
        BayText(strings.t(page.status == .failed ? "translation.failed" : "translation.unsupported"), variant: .subhead)
          .padding(.vertical, Space.md)
        if page.status == .failed {
          RowGroup {
            ActionRow(strings.t("pageError.tryAgain"), testID: "translation-retry") {
              page.status = .checking
              revision += 1
            }
          }
        }
        if let fallback = page.fallback {
          BayText(strings.t("translation.disclosure"), variant: .subhead).padding(.vertical, Space.md)
          RowGroup {
            ActionRow(strings.t("translation.web"), testID: "translation-web") {
              guard browser.app.activeTabId == page.tab, browser.activeUrl == page.url,
                    browser.translations[page.tab] === page else { return }
              browser.panel = nil
              browser.app.telemetry.browserAction(action: .translationWeb, nowMs: AppModel.now())
              browser.navigate(page.tab, fallback)
            }
          }
        }
      case .running: EmptyView()
      }
    }
  }
}
