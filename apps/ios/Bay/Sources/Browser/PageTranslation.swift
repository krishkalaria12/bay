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
  @Published private(set) var reported = false
  let automatic: Bool

  init(view: EngineView, tab: String, url: String, target: String, automatic: Bool = false) {
    self.view = view
    self.tab = tab
    self.url = url
    self.target = translationLanguage(tag: target)
    self.automatic = automatic
  }

  var fallback: String? { translationFallback(url: url, target: target, privately: view.isPrivate) }

  func current(_ browser: BrowserModel) -> Bool {
    guard let active = browser.activeTab, active.id == tab, active.url == url, active.spaceId == view.profile,
          active.private == view.isPrivate, active.private == browser.app.showingPrivate,
          !active.private || !browser.locked else { return false }
    return browser.translations[tab] === self && browser.views[tab] === view && browser.navigation[tab]?.url == url
  }

  func record(_ browser: BrowserModel, _ outcome: String) {
    guard !view.isPrivate, current(browser) else { return }
    browser.app.telemetry.featureOutcome("translation_rule_result", outcome)
  }

  func restore() {
    Task { _ = try? await view.translate(.restore(id: id)) }
  }

  @available(iOS 18, *)
  private nonisolated static func supportedLanguages() async -> [String] {
    await LanguageAvailability().supportedLanguages.map { translationLanguage(tag: $0.minimalIdentifier) }
  }

  func check(_ browser: BrowserModel) async {
    struct Probe: Decodable { let language: String; let sample: String }
    status = .checking
    guard #available(iOS 18, *) else { status = .unavailable; return }
    guard current(browser), !Task.isCancelled else { return }
    guard let json = try? await view.translate(.probe(id: id, url: url, hintOnly: false)),
          let probe = try? JSONDecoder().decode(Probe.self, from: Data(json.utf8))
    else {
      if !Task.isCancelled { status = .failed }
      return
    }
    guard current(browser), !Task.isCancelled else { return }
    if source.isEmpty {
      let detected = NLLanguageRecognizer.dominantLanguage(for: probe.sample)?.rawValue ?? ""
      let language = probe.language.isEmpty ? detected : probe.language
      source = translationLanguage(tag: language)
      if !automatic {
        let supported = await Self.supportedLanguages()
        guard current(browser), !Task.isCancelled else { return }
        languages = Set(languages + supported).sorted()
      }
    }
    if automatic {
      guard current(browser), !Task.isCancelled else { return }
      let rule = browser.app.store.translationPlan(tabId: tab, url: url, source: source, installedTarget: nil)
      guard let saved = rule.target else { browser.stopTranslation(tab); return }
      target = saved
    }
    guard !source.isEmpty, source != target else { status = .unavailable; return }
    let availability = await LanguageAvailability().status(from: .init(identifier: source), to: .init(identifier: target))
    guard current(browser), !Task.isCancelled else { return }
    if automatic {
      let rule = browser.app.store.translationPlan(tabId: tab, url: url, source: source, installedTarget: availability == .installed ? target : nil)
      if rule.apply {
        status = .running
        browser.objectWillChange.send()
        return
      }
      if rule.excluded { record(browser, "excluded") }
      guard rule.target == target else { browser.stopTranslation(tab); return }
      record(browser, "unsupported")
    }
    switch availability {
    case .installed: status = .installed
    case .supported: status = .download
    default: status = .unavailable
    }
    if automatic { browser.objectWillChange.send() }
  }

  /// A worker can resume after the user removed a language in Settings.
  @available(iOS 18, *)
  func ready(_ browser: BrowserModel) async -> Bool {
    guard current(browser), !Task.isCancelled else { return false }
    if !automatic { return true }
    let availability = await LanguageAvailability().status(from: .init(identifier: source), to: .init(identifier: target))
    guard current(browser), !Task.isCancelled else { return false }
    guard availability == .installed else {
      restore()
      status = availability == .supported ? .download : .unavailable
      if !reported { record(browser, "unsupported") }
      browser.objectWillChange.send()
      return false
    }
    return true
  }

  struct Batch: Decodable {
    let sequence: Int
    let texts: [String]
    let applied: Int
  }

  func next(_ sequence: Int, _ values: [String], _ browser: BrowserModel) async throws -> Batch {
    try Task.checkCancellation()
    guard current(browser) else { throw CancellationError() }
    if automatic {
      let plan = browser.app.store.translationPlan(tabId: tab, url: url, source: source, installedTarget: target)
      if plan.excluded || (!reported && !plan.apply) {
        browser.stopTranslation(tab)
        throw CancellationError()
      }
    }
    let json = try await view.translate(.batch(id: id, sequence: sequence, values: values))
    try Task.checkCancellation()
    guard current(browser) else { throw CancellationError() }
    let batch = try JSONDecoder().decode(Batch.self, from: Data(json.utf8))
    guard batch.sequence > 0, batch.applied >= 0, batch.texts.count <= 12 else {
      throw CocoaError(.coderReadCorrupt)
    }
    return batch
  }

  func applied(_ browser: BrowserModel) {
    guard !reported, current(browser), !Task.isCancelled else { return }
    reported = true
    if automatic { record(browser, "applied") }
    if !view.isPrivate { browser.app.telemetry.browserAction(action: .translationApplied, nowMs: AppModel.now()) }
  }
}

/// Keep the system's translation task on the browser, so closing the options sheet doesn't end it.
@available(iOS 18, *)
struct TranslationWorker: View {
  @ObservedObject var browser: BrowserModel
  @ObservedObject var page: PageTranslation

  var body: some View {
    if !page.current(browser) {
      EmptyView()
    } else if page.automatic && page.status == .checking {
      Color.clear.frame(width: 0, height: 0).task { await page.check(browser) }
    } else if page.status == .running {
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
        guard await page.ready(browser) else { return }
        if !page.automatic { try await session.prepareTranslation() }
        var batch = try await page.next(0, [], browser)
        while !batch.texts.isEmpty {
          let requests = batch.texts.map { TranslationSession.Request(sourceText: $0) }
          let responses = try await session.translations(from: requests)
          guard responses.count == requests.count else { throw TranslationError.internalError }
          let values = responses.map(\.targetText)
          batch = try await page.next(batch.sequence, values, browser)
          if batch.applied > 0 { await page.applied(browser) }
        }
      } catch {
        await MainActor.run {
          guard !Task.isCancelled, page.current(browser) else { return }
          page.restore()
          page.status = .failed
          if page.automatic {
            if !page.reported { page.record(browser, "unsupported") }
          } else if browser.app.activeTabId == page.tab && browser.panel == nil {
            browser.panel = .translation
          }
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
    return Locale(identifier: strings.locale).localizedString(forIdentifier: code) ?? code
  }

  var body: some View {
    if !page.automatic && page.current(browser) {
      SheetLevels(choosing, depth: choosing == nil ? 0 : 1) {
        if let choosing { languages(choosing) } else { main }
      }
      .task(id: revision) { if page.status == .checking { await page.check(browser) } }
    }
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
            guard page.current(browser), browser.app.activeTabId == page.tab else { return }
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
              guard page.current(browser), !page.automatic else { return }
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

extension BrowserModel {
  /// The worker runs only while the tab is visible. Navigation and retirement
  /// remove the page, invalidating every outstanding probe and provider batch.
  func considerTranslation(_ tab: String, url: String) {
    guard #available(iOS 18, *), let view = views[tab], translations[tab] == nil else { return }
    let rule = app.store.translationPlan(tabId: tab, url: url, source: "", installedTarget: nil)
    if rule.excluded && !view.isPrivate { app.telemetry.featureOutcome("translation_rule_result", "excluded") }
    guard rule.detect else { return }
    translations[tab] = PageTranslation(view: view, tab: tab, url: url, target: strings.locale, automatic: true)
  }
}

/// Observe the worker itself so a successful first batch can reveal the choice
/// even when the menu was already open.
struct TranslationMenuRows: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  @ObservedObject var page: PageTranslation

  var body: some View {
    if page.current(browser) {
      let rule = browser.app.store.translationPlan(tabId: page.tab, url: page.url, source: page.source, installedTarget: nil)
      let enabled = rule.target == page.target
      if !rule.excluded && (enabled || (page.reported && page.status == .running)) {
        let locale = Locale(identifier: strings.locale)
        let title = strings.t("translation.always", [
          "source": locale.localizedString(forIdentifier: page.source) ?? page.source,
          "target": locale.localizedString(forIdentifier: page.target) ?? page.target,
        ])
        RowDivider()
        ActionRow(title, testID: "translation-always", toggle: enabled) {
          guard page.current(browser) else { return }
          let changed = browser.app.store.setTranslationPair(tabId: page.tab, url: page.url, source: page.source, target: page.target, enabled: !enabled)
          if changed && enabled && page.status != .running { browser.stopTranslation(page.tab) }
          browser.objectWillChange.send()
        }
      }
    }
  }
}
