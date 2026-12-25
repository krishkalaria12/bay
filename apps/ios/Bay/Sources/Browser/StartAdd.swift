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
  private static let offered: UInt32 = 12

  var body: some View {
    let title = strings.t("start.addTitle")
    let typed = text.trimmingCharacters(in: .whitespaces)
    let address = app.store.essentialAddress(spaceId: app.activeSpaceId, typed: typed, engine: browser.engine)
    let pages = app.store.essentialOffers(spaceId: app.activeSpaceId, typed: typed, limit: Self.offered)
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

  private func add(_ url: String, title: String) {
    close()
    browser.addEssential(url, title: title)
  }
}

extension BrowserModel {
  /// Puts a page on the start page after the Essentials there are, with a message to take it off again.
  func addEssential(_ url: String, title: String) {
    guard let edit = app.store.addEssential(spaceId: app.activeSpaceId, pinId: UUID().uuidString, url: url, title: title) else { return }
    count(.essentialAdded)
    showToast(strings.t("toast.pinned"), actionLabel: strings.t("toast.undo")) { [weak self] in self?.app.undoTabEdit(edit) }
  }
}
