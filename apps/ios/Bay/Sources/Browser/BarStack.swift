import BayCore
import BayDesign
import SwiftUI

/// Everything that floats at the screen's foot: the bar, or what takes its place, and above it at most the player and
/// one message.
struct BarStack: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @Environment(\.accessibilityReduceMotion) private var reduced

  var body: some View {
    VStack(spacing: Space.sm) {
      if let player = browser.player, !browser.pageTyping {
        MiniPlayer(browser: browser, tab: player.tab, media: player.media)
      }
      message.transition(reduced ? .opacity : .move(edge: .bottom).combined(with: .opacity))
      // The picker's card sits over the bar, which stays: Settings and the page menu are still in reach.
      if let mode = browser.picking, browser.hasPage {
        PickerCard(browser: browser, mode: mode)
      }
      if browser.find != nil, browser.hasPage {
        FindBar(browser: browser)
      } else if browser.overlay == .tabs, browser.tabSelection != nil {
        TabSelectionBar(browser: browser)
      } else if !browser.pageTyping {
        BrowserBar(browser: browser)
          .modifier(BarAway(away: browser.bar.away, stays: browser.barStays, covered: browser.overlay == .search))
          .transition(reduced ? .opacity : .scale(scale: BarAway.small).combined(with: .opacity))
      }
    }
    .frame(maxWidth: BarSize.maxWidth)
    .padding(.horizontal, BarSize.margin)
    .animation(reduced ? Motion.fade : Motion.settle.animation, value: browser.pageTyping)
    .animation(reduced ? Motion.fade : Motion.settle.animation, value: browser.toast?.id)
    // Fullscreen also moves the message and player out of the way.
    .offset(y: browser.fullscreen ? 140 : 0)
    .animation(.easeOut(duration: Motion.settleDuration), value: browser.fullscreen)
  }

  /// One message at a time, the newest thing said first; the others wait until it goes.
  @ViewBuilder private var message: some View {
    if let toast = browser.toast, toast.editor == nil || toast.editor != browser.panel {
      ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id)
    } else if let item = browser.downloadToast {
      DownloadToast(browser: browser, item: item).id(item.id)
    } else if let selection = browser.shownSelection {
      SelectionActions(browser: browser, selection: selection)
    } else if browser.tip == .bar {
      tip(.bar, title: "tip.bar.title", words: "tip.bar.body")
    } else if browser.tip == .blocking {
      tip(.blocking, title: "tip.blocking.title", words: "tip.blocking.body")
    }
  }

  private func tip(_ id: TipId, title: String, words: String) -> some View {
    let done: () -> Void = { app.dispatch(.tipSeen(id: id)) }
    return TipCard(title: strings.t(title), body_: strings.t(words), onDone: done).dragsAway(done)
  }
}

/// The bar going with a scroll: it fades and shrinks in place under the finger, and keeps its room, so what stands
/// above it doesn't move.
private struct BarAway: ViewModifier {
  @ObservedObject var away: SpringValue
  /// Something needs the bar whatever the page does.
  let stays: Bool
  /// Search is over it. Not hidden here would win over being hidden from outside.
  let covered: Bool
  @Environment(\.accessibilityReduceMotion) private var reduced

  /// How small the bar gets on its way out.
  static let small: CGFloat = 0.94

  func body(content: Content) -> some View {
    let gone = stays ? 0 : min(1, max(0, away.value))
    content
      .scaleEffect(reduced ? 1 : 1 - (1 - Self.small) * gone)
      .opacity(1 - gone)
      .allowsHitTesting(gone < 0.5)
      .accessibilityHidden(covered || gone == 1)
  }
}

/// A message the finger can take down and away. One that isn't dragged far comes back.
private struct DragAway: ViewModifier {
  let onDone: () -> Void
  @State private var down: CGFloat = 0

  func body(content: Content) -> some View {
    content
      .offset(y: down)
      .gesture(
        DragGesture(minimumDistance: 8)
          .onChanged { down = max(0, $0.translation.height) }
          .onEnded { value in
            if value.translation.height > 28 || value.predictedEndTranslation.height > 100 {
              onDone()
            } else {
              withAnimation(Motion.settle.animation) { down = 0 }
            }
          })
      .accessibilityAction(.escape, onDone)
  }
}

extension View {
  func dragsAway(_ onDone: @escaping () -> Void) -> some View {
    modifier(DragAway(onDone: onDone))
  }
}
