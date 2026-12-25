import BayCore
import BayDesign
import SwiftUI

/// How many history entries the sheet lists at once.
private let historyShown: UInt32 = 200

/// How far a row is swiped before it is removed, and how far it slides away then.
private let removeDistance: CGFloat = 96

private let removeWidth: CGFloat = 400

// MARK: History

/// The space's history by day, searchable, each page a tap away; a row swipes (or its button taps) out of the list.
struct HistoryPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @State private var query = ""
  @State private var confirming = false

  var body: some View {
    let title = strings.t("history.title")
    let space = app.activeSpaceId
    let any = !app.store.history(spaceId: space, query: "", offset: 0, limit: 1).isEmpty
    let entries = app.store.history(spaceId: space, query: query.trimmingCharacters(in: .whitespaces), offset: 0, limit: historyShown)
    PanelSheet(title: title, testID: "history-screen", words: strings.sheetWords(title), onClose: { browser.panel = nil }) {
      VStack(alignment: .leading, spacing: 0) {
        SheetSearchField(text: $query, placeholder: strings.t("history.search"), testID: "history-search")
        if !any {
          EmptyNote(title: strings.t("history.empty"), detail: strings.t("history.emptyDetail"), testID: "history-empty")
        } else if entries.isEmpty {
          NoMatches(text: strings.t("history.noMatches", ["query": query.trimmingCharacters(in: .whitespaces)]), testID: "history-no-matches")
        } else {
          ForEach(dayGroups(entries, at: \.lastVisit), id: \.id) { group in
            SectionLabel(strings.t("history.group.\(group.id)"))
            ForEach(group.entries, id: \.url) { entry in
              let rowTitle = pageTitle(title: entry.title, url: entry.url)
              SiteRow(
                url: entry.url, title: rowTitle, detail: "\(siteName(url: entry.url)) · \(clockTime(entry.lastVisit, strings.locale))",
                openLabel: strings.t("history.openLabel", ["title": rowTitle]), removeLabel: strings.t("history.removeLabel", ["title": rowTitle]),
                testID: "history-open-\(entry.url)", removeTestID: "history-remove-\(entry.url)",
                onOpen: { browser.openListed(entry.url) },
                onRemove: { app.dispatch(.removeHistory(spaceId: space, url: entry.url)) })
              .panelRow(entry.url)
            }
          }
        }
        if any {
          ClearFooter(
            confirming: $confirming, label: strings.t("history.clear"), confirmLabel: strings.t("history.clearAll"),
            detail: strings.t("history.clearAll.detail"), keepLabel: strings.t("history.keep"), testID: "history-clear"
          ) { app.dispatch(.clearHistory(spaceId: space)) }
        }
      }
      .panelPosition(browser, panel: "history-\(space)", query: query, cleared: !any)
    }
  }
}

extension BookmarkNode {
  var id: String {
    switch self {
    case .url(let id, _, _, _, _), .folder(let id, _, _, _, _): return id
    }
  }
}

// MARK: Day groups

/// Entries (newest first) in the day groups the core picks by the phone's calendar: Today, Yesterday, This week, Earlier.
func dayGroups<T>(_ entries: [T], at time: (T) -> Int64, now: Date = Date()) -> [(id: DayGroupId, entries: [T])] {
  let calendar = Calendar.current
  let today = calendar.startOfDay(for: now)
  let millis = { (date: Date?) in Int64((date ?? today).timeIntervalSince1970 * 1000) }
  let bounds = DayBounds(
    today: millis(today), yesterday: millis(calendar.date(byAdding: .day, value: -1, to: today)),
    week: millis(calendar.date(byAdding: .day, value: -6, to: today)))
  return groupByDay(times: entries.map(time), bounds: bounds).map { group in
    (group.id, group.entries.map { entries[Int($0)] })
  }
}

/// "14:05" or "2:05 PM", as the language writes a time.
func clockTime(_ millis: Int64, _ locale: String) -> String {
  let formatter = DateFormatter()
  formatter.locale = Locale(identifier: locale)
  formatter.dateStyle = .none
  formatter.timeStyle = .short
  return formatter.string(from: Date(timeIntervalSince1970: TimeInterval(millis) / 1000))
}

/// A sheet's search field, on the fill under the sheet's rows.
struct SheetSearchField: View {
  @Binding var text: String
  let placeholder: String
  let testID: String

  var body: some View {
    HStack(spacing: Space.sm) {
      BayIconView(.search, size: IconSize.small, color: BayColor.muted)
      TextField(placeholder, text: $text)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.search)
        .accessibilityIdentifier(testID)
    }
    .padding(.horizontal, Space.lg)
    .frame(minHeight: 44)
    .background(BayColor.fill, in: Capsule())
    .padding(.bottom, Space.xs)
  }
}

/// A site's icon, title and detail line that opens it, with a remove button; swiping the row left removes it too.
struct SiteRow: View {
  let url: String
  let title: String
  let detail: String
  let openLabel: String
  let removeLabel: String
  let testID: String
  let removeTestID: String
  let onOpen: () -> Void
  let onRemove: () -> Void
  @State private var offset: CGFloat = 0
  /// A sideways drag is under way: the lift that ends it isn't a tap.
  @State private var swiping = false

  var body: some View {
    HStack(spacing: Space.md) {
      Button {
        if !swiping { onOpen() }
      } label: {
        HStack(spacing: Space.md) {
          SiteIcon(url: url)
          VStack(alignment: .leading, spacing: 0) {
            BayText(title, variant: .callout).lineLimit(1)
            BayText(detail, variant: .footnote, tone: .muted).lineLimit(1)
          }
          Spacer(minLength: 0)
        }
        .padding(.vertical, Space.sm)
        .contentShape(Rectangle())
      }
      .buttonStyle(PressFeedbackStyle())
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: openLabel))
      // The site and time, read after the title.
      .accessibilityValue(Text(verbatim: detail))
      .accessibilityAddTraits(.isButton)
      .accessibilityIdentifier(testID)
      RemoveButton(label: removeLabel, testID: removeTestID, action: onRemove)
    }
    .frame(minHeight: 56)
    .overlay(alignment: .bottom) { Hairline() }
    .offset(x: offset)
    .background(alignment: .trailing) {
      // What the swipe uncovers.
      BayIconView(.delete, size: IconSize.row, color: BayColor.danger)
        .padding(.trailing, 20)
        .opacity(Double(min(1, -offset / removeDistance)))
    }
    // Sideways only: a vertical drag scrolls the list, and a tap still opens the page.
    .simultaneousGesture(
      DragGesture(minimumDistance: 18)
        .onChanged { drag in
          guard abs(drag.translation.width) > abs(drag.translation.height) else { return }
          swiping = true
          offset = min(0, drag.translation.width)
        }
        .onEnded { drag in
          DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { swiping = false }
          if offset < -removeDistance || drag.predictedEndTranslation.width < -removeWidth {
            withAnimation(.easeIn(duration: 0.16)) { offset = -removeWidth }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.16, execute: onRemove)
          } else {
            withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) { offset = 0 }
          }
        })
  }
}

private struct RemoveButton: View {
  let label: String
  let testID: String
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      BayIconView(.close, size: IconSize.small, color: BayColor.muted).frame(width: 44, height: 44).contentShape(Rectangle())
    }
    .buttonStyle(PressFeedbackStyle())
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityIdentifier(testID)
  }
}

struct Hairline: View {
  var body: some View {
    Rectangle().fill(BayColor.foreground.opacity(0.05)).frame(height: 1)
  }
}

/// What an empty list says, in the middle of the sheet.
struct EmptyNote: View {
  let title: String
  let detail: String
  let testID: String

  var body: some View {
    VStack(spacing: Space.sm) {
      BayText(title, variant: .headline).multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
      BayText(detail, variant: .subhead, tone: .muted).multilineTextAlignment(.center)
    }
    .frame(maxWidth: .infinity)
    .padding(.vertical, 48)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier(testID)
  }
}

struct NoMatches: View {
  let text: String
  let testID: String

  var body: some View {
    BayText(text, tone: .muted).multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, Space.xxl)
      .accessibilityIdentifier(testID)
  }
}

/// The destructive row under a list that asks once before it clears everything.
struct ClearFooter: View {
  @Binding var confirming: Bool
  let label: String
  let confirmLabel: String
  let detail: String
  let keepLabel: String
  let testID: String
  let onClear: () -> Void

  var body: some View {
    // Lined up with the rows above it: the icon in the site icon's column, the words where their titles start.
    let trash = AnyView(BayIconView(.delete, size: IconSize.control, color: BayColor.danger).frame(width: 28, height: 28))
    VStack(spacing: 0) {
      if confirming {
        ActionRow(confirmLabel, testID: "\(testID)-confirm", detail: detail, destructive: true, leading: trash, inset: 0, gap: Space.md) {
          confirming = false
          onClear()
        }
        ActionRow(keepLabel, testID: "\(testID)-cancel", leading: AnyView(Color.clear.frame(width: 28, height: 28)), inset: 0, gap: Space.md) {
          confirming = false
        }
      } else {
        ActionRow(label, testID: testID, destructive: true, leading: trash, inset: 0, gap: Space.md) { confirming = true }
      }
    }
    .padding(.top, Space.lg)
  }
}
