import BayCore
import BayDesign
import SwiftUI

/// The link menu offers a one-off destination. Site settings edits the rule without opening a page.
struct SpaceRoutes: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let domain: String
  let back: () -> Void
  let close: () -> Void
  var open: ((String) -> Void)?
  @State private var remember = false
  @State private var saved: [SpaceRoute] = []

  var body: some View {
    let title = strings.t(open == nil ? "routes.title" : "routes.once")
    let exact = saved.first { $0.domain == domain }
    let inherited = saved.filter { domain.hasSuffix("." + $0.domain) }.max { $0.domain.count < $1.domain.count }
    PanelSheet(title: title, testID: "space-routes", words: strings.sheetWords(title), onClose: close, onBack: back) {
      VStack(alignment: .leading, spacing: Space.md) {
        BayText(strings.t(open == nil ? "routes.hint" : "routes.reload", ["domain": domain]), variant: .footnote, tone: .muted)
          .padding(.horizontal, Space.lg)
        if open != nil {
          RowGroup {
            ActionRow(strings.t("routes.remember", ["domain": domain]), testID: "route-remember", toggle: remember) {
              remember.toggle()
            }
          }
        }
        RowGroup {
          if open == nil {
            ActionRow(
              inherited.map { strings.t("routes.inherit", ["domain": $0.domain]) } ?? strings.t("routes.current"),
              testID: "route-current", selected: exact == nil
            ) {
              _ = app.store.setSpaceRoute(domain: domain, spaceId: nil)
              back()
            }
          }
          ForEach(app.spaces, id: \.id) { space in
            if open == nil || space.id != app.spaces.first?.id { RowDivider(afterIcon: false) }
            let name = spaceName(space, strings)
            ActionRow(name, testID: "route-space-\(space.id)", selected: exact?.spaceId == space.id,
                      leading: AnyView(SpaceGlyph(space: space, name: name, size: 24))) {
              if open == nil || remember {
                _ = app.store.setSpaceRoute(domain: domain, spaceId: space.id)
              }
              if let open { open(space.id) } else { back() }
            }
          }
        }
        if open == nil && !saved.isEmpty {
          RowGroup(strings.t("routes.saved")) {
            ForEach(saved, id: \.domain) { rule in
              if rule.domain != saved.first?.domain { RowDivider(afterIcon: false) }
              ActionRow(
                rule.domain, testID: "route-remove-\(rule.domain)", icon: .delete,
                detail: app.spaces.first { $0.id == rule.spaceId }.map { spaceName($0, strings) }
              ) {
                _ = app.store.setSpaceRoute(domain: rule.domain, spaceId: nil)
                saved = app.store.spaceRoutes()
              }
              .accessibilityHint(Text(verbatim: strings.t("routes.remove", ["domain": rule.domain])))
            }
          }
        }
      }
    }
    .onAppear { saved = app.store.spaceRoutes() }
  }
}
