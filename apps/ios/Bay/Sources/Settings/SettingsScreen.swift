import BayCore
import BayDesign
import SwiftUI
import UniformTypeIdentifiers

/// Settings, the whole screen: the index and the pages its rows open, each written by the core. On a wide screen the
/// index stays at the left of the page.
struct SettingsScreen: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var settings: SettingsModel
  @Environment(\.switchWords) private var switchWords

  /// From here on both fit side by side, and how wide the index is then.
  static let wide: CGFloat = 720
  private static let indexWidth: CGFloat = 340
  private static let rowHeight: CGFloat = 56

  var body: some View {
    GeometryReader { area in
      let wide = area.size.width >= Self.wide
      ZStack(alignment: .bottom) {
        BayColor.background.ignoresSafeArea()
        PlainKey(.escape) { if wide || settings.stack.isEmpty { settings.close() } else { settings.stack.removeLast() } }
        if wide {
          HStack(spacing: 0) {
            navigation([.index], closes: true, wide: true).frame(width: Self.indexWidth + area.safeAreaInsets.leading)
            Rectangle().fill(BayColor.hairline).frame(width: 0.5).ignoresSafeArea()
            navigation((settings.stack.isEmpty ? [Self.first] : settings.stack).map(SettingsPlace.page), closes: false, wide: true)
          }
          .ignoresSafeArea()
        } else {
          navigation([.index] + settings.stack.map(SettingsPlace.page), closes: true, wide: false).ignoresSafeArea()
        }
        SettingsToast(browser: settings.browser, onAction: settings.close)
          // Over the search field, where the index has one.
          .padding(.bottom, !wide && settings.stack.isEmpty ? BarSize.height + Space.lg : 0)
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("settings-screen")
    .modifier(SettingsSheets(settings: settings))
    .modifier(PreferenceFiles(settings: settings))
  }

  /// The page beside the index before any is chosen.
  static let first = SettingsPage.general

  private func navigation(_ places: [SettingsPlace], closes: Bool, wide: Bool) -> some View {
    let name = strings.t("settings.title")
    var close: (() -> Void)?
    if closes { close = { settings.close() } }
    return SettingsNavigation(
      places: places, titles: places.map { title($0) }, onClose: close,
      closeLabel: strings.t("sheet.close", ["title": name]), backLabel: strings.t("sheet.back"),
      onPopped: { count in settings.stack = Array(settings.stack.prefix(wide ? count : count - 1)) },
      screen: { place in AnyView(screen(place, wide: wide)) })
  }

  private func title(_ place: SettingsPlace) -> String {
    switch place {
    case .index: return strings.t("settings.title")
    case .page(let page): return settingsPage(page: page, ctx: settings.context).title
    }
  }

  /// Each screen is a controller of its own, which knows nothing of what stands around this view.
  private func screen(_ place: SettingsPlace, wide: Bool) -> some View {
    GeometryReader { area in
      Group {
        switch place {
        case .index: SettingsIndex(settings: settings, wide: wide)
        case .page(let page): SettingsPageScreen(settings: settings, page: page)
        }
      }
      .environment(\.room, area.size)
    }
    .environmentObject(strings)
    .environmentObject(app)
    .environment(\.switchWords, switchWords)
    .environment(\.rowMinHeight, Self.rowHeight)
  }
}

/// A card of rows, which are at least this tall in Settings.
struct SettingsCard<Content: View>: View {
  @ViewBuilder let content: () -> Content

  var body: some View {
    VStack(spacing: 0, content: content)
      .background(BayColor.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
      .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
  }
}

/// The browser's notices (an import finishing, a password copied) while Settings covers the bar they'd sit on. Their
/// actions act on the browser, so one closes Settings first.
private struct SettingsToast: View {
  @ObservedObject var browser: BrowserModel
  let onAction: () -> Void
  @Environment(\.accessibilityReduceMotion) private var reduced

  var body: some View {
    VStack {
      if let toast = browser.toast {
        ToastView(toast: acting(toast), onDone: browser.dismissToast).id(toast.id)
          .transition(reduced ? .opacity : .move(edge: .bottom).combined(with: .opacity))
      }
    }
    .frame(maxWidth: BarSize.maxWidth)
    .padding(.horizontal, BarSize.margin)
    .padding(.bottom, Space.sm)
    .animation(reduced ? Motion.fade : Motion.settle.animation, value: browser.toast?.id)
  }

  private func acting(_ toast: ToastMessage) -> ToastMessage {
    guard let action = toast.action else { return toast }
    return ToastMessage(text: toast.text, actionLabel: toast.actionLabel, action: {
      onAction()
      action()
    }, notice: toast.notice, editor: toast.editor)
  }
}
