import BayCore
import BayDesign
import SwiftUI

/// Discovery only reads links already on screen. Only the confirmation button starts a network task.
struct ComparisonSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let back: () -> Void
  @State private var token = UUID()
  @State private var changed = false
  @State private var candidates: [ComparisonSource]?
  @State private var selected: Set<String> = []
  @State private var sources: [ComparisonSource] = []
  @State private var results: [String?] = []
  @State private var work: Task<Void, Never>?

  private var regular: Bool { !browser.inPrivate && browser.activeTab?.private == false }

  private var current: Bool { regular && browser.panel == .page && !browser.activeNavigation.isLoading }

  var body: some View {
    let title = strings.t("compare.title")
    PanelSheet(title: title, testID: "compare-sheet", words: strings.sheetWords(title), onClose: { cancel(); browser.panel = nil }, onBack: { cancel(); back() }) {
      if regular {
        if browser.activeNavigation.isLoading {
          BayText(strings.t("tabLife.loading"))
        } else if changed {
          retry("compare.changed")
        } else if !sources.isEmpty {
          comparison
        } else if let candidates {
          if candidates.count < 2 {
            retry("compare.empty")
          } else {
            chooser(candidates)
          }
        } else {
          BayText(strings.t("tabLife.loading"))
        }
      }
    }
    .task(id: token) {
      guard current else { return }
      let view = browser.activeView
      let document = try? await view?.runScript(.comparisonLinks, args: ["token": token.uuidString])
      guard !Task.isCancelled, current else { return }
      guard let document, document != "null", browser.activeView === view else { invalidate(); return }
      let links = comparisonSources(document: document, privately: !regular)
      candidates = links
      if links.count < 2 { report("fallback") }
    }
    .onDisappear { cancel() }
    .onChange(of: regular) { if !$0 { cancel() } }
    .onChange(of: browser.panel) { if $0 != .page { cancel() } }
    .onChange(of: browser.activeNavigation.isLoading) { _ in reloadLinks() }
    .onChange(of: browser.activeUrl) { _ in cancel() }
    .onChange(of: app.activeTabId) { _ in cancel() }
  }

  private func retry(_ key: String) -> some View {
    ActionRow(strings.t("pageError.tryAgain"), testID: "compare-retry", detail: strings.t(key), detailLines: nil, action: reloadLinks)
  }

  private func reloadLinks() {
    cancel()
    sources = []
    results = []
    selected = []
    candidates = nil
    changed = false
    token = UUID()
  }

  private func invalidate() {
    work = nil
    sources = []
    results = []
    selected = []
    changed = true
    report("fallback")
  }

  @ViewBuilder private func chooser(_ links: [ComparisonSource]) -> some View {
    BayText(strings.t("compare.disclosure"), variant: .subhead).padding(.bottom, Space.md)
    RowGroup {
      ActionRow(strings.t("compare.fetch"), testID: "compare-fetch", icon: .globe, disabled: selected.count < 2) {
        start(links.filter { selected.contains($0.url) })
      }
    }
    RowGroup {
      ForEach(Array(links.enumerated()), id: \.element.url) { index, source in
        let chosen = selected.contains(source.url)
        if index > 0 { RowDivider(afterIcon: false) }
        ActionRow(source.host, testID: "compare-choice-\(index)", detail: source.url, detailLines: nil,
          selected: chosen, disabled: !chosen && selected.count >= 3
        ) {
          if chosen { selected.remove(source.url) } else if selected.count < 3 { selected.insert(source.url) }
        }
      }
    }
  }

  @ViewBuilder private var comparison: some View {
    if results.count < sources.count {
      let params = ["index": "\(results.count + 1)", "total": "\(sources.count)", "host": sources[results.count].host]
      BayText(strings.t("compare.progress", params)).accessibilityIdentifier("compare-progress")
      ActionRow(strings.t("pageRequest.cancel"), testID: "compare-cancel", icon: .close, action: cancel)
    }
    ForEach(Array(sources.enumerated()), id: \.element.url) { index, source in
      let quote = results.indices.contains(index) ? results[index] : nil
      RowGroup {
        if let quote {
          ActionRow("[\(index + 1)] \(source.host)", testID: "compare-source-\(index)", detail: source.url, detailLines: nil, chevron: true) {
            guard current, sources.contains(source) else { return }
            work?.cancel()
            work = nil
            report("opened_source")
            browser.panel = nil
            browser.openTab(source.url)
          }
          BayText("“\(quote)”").padding(.horizontal, Space.lg).padding(.bottom, Space.md)
            .accessibilityIdentifier("compare-quote-\(index)")
        } else {
          VStack(alignment: .leading, spacing: Space.xs) {
            BayText("[\(index + 1)] \(source.host)", weight: .semibold)
            BayText(source.url, variant: .subhead, tone: .muted)
            if results.indices.contains(index) { BayText(strings.t("compare.unavailable"), variant: .subhead) }
          }.padding(Space.lg)
        }
      }
    }
    if results.count == sources.count && results.contains(nil) {
      ActionRow(strings.t("pageError.tryAgain"), testID: "compare-retry", action: reloadLinks)
    }
  }

  private func start(_ selection: [ComparisonSource]) {
    guard current, work == nil, sources.isEmpty else { return }
    guard let view = browser.activeView else { invalidate(); return }
    let approved = comparisonSelection(sources: selection, privately: !regular)
    guard !approved.isEmpty else { return }
    let tab = app.activeTabId
    let url = browser.activeUrl
    let generation = token
    sources = approved
    work = Task {
      @MainActor func stillCurrent() -> Bool {
        !Task.isCancelled && current && tab == app.activeTabId && browser.activeUrl == url && generation == token
      }
      for source in approved {
        guard stillCurrent() else { return }
        let matches = try? await view.runScript(.comparisonLinks, args: ["token": generation.uuidString, "selected": approved.map(\.url)])
        guard stillCurrent() else { return }
        guard matches == "true", browser.activeView === view else { invalidate(); return }
        let quote = await ComparisonFetch.excerpt(source)
        guard stillCurrent() else { return }
        guard browser.activeView === view else { invalidate(); return }
        results.append(quote)
      }
      if results.contains(nil) { report("fallback") }
      work = nil
    }
  }

  private func cancel() {
    guard let work else { return }
    work.cancel()
    self.work = nil
    results = []
    sources = []
    report("cancelled")
  }

  private func report(_ outcome: String) {
    if regular { app.telemetry.featureOutcome("source_compare_result", outcome) }
  }
}
