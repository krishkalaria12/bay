import BayCore
import BayDesign
import SwiftUI

/// The bar in the tab view: Private, the spaces, and a new tab where the page's bar has it. In Private the way back has
/// the spaces' place.
struct TabViewBar: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel

  var body: some View {
    let privately = browser.inPrivate
    HStack(spacing: BarSize.gap) {
      PrivateButton(browser: browser)
      Group {
        if privately { BackToSpace(browser: browser) } else { SpacesRow(browser: browser) }
      }
      .frame(maxWidth: .infinity)
      BarButton(.add, label: strings.t(privately ? "bar.newPrivateTab" : "bar.newTab"), tint: privately ? PrivateColor.fill : nil) {
        // A locked Private is opened first, or a tab made in it would hide behind the lock.
        if browser.tabChoicesLocked { browser.unlock() } else { browser.searchNewTab(privately: privately) }
      }
      .accessibilityIdentifier("bar-new-tab")
    }
  }
}
