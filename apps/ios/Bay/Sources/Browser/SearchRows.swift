import BayCore
import BayDesign
import SwiftUI
import UIKit

/// One suggestion: a page, a search or a sum, with a button that puts its text into the field below it. Holding one that
/// goes somewhere offers it in a new tab.
struct SuggestionRow: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.dynamicTypeSize) private var typeSize
  let row: Suggestion
  let index: Int
  let engineName: String
  let text: Color
  let secondary: Color
  /// What Return opens, or what the arrow keys are on.
  let marked: Bool
  let open: () -> Void
  let fill: (String) -> Void
  let openNew: () -> Void

  var body: some View {
    let label = strings.t("linkMenu.openTab")
    button
      .background(marked ? BayColor.fill : .clear, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
      .contextMenu {
        Button(action: openNew) { Label(label, systemImage: BayIcon.add.symbol) }
          .accessibilityIdentifier("suggestion-new-tab-\(index)")
      }
      .accessibilityAction(named: Text(verbatim: label), openNew)
  }

  private var button: some View {
    let (title, detail, fillText, url) = parts
    // The fill action needs its own hit target and VoiceOver element.
    return HStack(spacing: 0) {
      Button(action: open) {
        HStack(spacing: Space.md) {
          Group {
            if case .result(_, _, let image?, let link) = row, let address = URL(string: image) {
              AsyncImage(url: address) { picture in
                picture.resizable().scaledToFill()
              } placeholder: {
                SiteIcon(url: link)
              }
              .frame(width: 28, height: 40)
              .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
              .accessibilityHidden(true)
            } else if let url {
              SiteIcon(url: url)
            } else {
              BayIconView(.search, size: IconSize.row, color: secondary)
            }
          }
          .frame(width: SearchLineFace.icon)
          VStack(alignment: .leading, spacing: 0) {
            BayText(title, color: text).lineLimit(1)
            HStack(spacing: Space.xs) {
              if place != nil {
                BayIconView(.bookmarked, size: IconSize.inline, color: secondary)
              }
              BayText(detail, variant: .footnote, color: secondary).lineLimit(1)
            }
          }
          .padding(.vertical, SearchLineFace.inset)
          Spacer(minLength: 0)
        }
        .padding(.leading, Space.sm)
        .frame(minHeight: SearchSheet.rowHeight(typeSize))
        .contentShape(Rectangle())
      }
      .buttonStyle(.pressFeedback)
      .accessibilityElement(children: .combine)
      .accessibilityLabel(Text(verbatim: "\(title), \(detail)"))
      .accessibilityIdentifier("suggestion-\(index)")
      if let fillText {
        Button {
          fill(fillText)
        } label: {
          BayIconView(.fillDown, size: IconSize.small, color: secondary).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(verbatim: strings.t("search.fillIn", ["title": title])))
        .accessibilityIdentifier("suggestion-fill-\(index)")
      }
    }
    #if BAY_LAB
    .background {
      if index == 0 {
        GeometryReader { geometry in
          let rect = geometry.frame(in: .global)
          Color.clear
            .onAppear { MotionProbe.firstResult = rect }
            .onChange(of: rect) { MotionProbe.firstResult = $0 }
        }
      }
    }
    #endif
  }

  /// Where the row's page is saved as a bookmark: "Personal · Watchlist", or the space alone at its top level.
  private var place: String? {
    guard case .page(_, _, _, nil, _, _, _, let place?) = row else { return nil }
    let space = app.spaces.first { $0.id == place.spaceId }.map { spaceName($0, strings) } ?? ""
    return [space, place.folder].filter { !$0.isEmpty }.joined(separator: " · ")
  }

  private var parts: (String, String, String?, String?) {
    switch row {
    case .page(let url, let title, _, let tabId, _, _, _, _):
      let address = displayUrl(url: url)
      let detail = tabId == nil ? (place ?? address) : strings.t("search.switchToTab", ["address": address])
      return (title.isEmpty ? address : title, detail, url, url)
    case .search(let query, _, let engine, _):
      return (query, strings.t("search.withEngine", ["engine": engine.isEmpty ? engineName : engine]), query, nil)
    case .calc(let expression, let value, _):
      return ("= \(value)", expression, nil, nil)
    case .scope(let site):
      return (strings.t("search.withEngine", ["engine": site.name]), displayUrl(url: site.home), nil, site.home)
    case .result(let title, let detail, _, let url):
      return (title, detail.isEmpty ? displayUrl(url: url) : detail, nil, url)
    case .emoji(let value, let name): return (value, name, nil, nil)
    case .create(_, let title, _, let site): return (title, site, nil, nil)
    }
  }
}

/// The page whose address is being edited, nearest the field, with its link to copy or share.
struct SearchPageRow: View {
  @EnvironmentObject private var strings: Strings
  let title: String
  let url: String
  let text: Color
  let secondary: Color
  let copy: () -> Void
  let share: () -> Void
  @State private var copied = false
  @Environment(\.dynamicTypeSize) private var typeSize

  /// How long the button says it's done.
  private static let said: UInt64 = 1_500_000_000

  var body: some View {
    HStack(spacing: Space.xs) {
      HStack(spacing: Space.md) {
        SiteIcon(url: url).frame(width: SearchLineFace.icon)
        VStack(alignment: .leading, spacing: 0) {
          BayText(title, color: text).lineLimit(1)
          BayText(strings.t("pageRequest.thisPage"), variant: .footnote, color: secondary).lineLimit(1)
        }
        .padding(.vertical, SearchLineFace.inset)
        Spacer(minLength: 0)
      }
      .accessibilityElement(children: .combine)
      .accessibilityIdentifier("search-this-page")
      button(id: "search-site-copy", copied ? .tick : .link, words: copied ? strings.t("welcome.copied") : nil, spoken: strings.t("pageMenu.copyLink")) {
        copy()
        copied = true
      }
      .task(id: copied) {
        guard copied else { return }
        UIAccessibility.post(notification: .announcement, argument: strings.t("welcome.copied"))
        try? await Task.sleep(nanoseconds: Self.said)
        copied = false
      }
      button(id: "search-site-share", .share, spoken: strings.t("pageMenu.share"), action: share)
    }
    .padding(.leading, Space.sm)
    .padding(.trailing, Space.xs)
    .frame(minHeight: SearchSheet.rowHeight(typeSize))
    .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
  }

  private func button(id: String, _ icon: BayIcon, words: String? = nil, spoken: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      HStack(spacing: Space.xs) {
        BayIconView(icon, size: IconSize.row, color: text)
        if let words { BayText(words, variant: .footnote, weight: .medium, color: text).lineLimit(1).fixedSize() }
      }
      .padding(.horizontal, words == nil ? 0 : Space.sm)
      .frame(minWidth: BarSize.target, minHeight: BarSize.target)
      .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: words ?? spoken))
    .accessibilityIdentifier(id)
  }
}

/// A line of the sheet that isn't a suggestion: paste, a command or a space, laid out as the suggestions are.
struct SearchLineFace: View {
  static let icon: CGFloat = 28
  nonisolated static let inset: CGFloat = 6

  let act: SearchLine.Act
  let id: String
  let text: Color
  let secondary: Color
  let marked: Bool
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    Button(action: act.run) {
      HStack(spacing: Space.md) {
        BayIconView(act.icon, size: IconSize.row, color: act.destructive ? BayColor.danger : secondary).frame(width: Self.icon)
        VStack(alignment: .leading, spacing: 0) {
          BayText(act.label, color: act.destructive ? BayColor.danger : text).lineLimit(1)
          if let detail = act.detail { BayText(detail, variant: .footnote, color: secondary).lineLimit(2) }
        }
        .padding(.vertical, Self.inset)
        Spacer(minLength: 0)
      }
      .padding(.horizontal, Space.sm)
      .frame(minHeight: SearchSheet.rowHeight(typeSize))
      .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .background(marked ? BayColor.fill : .clear, in: RoundedRectangle(cornerRadius: Radius.tile, style: .continuous))
    .accessibilityIdentifier(id)
  }
}

extension AddressAction {
  var icon: BayIcon {
    switch self {
    case .downloads: return .download
    case .reader: return .reader
    case .translate: return .translate
    case .bookmarks: return .bookmark
    case .history, .searchHistory: return .history
    case .settings: return .settings
    case .find: return .find
    case .siteSettings: return .tune
    case .copyLink: return .link
    case .share: return .share
    case .clearHistory: return .delete
    case .searchTabs: return .tabs
    case .searchSpaces: return .globe
    case .commands: return .tools
    }
  }
}
