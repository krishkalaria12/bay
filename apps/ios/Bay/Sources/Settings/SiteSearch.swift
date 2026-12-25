import BayCore
import BayDesign
import SwiftUI

/// The sites this space can search from the address bar, each with the address its name stands for.
struct SiteSearchSettings: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var settings: SettingsModel
  @State private var sites: [SearchScope] = []

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      if !sites.isEmpty {
        SettingsCard {
          ForEach(Array(sites.enumerated()), id: \.element.host) { index, site in
            if index > 0 { RowDivider() }
            ActionRow(site.name, testID: "settings-site-\(site.host)", detail: site.host, leading: AnyView(SiteIcon(url: "https://\(site.host)", size: IconSize.control))) {
              settings.sheet = .site(site)
            }
          }
        }
      }
      BayText(strings.t("siteSearch.detail"), variant: .footnote, tone: .muted).padding(.horizontal, Space.lg)
    }
    .onAppear(perform: reload)
    .onChange(of: app.activeSpaceId) { _ in reload() }
    .onChange(of: settings.sheet == nil) { closed in if closed { reload() } }
  }

  private func reload() { sites = app.store.discoveredSites() }
}

/// One site's shortcut: another name for it, or off the list.
struct SiteShortcutSheet: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let site: SearchScope
  let close: () -> Void
  @State private var name = ""
  @State private var invalid = false
  @State private var removing = false

  var body: some View {
    PanelSheet(title: site.host, testID: "settings-site-sheet", words: strings.sheetWords(site.host), onClose: close) {
      TextField(strings.t("siteSearch.name"), text: $name)
        .fieldFont()
        .submitLabel(.done)
        .onSubmit(save)
        .onChange(of: name) { _ in invalid = false }
        .padding(.horizontal, Space.lg)
        .frame(minHeight: Row.height)
        .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .accessibilityIdentifier("settings-site-name")
      if invalid {
        BayText(strings.t("siteSearch.invalid"), variant: .footnote, tone: .danger).padding(.horizontal, Space.lg).padding(.top, Space.sm)
      }
      VStack(spacing: Space.sm) {
        SheetButton(strings.t("siteSearch.rename"), action: save)
          .disabled(name == site.name)
          .opacity(name == site.name ? 0.4 : 1)
          .accessibilityIdentifier("settings-site-save")
        SheetButton(strings.t(removing ? "siteSearch.confirm" : "siteSearch.remove"), tone: .danger) {
          guard removing else { return removing = true }
          app.store.removeSite(host: site.host)
          close()
        }
        .accessibilityIdentifier("settings-site-remove")
        SheetButton(strings.t("siteSearch.cancel"), action: close).accessibilityIdentifier("settings-site-cancel")
      }
      .padding(.top, Space.section)
    }
    .onAppear { name = site.name }
  }

  private func save() {
    if name == site.name || app.store.renameSite(host: site.host, name: name) { close() } else { invalid = true }
  }
}
