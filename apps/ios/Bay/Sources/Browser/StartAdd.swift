import BayCore
import BayDesign
import SwiftUI

/// Adds an Essential: an address typed, or a page open in a tab or visited often.
struct StartAdd: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let browser: BrowserModel
  let close: () -> Void
  @State private var text = ""

  /// How many pages it offers.
  private static let offered = 12

  var body: some View {
    let title = strings.t("start.addTitle")
    let typed = text.trimmingCharacters(in: .whitespaces)
    let address = typedAddress(typed)
    let pages = offers(typed)
    PanelSheet(title: title, testID: "start-add-sheet", words: strings.sheetWords(title), onClose: close) {
      TextField(strings.t("start.addField"), text: $text)
        .font(TextVariant.body.font())
        .keyboardType(.webSearch)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.done)
        .onSubmit { if let address { add(address, title: "") } else if let page = pages.first, !typed.isEmpty { add(page.url, title: page.title) } }
        .padding(.horizontal, Space.lg)
        .frame(minHeight: BarSize.button)
        .background(BayColor.fill, in: Capsule())
        .padding(.bottom, Space.md)
        .accessibilityIdentifier("start-add-field")
      if address == nil, pages.isEmpty {
        BayText(strings.t("start.addNothing"), variant: .subhead, tone: .muted).padding(.horizontal, Space.lg).padding(.vertical, Space.md)
      } else {
        RowGroup {
          if let address { row(address, title: siteName(url: address), testID: "start-add-address") }
          ForEach(Array(pages.enumerated()), id: \.element.url) { index, page in
            if index > 0 || address != nil { RowDivider() }
            row(page.url, title: page.title, testID: "start-add-\(index)")
          }
        }
      }
    }
  }

  private func row(_ url: String, title: String, testID: String) -> some View {
    ActionRow(title, testID: testID, detail: siteName(url: url), leading: AnyView(SiteIcon(url: url, size: IconSize.control))) { add(url, title: title) }
      .accessibilityLabel(Text(verbatim: strings.t("start.addSite", ["name": title])))
  }

  private var taken: Set<String> { Set(app.pins.filter { $0.kind == .essential }.map(\.url)) }

  /// The address typed, when it is one and not words to search for.
  private func typedAddress(_ typed: String) -> String? {
    guard !typed.isEmpty, let url = addressFor(input: typed, engine: browser.engine),
          url != searchUrl(engineUrl: browser.engine.url, query: typed), !taken.contains(url) else { return nil }
    return url
  }

  /// The pages open now, then those visited most, one for each site, leaving out what's there already.
  private func offers(_ typed: String) -> [(url: String, title: String)] {
    let taken = taken
    var seen = Set(taken.map { siteName(url: $0) })
    let needle = typed.lowercased()
    let open = app.tabs.filter { !$0.private && !$0.url.isEmpty }.map { (url: $0.url, title: pageTitle(title: $0.title, url: $0.url)) }
    let visited = app.store.history(spaceId: app.activeSpaceId, query: typed, offset: 0, limit: 200).sorted { $0.visits > $1.visits }
      .map { (url: $0.url, title: pageTitle(title: $0.title, url: $0.url)) }
    let found = (open + visited).filter { page in
      (needle.isEmpty || page.title.lowercased().contains(needle) || page.url.lowercased().contains(needle)) && seen.insert(siteName(url: page.url)).inserted
    }
    return Array(found.prefix(Self.offered))
  }

  private func add(_ url: String, title: String) {
    close()
    browser.count(.essentialAdded)
    browser.addEssential(url, title: title)
  }
}

extension BrowserModel {
  /// Puts a page on the start page after the Essentials there are, with a message to take it off again.
  func addEssential(_ url: String, title: String) {
    // A page pinned as a row moves up instead: a space has one pin of an address.
    if let pin = app.pins.first(where: { $0.url == url }) { return movePin(pin, kind: .essential, folderId: nil) }
    let site = PinnedSite(
      id: UUID().uuidString, url: url, title: title.isEmpty ? siteName(url: url) : title, favicon: nil, spaceId: app.activeSpaceId, kind: .essential,
      folderId: nil)
    guard app.dispatch(.addPin(site: site, index: Int64(app.pins.count))) else { return }
    showToast(strings.t("toast.pinned"), actionLabel: strings.t("toast.undo")) { [weak self] in self?.app.dispatch(.removePin(id: site.id)) }
  }
}
