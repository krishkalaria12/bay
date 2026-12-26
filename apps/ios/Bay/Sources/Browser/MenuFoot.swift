import BayCore
import BayDesign
import SwiftUI

/// The bar's row, where the bar was: the address stays where it stood, × takes the place of the button that opened the
/// menu, and Back and Reload those of the tabs and the new tab. Forward stands in the address's own capsule, so that it
/// doesn't move when there is no page to go forward to.
struct MenuFoot: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let entries: [PageMenuEntry]
  let act: MenuAct
  /// A hold copied the address, so letting go doesn't open it too.
  @State private var copied = false

  var body: some View {
    HStack(spacing: BarSize.gap) {
      ZStack {
        if let back = entry(.back) {
          button(back, .back, "pageMenu.back") {
            // Back to the list the page was opened from, which comes up in the menu's place.
            if browser.canReturnToFolder { browser.panel = nil }
            browser.goBack()
          }
        }
      }
      .frame(width: BarSize.button, height: BarSize.button)
      HStack(spacing: 0) {
        if let forward = entry(.forward) { button(forward, .forward, "pageMenu.forward", action: browser.goForward) }
        if let address = entry(.address) { self.address(address) }
        if let close = entry(.close) { button(close, .close, "pageMenu.close") { browser.panel = nil } }
      }
      .frame(height: BarSize.button)
      .background(BayColor.fill, in: Capsule())
      if let stop = entry(.stop) {
        button(stop, .close, "pageMenu.stop", action: act(browser.stop))
      } else if let reload = entry(.reload) {
        button(reload, .reload, "pageMenu.reload", action: act(browser.reload))
      }
    }
    .frame(height: BarSize.height)
  }

  private func entry(_ item: PageMenuItem) -> PageMenuEntry? { entries.first { $0.item == item } }

  private func button(_ entry: PageMenuEntry, _ icon: BayIcon, _ label: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      BayIconView(icon, size: IconSize.control, weight: .medium)
        .frame(width: BarSize.button, height: BarSize.button)
        .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .disabled(!entry.enabled)
    .opacity(entry.enabled ? 1 : 0.35)
    .accessibilityLabel(Text(verbatim: strings.t(label)))
    .accessibilityShowsLargeContentViewer { Label(strings.t(label), systemImage: icon.symbol) }
    .accessibilityIdentifier(entry.id)
  }

  /// The address as the bar writes it: a tap edits it, holding it copies it. A screen reader hears all of it.
  private func address(_ entry: PageMenuEntry) -> some View {
    let preferences = app.preferences
    let url = browser.hasPage ? browser.activeUrl : ""
    let address = barAddress(
      url: url, customUrl: preferences.searchEngineId == "custom" ? preferences.customSearchUrl : nil, privately: browser.activeTab?.private == true)
    let copy = act(browser.copyLink)
    return Button {
      if !copied { act(browser.searchFromBar)() }
    } label: {
      AddressFace(address: address, url: url)
    }
    .buttonStyle(.pressFeedback)
    .simultaneousGesture(
      LongPressGesture(minimumDuration: 0.45).onEnded { _ in
        guard !url.isEmpty else { return }
        copied = true
        Haptics.tick()
        copy()
      })
    .accessibilityLabel(Text(verbatim: spoken(address, url)))
    .modifier(CopyAction(label: strings.t("pageMenu.copyLink"), copy: url.isEmpty ? nil : copy))
    .accessibilityIdentifier(entry.id)
  }

  /// What a tap edits, with the whole address, then private and not secure when it's so.
  private func spoken(_ address: BarAddress, _ url: String) -> String {
    let what: String
    if address.text.isEmpty {
      what = strings.t("search.placeholder")
    } else if address.searched {
      what = strings.t("bar.editSearch", ["words": address.text])
    } else {
      what = strings.t("bar.editAddress", ["site": url])
    }
    return [what, address.privately ? strings.t("tabs.private") : nil, address.notSecure ? strings.t("pageMenu.notSecure") : nil, address.searched ? url : nil]
      .compactMap { $0 }.joined(separator: ", ")
  }
}

/// Copying offered to a screen reader, which can't hold the address.
private struct CopyAction: ViewModifier {
  let label: String
  let copy: (() -> Void)?

  @ViewBuilder func body(content: Content) -> some View {
    if let copy { content.accessibilityAction(named: Text(verbatim: label), copy) } else { content }
  }
}
