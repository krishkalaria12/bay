import BayCore
import BayDesign
import SwiftUI

/// Local shortcuts for this space. Always show the actual destination alongside the site's label.
struct SiteSearchSettings: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @State private var sites: [SearchScope] = []
  @State private var editing: String?
  @State private var name = ""
  @State private var invalid = false
  @State private var removing = false

  var body: some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      BayText(strings.t("siteSearch.title"), variant: .headline).accessibilityAddTraits(.isHeader)
      BayText(strings.t("siteSearch.detail"), variant: .footnote, tone: .muted)
      ForEach(sites, id: \.host) { site in
        RowGroup {
          ActionRow(site.name, testID: "settings-site-\(site.host)", detail: site.host, chevron: editing != site.host) {
            editing = editing == site.host ? nil : site.host
            name = site.name
            invalid = false
            removing = false
          }
          if editing == site.host {
            TextField(strings.t("siteSearch.name"), text: $name)
              .padding(.horizontal, Space.lg).padding(.vertical, 12)
              .accessibilityIdentifier("settings-site-name")
              .onChange(of: name) { _ in invalid = false }
            if invalid {
              BayText(strings.t("siteSearch.invalid"), variant: .footnote, tone: .danger)
            }
            ActionRow(strings.t("siteSearch.rename"), testID: "settings-site-save", disabled: name == site.name) {
              if app.store.renameSite(host: site.host, name: name) {
                reload()
              } else {
                invalid = true
              }
            }
            ActionRow(strings.t(removing ? "siteSearch.confirm" : "siteSearch.remove"), testID: "settings-site-remove", destructive: true) {
              if removing {
                app.store.removeSite(host: site.host)
                reload()
              } else {
                removing = true
              }
            }
            ActionRow(strings.t("siteSearch.cancel"), testID: "settings-site-cancel") { editing = nil }
          }
        }
      }
    }
    .onAppear { reload() }
    .onChange(of: app.activeSpaceId) { _ in reload() }
  }

  private func reload() {
    sites = app.store.discoveredSites()
    editing = nil
  }
}
