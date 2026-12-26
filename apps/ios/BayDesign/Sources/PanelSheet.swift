import SwiftUI

/// The words a sheet's chrome needs, in the app's language (the design system has no catalog of its own).
public struct SheetWords: Sendable {
  public let close: String
  public let back: String
  public let selected: String

  public init(close: String, back: String, selected: String) {
    self.close = close
    self.back = back
    self.selected = selected
  }
}

/// One page of a sheet: a small title centred at the top, the page's own round buttons on the right, and the rows below,
/// scrolling when they're taller than the sheet. A page behind another has its title at the foot instead, beside the
/// round button that goes back, where the thumb is; a foot of the page's own takes the title's place altogether. There's
/// no close button: a sheet closes by a tap outside it, a drag down, or VoiceOver's escape.
public struct PanelSheet<Content: View, Accessory: View>: View {
  private let title: String
  private let testID: String
  private let words: SheetWords
  private let onClose: () -> Void
  private let onBack: (() -> Void)?
  private let header: AnyView?
  private let foot: AnyView?
  private let accessory: Accessory
  private let content: Content
  @Environment(\.sheetModel) private var sheet
  @Environment(\.sheetFootPadding) private var footPadding
  /// Tells this page's height from that of one sliding away beside it.
  @State private var page = UUID()
  @State private var heights = Heights()

  /// How tall each part is, so the sheet can stand as tall as all of them.
  private struct Heights: Equatable {
    var top: CGFloat = 0, rows: CGFloat = 0, foot: CGFloat = 0
    var sum: CGFloat { rows > 0 ? top + rows + foot : 0 }
  }

  /// `header` stands at the top in the title's place (a tab's icon and name, say). `foot` stands where the bar was, its
  /// row as wide as the bar's, so what is in both doesn't move as the sheet comes and goes.
  public init(
    title: String, testID: String, words: SheetWords, onClose: @escaping () -> Void, onBack: (() -> Void)? = nil,
    header: AnyView? = nil, foot: AnyView? = nil, @ViewBuilder accessory: () -> Accessory = { EmptyView() }, @ViewBuilder content: () -> Content
  ) {
    self.title = title
    self.testID = testID
    self.words = words
    self.onClose = onClose
    self.onBack = onBack
    self.header = header
    self.foot = foot
    self.accessory = accessory()
    self.content = content()
  }

  public var body: some View {
    VStack(spacing: 0) {
      VStack(spacing: 0) {
        grabber
        if header != nil || (onBack == nil && foot == nil) { head.padding(.horizontal, Space.gutter).padding(.bottom, Space.md) }
      }
      .readHeight { heights.top = $0 }
      ScrollView {
        VStack(alignment: .leading, spacing: 0) { content }
          .padding(.horizontal, Space.gutter)
          .padding(.bottom, onBack == nil && foot == nil ? Space.gutter + Space.md : Space.sm)
          .readHeight { heights.rows = $0 }
      }
      if let foot {
        foot
          .padding(.horizontal, BarSize.margin - SheetModel.margin)
          .padding(.top, Space.sm)
          .padding(.bottom, footPadding)
          .readHeight { heights.foot = $0 }
      } else if let onBack {
        titled(onBack).readHeight { heights.foot = $0 }
      }
    }
    .onAppear { sheet?.pageAppeared(page, height: heights.sum, closeLabel: words.close) }
    .onChange(of: heights) { sheet?.pageHeight(page, $0.sum) }
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier(testID)
  }

  /// A tap on it opens the sheet all the way, or puts it back, for whoever can't drag it.
  private var grabber: some View {
    Capsule().fill(BayColor.muted.opacity(0.5)).frame(width: 36, height: 5)
      .frame(maxWidth: .infinity, minHeight: 22)
      .contentShape(Rectangle())
      .onTapGesture { sheet?.toggleExpanded() }
      .accessibilityHidden(true)
  }

  @ViewBuilder private var head: some View {
    if let header {
      HStack(alignment: .top, spacing: Space.md) {
        header.frame(maxWidth: .infinity, alignment: .leading)
        accessory
      }
    } else {
      ZStack {
        name.padding(.horizontal, 52)
        HStack(spacing: Space.sm) {
          Spacer(minLength: 0)
          accessory
        }
      }
      .frame(minHeight: 36)
    }
  }

  private func titled(_ onBack: @escaping () -> Void) -> some View {
    ZStack {
      name.padding(.horizontal, BarSize.button + Space.sm)
      HStack(spacing: Space.sm) {
        Button(action: onBack) {
          BayIconView(.back, size: IconSize.control)
            .frame(width: BarSize.button, height: BarSize.button)
            .background(BayColor.fill, in: Circle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: words.back))
        .accessibilityIdentifier("\(testID)-back")
        Spacer(minLength: 0)
        accessory
      }
    }
    .frame(minHeight: BarSize.height)
    .padding(.horizontal, Space.gutter)
    .padding(.top, Space.sm)
    .padding(.bottom, footPadding)
  }

  private var name: some View {
    BayText(title, variant: .headline, weight: .semibold).lineLimit(1).minimumScaleFactor(0.8)
      .accessibilityAddTraits(.isHeader)
  }
}

/// The pages of one sheet. A page further in slides in from the right as the one before it leaves to the left, both the
/// same way back; the sheet grows or shrinks to the new page meanwhile.
public struct SheetLevels<Level: Hashable, Page: View>: View {
  private let level: Level
  private let depth: Int
  private let page: Page
  @State private var way = SlideWay()
  @Environment(\.accessibilityReduceMotion) private var reduced

  /// `depth` counts the steps from the sheet's first page.
  public init(_ level: Level, depth: Int, @ViewBuilder page: () -> Page) {
    self.level = level
    self.depth = depth
    self.page = page()
  }

  public var body: some View {
    let _ = way.go(to: depth)
    ZStack(alignment: .top) {
      page.id(level)
        .transition(
          reduced
            ? .opacity
            : .asymmetric(
              insertion: .modifier(active: SheetSlide(way: way, entering: true, away: 1), identity: SheetSlide(way: way, entering: true, away: 0)),
              removal: .modifier(active: SheetSlide(way: way, entering: false, away: 1), identity: SheetSlide(way: way, entering: false, away: 0))))
    }
    .animation(reduced ? Motion.fade : Motion.snap.animation, value: level)
  }
}

/// Which way the last step went, read as the pages move: the one leaving was drawn before anyone knew.
private final class SlideWay {
  private var depth: Int?
  private(set) var forward = true

  func go(to next: Int) {
    if let depth, depth != next { forward = next > depth }
    depth = next
  }
}

private struct SheetSlide: ViewModifier, Animatable {
  let way: SlideWay
  let entering: Bool
  nonisolated var away: CGFloat
  @Environment(\.room) private var room

  nonisolated var animatableData: CGFloat {
    get { away }
    set { away = newValue }
  }

  func body(content: Content) -> some View {
    let side: CGFloat = way.forward == entering ? 1 : -1
    content.offset(x: side * away * min(room.width, SheetModel.maxWidth))
  }
}

extension View {
  /// Says how tall the view is, at first and whenever that changes.
  func readHeight(_ read: @escaping (CGFloat) -> Void) -> some View {
    background(
      GeometryReader { area in
        Color.clear
          .onAppear { read(area.size.height) }
          .onChange(of: area.size.height, perform: read)
      })
  }
}

/// A round button in a sheet's header: close, back, or one of the sheet's own.
public struct SheetIconButton: View {
  public enum Tone: Sendable { case `default`, muted }
  private let icon: BayIcon
  private let label: String
  private let tone: Tone
  private let disabled: Bool
  private let action: () -> Void

  public init(_ icon: BayIcon, label: String, tone: Tone = .muted, disabled: Bool = false, action: @escaping () -> Void) {
    self.icon = icon
    self.label = label
    self.tone = tone
    self.disabled = disabled
    self.action = action
  }

  public var body: some View {
    Button(action: action) {
      BayIconView(icon, size: IconSize.small, color: tone == .muted ? BayColor.muted : BayColor.foreground)
        .frame(width: 36, height: 36)
        .background(BayColor.fill, in: Circle())
    }
    .buttonStyle(.pressFeedback)
    .disabled(disabled)
    .opacity(disabled ? 0.4 : 1)
    .accessibilityLabel(Text(verbatim: label))
  }
}
