import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// Downloads, newest first: tap a finished one to open it. Removing one only takes it off the list.
struct DownloadsPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel

  var body: some View {
    let title = strings.t("downloads.title")
    // While private tabs are locked, their downloads stay out of sight too.
    let items = browser.locked ? app.downloads.filter { !$0.private } : app.downloads
    PanelSheet(title: title, testID: "downloads-panel", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      VStack(alignment: .leading, spacing: 0) {
        if items.isEmpty {
          BayText(strings.t("downloads.empty"), tone: .muted).frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("downloads-empty")
        } else {
          ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
            DownloadRow(item: item, index: index, browser: browser)
              .background(browser.focusedDownload == item.id ? BayColor.accent.opacity(0.14) : Color.clear, in: RoundedRectangle(cornerRadius: Radius.tile))
              .panelRow(item.id)
          }
          if items.contains(where: { $0.state != .downloading }) {
            ActionRow(strings.t("downloads.clearList"), testID: "downloads-clear") { app.dispatch(.clearDownloads) }
              .padding(.top, Space.md)
          }
        }
      }
      .panelPosition(browser, panel: "downloads", query: String(browser.locked), cleared: app.downloads.isEmpty, focus: browser.focusedDownload)
    }
  }
}

private struct DownloadRow: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let item: DownloadItem
  let index: Int
  @ObservedObject var browser: BrowserModel

  var body: some View {
    let status = downloadStatus(item, strings)
    let running = item.state == .downloading
    HStack(spacing: Space.sm) {
      Button { browser.openDownload(item) } label: {
        VStack(alignment: .leading, spacing: 0) {
          BayText(item.filename).lineLimit(1)
          BayText(status, variant: .subhead, tone: .muted).lineLimit(1).accessibilityIdentifier("download-\(index)-status")
          if running { DownloadProgress(item: item).padding(.top, Space.sm) }
        }
        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
        .padding(.vertical, Space.sm)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .disabled(item.state != .finished)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: "\(item.filename), \(status)"))
      .accessibilityAddTraits(.isButton)
      .accessibilityIdentifier("download-\(index)")
      PillButton(running ? strings.t("downloads.cancel") : strings.t("downloads.remove"), compact: true) {
        if running {
          Engine.cancelDownload(item.id)
        } else {
          app.dispatch(.removeDownload(id: item.id))
        }
      }
      .accessibilityLabel(
        Text(
          verbatim: running
            ? strings.t("downloads.cancelLabel", ["filename": item.filename]) : strings.t("downloads.removeLabel", ["filename": item.filename]))
      )
      .accessibilityIdentifier("download-\(index)-\(running ? "cancel" : "remove")")
    }
    .overlay(alignment: .bottom) { Hairline() }
  }
}

/// A running download's bar: it eases to each new fraction, and while the size is unknown or the download is waiting a
/// short segment sweeps across instead, so it never looks frozen. The status line says the percentage in words.
struct DownloadProgress: View {
  let item: DownloadItem
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var sweep = false

  var body: some View {
    let fraction = item.total > 0 && item.waiting == nil ? min(1, Double(item.received) / Double(item.total)) : nil
    GeometryReader { box in
      ZStack(alignment: .leading) {
        Capsule().fill(BayColor.fill)
        if let fraction {
          Capsule().fill(BayColor.accent).frame(width: box.size.width * fraction).animation(reduceMotion ? nil : .easeOut(duration: 0.45), value: fraction)
        } else if reduceMotion {
          Capsule().fill(BayColor.accent).frame(width: box.size.width * 0.35)
        } else {
          Capsule().fill(BayColor.accent).frame(width: box.size.width * 0.35)
            .offset(x: sweep ? box.size.width : -box.size.width * 0.35)
            .onAppear {
              sweep = false
              withAnimation(.easeInOut(duration: 1.1).repeatForever(autoreverses: false)) { sweep = true }
            }
        }
      }
      .clipShape(Capsule())
    }
    .frame(height: 4)
    .accessibilityHidden(true)
  }
}

/// "1.2 MB", "340 KB", with the number written the current language's way.
@MainActor
func formatBytes(_ bytes: Int64, _ strings: Strings) -> String {
  let formatter = NumberFormatter()
  formatter.locale = Locale(identifier: strings.locale)
  formatter.maximumFractionDigits = 1
  formatter.minimumFractionDigits = 1
  let decimal = { (value: Double) in formatter.string(from: NSNumber(value: value)) ?? "\(value)" }
  if bytes >= 1_000_000_000 { return "\(decimal(Double(bytes) / 1_000_000_000)) GB" }
  if bytes >= 1_000_000 { return "\(decimal(Double(bytes) / 1_000_000)) MB" }
  formatter.maximumFractionDigits = 0
  formatter.minimumFractionDigits = 0
  if bytes >= 1_000 { return "\(decimal((Double(bytes) / 1_000).rounded())) KB" }
  return strings.t("downloads.size.bytes", ["size": decimal(Double(bytes))])
}

/// What a download is doing, in a few words.
@MainActor
func downloadStatus(_ item: DownloadItem, _ strings: Strings) -> String {
  switch item.state {
  case .downloading:
    if let waiting = item.waiting { return waiting }
    if item.total > 0 {
      return strings.t(
        "downloads.status.progress",
        [
          "percent": "\(item.received * 100 / item.total)", "received": formatBytes(item.received, strings),
          "total": formatBytes(item.total, strings),
        ])
    }
    return item.received > 0 ? strings.t("downloads.status.soFar", ["size": formatBytes(item.received, strings)]) : strings.t("downloads.status.starting")
  case .finished:
    return formatBytes(item.total > 0 ? item.total : item.received, strings)
  case .cancelled:
    return strings.t("downloads.status.cancelled")
  case .failed:
    // Bay's own note is saved in English; the engine's messages arrive in the device's language already.
    if downloadInterrupted(item: item) { return strings.t("downloads.interrupted") }
    return item.error ?? strings.t("downloads.status.failed")
  }
}

// MARK: Shared pieces

/// The latest download, above the bar: its progress while it comes in, then Open once it's saved. A tap shows every
/// download.
struct DownloadToast: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let item: DownloadItem
  let compact: Bool
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var travel: CGFloat = 0
  @State private var flying = false

  var body: some View {
    let status = downloadStatus(item, strings)
    let finished = item.state == .finished
    let heading = finished ? strings.t("downloadToast.downloaded", ["filename": item.filename]) : item.filename
    VStack(alignment: .leading, spacing: Space.sm) {
      HStack(spacing: Space.md) {
        let inFlight = flying && !compact && !reduceMotion && (finished || item.state == .downloading)
        BayIconView(inFlight ? .file : finished ? .check : item.state == .downloading ? .download : .error, size: IconSize.row,
          color: item.state == .failed ? BayColor.danger : BayColor.accent)
          .background(Circle().fill(BayColor.surface).padding(-Space.sm).opacity(inFlight ? 1 : 0))
          .scaleEffect(1 + (inFlight ? travel * 0.35 : 0))
          .offset(x: inFlight ? travel * travel * 64 : 0, y: inFlight ? -travel * 96 : 0)
          .accessibilityHidden(true)
        Button { browser.showDownload(item.id) } label: {
          VStack(alignment: .leading, spacing: 0) {
            BayText(heading, weight: .medium).lineLimit(1)
            BayText(status, variant: .subhead, tone: .muted).lineLimit(1).accessibilityIdentifier("download-toast-status")
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: strings.t("downloadToast.showAll", ["filename": item.filename, "status": status])))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("download-toast")
        if finished {
          PillButton(strings.t("downloadToast.open"), compact: true) { browser.openDownload(item) }
            .accessibilityLabel(Text(verbatim: strings.t("downloadToast.openLabel", ["filename": item.filename])))
            .accessibilityIdentifier("download-toast-open")
        }
      }
      if !compact, item.state == .downloading { DownloadProgress(item: item) }
    }
    .padding(compact ? Space.sm : Space.md)
    .baySurface(radius: Radius.card)
    .task {
      guard browser.takeDownloadCue(item), !compact, !reduceMotion else { return }
      travel = 1
      flying = true
      defer { flying = false }
      try? await Task.sleep(nanoseconds: 16_000_000)
      withAnimation(.easeOut(duration: 0.34)) { travel = 0 }
      try? await Task.sleep(nanoseconds: 340_000_000)
    }
    .transition(.opacity)
  }
}
