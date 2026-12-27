import BayCore
import BayDesign
import SwiftUI

/// Reader's settings, over the article it shows: leaving Reader, the text size, the font and the theme. Each change
/// restyles the article at once and is kept for the next one.
struct ReaderPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @State private var highlights = false

  private static let fonts: [(ReaderFont, String)] = [(.serif, "reader.fontSerif"), (.sans, "reader.fontSans"), (.mono, "reader.fontMono")]

  var body: some View {
    SheetLevels(highlights, depth: highlights ? 1 : 0) {
      if highlights {
        HighlightSheet(browser: browser, showing: $highlights)
      } else {
        settingsPage
      }
    }
  }

  private var settingsPage: some View {
    let title = strings.t("reader.title")
    let settings = app.preferences.reader
    let steps = readerSizeSteps(size: settings.size)
    return PanelSheet(title: title, testID: "reader-settings", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      RowGroup {
        ActionRow(strings.t("reader.highlights"), testID: "reader-highlights", icon: .file, chevron: true) { highlights = true }
        RowDivider()
        ActionRow(strings.t("reader.exit"), testID: "reader-exit", icon: .close, action: browser.exitReader)
      }
      SectionLabel(strings.t("reader.textSize"))
      HStack(spacing: Space.sm) {
        Choice(id: "reader-smaller", label: strings.t("reader.smaller"), disabled: !steps.smaller) {
          change { $0.size -= 1 }
        }
        BayText("\(settings.size)").frame(width: 40)
          .accessibilityLabel(Text(verbatim: "\(strings.t("reader.textSize")), \(settings.size)"))
          .accessibilityIdentifier("reader-size")
        Choice(id: "reader-larger", label: strings.t("reader.larger"), disabled: !steps.larger) {
          change { $0.size += 1 }
        }
      }
      SectionLabel(strings.t("reader.font"))
      HStack(spacing: Space.sm) {
        ForEach(Self.fonts, id: \.0) { font, key in
          Choice(id: "reader-font-\(font)", label: strings.t(key), selected: settings.font == font) { change { $0.font = font } }
        }
      }
      SectionLabel(strings.t("reader.theme"))
      HStack {
        ForEach(readerThemes(), id: \.id) { theme in
          let selected = settings.theme == theme.id
          Button { change { $0.theme = theme.id } } label: {
            Text(verbatim: "Aa").font(.system(size: TextVariant.subhead.size)).foregroundColor(hexColor(theme.text))
              .frame(width: 36, height: 36)
              .background(hexColor(theme.background), in: Circle())
              .overlay(Circle().stroke(BayColor.separator, lineWidth: 1))
              .padding(3)
              .overlay(Circle().stroke(selected ? BayColor.accent : .clear, lineWidth: 2))
          }
          .buttonStyle(PressFeedbackStyle())
          .accessibilityLabel(Text(verbatim: strings.t("reader.theme\(String(describing: theme.id).capitalized)")))
          .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
          .accessibilityIdentifier("reader-theme-\(theme.id)")
          if theme.id != readerThemes().last?.id { Spacer(minLength: 0) }
        }
      }
    }
  }

  private func change(_ edit: (inout ReaderSettings) -> Void) {
    var settings = app.preferences.reader
    edit(&settings)
    browser.changeReader(settings)
  }
}

/// One of a row of choices: a font, or a step of the text size.
private struct Choice: View {
  let id: String
  let label: String
  var selected = false
  var disabled = false
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      BayText(label, variant: .subhead)
        .frame(maxWidth: .infinity, minHeight: 44)
        .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.tile, style: .continuous).stroke(selected ? BayColor.accent : .clear, lineWidth: 2))
    }
    .buttonStyle(PressFeedbackStyle())
    .disabled(disabled)
    .opacity(disabled ? 0.4 : 1)
    .accessibilityAddTraits(selected ? .isSelected : [])
    .accessibilityIdentifier(id)
  }
}

private struct HighlightSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @Binding var showing: Bool
  @State private var article: ReaderHighlights?
  @State private var stale = false
  @State private var refresh = 0
  @State private var jump: UInt32?

  var body: some View {
    let title = strings.t("reader.highlights")
    PanelSheet(title: title, testID: "highlights-sheet", words: strings.sheetWords(title), onClose: { browser.panel = nil }, onBack: {
      if browser.readerTab == app.activeTabId { showing = false } else { browser.panel = nil }
    }) {
      if stale {
        ActionRow(strings.t("reader.refresh"), testID: "highlights-refresh", detail: strings.t("reader.stale"), detailLines: nil,
          disabled: browser.activeNavigation.isLoading
        ) {
          guard current else { return }
          if browser.readerTab != app.activeTabId {
            browser.panel = nil
            browser.openReader()
            return
          }
          jump = nil
          stale = false
          article = nil
          refresh += 1
        }
      } else if let article {
        BayText(article.title, variant: .headline).accessibilityAddTraits(.isHeader)
        BayText(hostOf(url: browser.activeUrl), variant: .subhead, tone: .muted).padding(.bottom, Space.md)
        RowGroup {
          ForEach(Array(article.passages.enumerated()), id: \.offset) { index, passage in
            if index > 0 { RowDivider(afterIcon: false) }
            ActionRow(passage.text, testID: "highlight-\(index)", disabled: jump != nil) { jump = passage.paragraph }
          }
        }
      } else {
        BayText(strings.t("tabLife.loading"))
      }
    }
    .onChange(of: app.activeTabId) { _ in showing = false }
    .onChange(of: browser.activeUrl) { _ in stale = true }
    .onChange(of: browser.readerTab) { _ in stale = true }
    .task(id: refresh) {
      guard current, let view = browser.activeView else { stale = true; return }
      let tab = app.activeTabId
      let url = browser.activeUrl
      if refresh > 0 {
        // A same-document navigation can leave the previous article in Reader's closed shadow root.
        let opened = await browser.startReader(view)
        guard !Task.isCancelled, current, tab == app.activeTabId else { return }
        guard view === browser.activeView, url == browser.activeUrl else { stale = true; return }
        if !opened {
          browser.readerTab = nil
          browser.panel = nil
          browser.showNotice(strings.t("notice.noArticle"))
          return
        }
      }
      let regular = canReport
      let json = try? await view.runScript(.readerHighlights)
      guard !Task.isCancelled, current, tab == app.activeTabId else { return }
      guard view === browser.activeView, url == browser.activeUrl, let json, json != "null" else { stale = true; return }
      article = readerHighlights(document: json)
      if article == nil {
        if regular && canReport { app.telemetry.featureOutcome("highlight_jump_result", "empty") }
        browser.panel = nil
        browser.showNotice(strings.t("reader.empty"))
      }
    }
    .task(id: jump) {
      guard let jump, let article, current, !stale else { return }
      let tab = app.activeTabId
      let url = browser.activeUrl
      let regular = canReport
      let view = browser.activeView
      let result = try? await view?.runScript(.readerHighlights, args: ["token": article.token, "index": Int(jump)])
      guard !Task.isCancelled, current, tab == app.activeTabId else { return }
      let revealed = result == "true" && view === browser.activeView && url == browser.activeUrl && !stale
      if regular && canReport { app.telemetry.featureOutcome("highlight_jump_result", revealed ? "revealed" : "stale") }
      self.jump = nil
      if revealed { browser.panel = nil } else { stale = true }
    }
  }

  private var current: Bool { showing && browser.panel == .reader }
  private var canReport: Bool { !browser.inPrivate && browser.activeTab?.private == false }
}
