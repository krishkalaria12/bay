import BayCore
import BayDesign
import SwiftUI

/// How many history entries come in at a time, as the list is scrolled.
private let historyStep: UInt32 = 200

/// The pages visited in the space, by day.
struct LibraryHistory: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let browser: BrowserModel
  @ObservedObject var library: LibraryState
  @State private var shown = historyStep

  var body: some View {
    let space = app.activeSpaceId
    let entries = app.store.history(spaceId: space, query: library.needle, offset: 0, limit: shown)
    LibraryList(library: library, place: library.needle.isEmpty ? "history-\(space)" : nil) {
      if entries.isEmpty {
        if library.needle.isEmpty {
          LibraryEmpty(icon: .history, title: strings.t("history.empty"), detail: strings.t("history.emptyDetail"), testID: "history-empty")
        } else {
          NoMatches(text: strings.t("history.noMatches", ["query": library.needle]), testID: "history-no-matches")
        }
      } else {
        LibraryDays(entries: entries, at: \.lastVisit, id: \.url) { entry in
          LibraryRow(
            library: library, id: entry.url, title: pageTitle(title: entry.title, url: entry.url),
            detail: "\(siteName(url: entry.url)) · \(clockTime(entry.lastVisit, strings.locale))", testID: "history-open-\(entry.url)",
            onOpen: {
              browser.closeDrawer()
              browser.openListed(entry.url)
            },
            onRemove: { browser.removeFromLibrary([entry.url], part: .history) }
          ) { SiteIcon(url: entry.url) }
          .onAppear {
            if entry.url == entries.last?.url, entries.count == Int(shown) { shown += historyStep }
          }
        }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("history-screen")
  }
}

/// The space's archived tabs, by the day they were closed. A tap brings one back.
struct LibraryArchive: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let browser: BrowserModel
  @ObservedObject var library: LibraryState

  var body: some View {
    let items = browser.archiveShown
    LibraryList(library: library, place: library.needle.isEmpty ? "archive-\(app.activeSpaceId)" : nil) {
      if items.isEmpty {
        if library.needle.isEmpty {
          LibraryEmpty(icon: .archive, title: strings.t("archive.empty"), detail: strings.t("archive.emptyDetail"), testID: "archive-empty")
        } else {
          NoMatches(text: strings.t("archive.noMatches", ["query": library.needle]), testID: "archive-no-matches")
        }
      } else {
        LibraryDays(entries: items, at: \.closedAt, id: \.tab.id) { item in
          LibraryRow(
            library: library, id: item.tab.id, title: pageTitle(title: item.tab.title, url: item.tab.url),
            detail: "\(siteName(url: item.tab.url)) · \(clockTime(item.closedAt, strings.locale))", testID: "archive-restore-\(item.tab.id)",
            onOpen: {
              browser.closeDrawer()
              browser.restoreArchived(item.tab.id)
            },
            onRemove: { browser.removeFromLibrary([item.tab.id], part: .archive) }
          ) { SiteIcon(url: item.tab.url) }
        }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("archive-screen")
  }
}

/// The files Bay downloaded, by the day they were asked for. A tap opens one; taking one off the list leaves its file.
struct LibraryDownloads: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  @ObservedObject var library: LibraryState

  var body: some View {
    let items = browser.downloadsShown
    let numbers = Dictionary(items.enumerated().map { ($1.id, $0) }, uniquingKeysWith: { first, _ in first })
    LibraryList(library: library, place: library.needle.isEmpty ? "downloads" : nil, focus: browser.focusedDownload) {
      if items.isEmpty {
        if library.needle.isEmpty {
          LibraryEmpty(icon: .download, title: strings.t("downloads.empty"), testID: "downloads-empty")
        } else {
          NoMatches(text: strings.t("history.noMatches", ["query": library.needle]), testID: "downloads-no-matches")
        }
      } else {
        LibraryDays(entries: items, at: \.startedAt, id: \.id) { item in
          row(item, testID: "download-\(numbers[item.id] ?? 0)")
        }
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("downloads-panel")
  }

  private func row(_ item: DownloadItem, testID: String) -> some View {
    let running = item.state == .downloading
    return HStack(spacing: 0) {
      LibraryRow(
        library: library, id: item.id, title: item.filename, detail: downloadStatus(item, strings), testID: testID,
        lit: browser.focusedDownload == item.id, opens: item.state == .finished,
        onOpen: { browser.openDownload(item) }, onRemove: { browser.removeFromLibrary([item.id], part: .downloads) }
      ) {
        BayIconView(item.state == .failed ? .error : .file, size: IconSize.row, color: item.state == .failed ? BayColor.danger : BayColor.muted).frame(width: 28)
      } extra: {
        if running { DownloadProgress(item: item).padding(.top, Space.xs) }
      }
      if running, library.selected == nil {
        Button { browser.cancelDownload(item) } label: {
          BayIconView(.close, size: IconSize.small, color: BayColor.muted).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("downloads.cancelLabel", ["filename": item.filename])))
        .accessibilityIdentifier("\(testID)-cancel")
      }
    }
  }
}
