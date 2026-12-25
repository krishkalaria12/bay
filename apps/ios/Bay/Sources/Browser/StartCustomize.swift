import BayCore
import BayDesign
import SwiftUI

/// What the start page shows: a switch for each of its parts, on a sheet that leaves the page in sight above it.
struct StartCustomize: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  let close: () -> Void

  /// How much of the screen the sheet covers at most.
  static let share: CGFloat = 0.48

  var body: some View {
    let title = strings.t("start.customize")
    PanelSheet(title: title, testID: "start-customize-sheet", words: strings.sheetWords(title), onClose: close) {
      RowGroup {
        ForEach(StartPart.allCases, id: \.self) { part in
          if part != .essentials { RowDivider() }
          ActionRow(strings.t(part.label), testID: "start-show-\(part.rawValue)", icon: part.icon, toggle: app.preferences.startPage.has(part)) {
            toggle(part)
          }
        }
      }
    }
  }

  private func toggle(_ part: StartPart) {
    var parts = app.preferences.startPage
    switch part {
    case .essentials: parts.essentials.toggle()
    case .recent: parts.recent.toggle()
    case .bookmarks: parts.bookmarks.toggle()
    case .devices: parts.devices.toggle()
    }
    Haptics.selection()
    app.dispatch(.preferences(update: PreferencesUpdate(startPage: parts)))
  }
}

extension StartPart {
  fileprivate var icon: BayIcon {
    switch self {
    case .essentials: return .pin
    case .recent: return .history
    case .bookmarks: return .bookmark
    case .devices: return .laptop
    }
  }

  fileprivate var label: String {
    switch self {
    case .essentials: return "settings.start.essentials"
    case .recent: return "settings.start.recent"
    case .bookmarks: return "drawer.title"
    case .devices: return "settings.start.devices"
    }
  }
}
