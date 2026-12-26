import SwiftUI

/// A section's heading: small and quiet, stepped in to the rows' inset over a group.
public struct SectionLabel: View {
  private let text: String
  private let inset: Bool

  public init(_ text: String, inset: Bool = false) {
    self.text = text
    self.inset = inset
  }

  public var body: some View {
    BayText(text, variant: .footnote, weight: .semibold, tone: .muted)
      .padding(.top, Space.section)
      .padding(.bottom, Space.sm)
      .padding(.horizontal, inset ? rowInset : 0)
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityAddTraits(.isHeader)
  }
}

/// A row's side padding inside a group, and the space between its icon and its text.
private let rowInset = Space.lg
private let rowGap: CGFloat = 14

/// Rows on one rounded card, split by hairlines.
public struct RowGroup<Content: View>: View {
  private let label: String?
  private let content: Content

  public init(_ label: String? = nil, @ViewBuilder content: () -> Content) {
    self.label = label
    self.content = content()
  }

  public var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      if let label { SectionLabel(label, inset: true) }
      VStack(spacing: 0) { content }
        .background(BayColor.fill)
        .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }
  }
}

/// A hairline between grouped rows, starting where the rows' text does.
public struct RowDivider: View {
  private let afterIcon: Bool

  public init(afterIcon: Bool = true) {
    self.afterIcon = afterIcon
  }

  public var body: some View {
    Rectangle().fill(BayColor.foreground.opacity(0.1)).frame(height: 1 / UIScreen.main.scale)
      .padding(.leading, afterIcon ? rowInset + IconSize.control + rowGap : rowInset)
  }
}

/// One tappable row: an icon (or a tinted square), a label with a detail line, and at its end what a tap does. A chevron
/// goes to a page, two small arrows bring a list of choices, a switch turns, a tick is the choice made; a row with none
/// of them does its thing at once.
public struct ActionRow: View {
  private let label: String
  /// The label's own font: a font's name in that font.
  private let font: Font?
  private let icon: BayIcon?
  private let tint: Color?
  private let detail: String?
  private let detailLines: Int?
  /// A short tag after the label ("Beta").
  private let badge: String?
  private let value: String?
  private let chevron: Bool
  private let choice: Bool
  private let toggle: Bool?
  private let selected: Bool
  private let destructive: Bool
  private let disabled: Bool
  private let progress: RowProgress?
  private let testID: String
  /// Takes the icon's place: another app's initial, say.
  private let leading: AnyView?
  /// Its sides and the space after the icon: a card's by default, a list's own where it sits under list rows.
  private let inset: CGFloat
  private let gap: CGFloat
  private let action: () -> Void
  @Environment(\.dynamicTypeSize) private var sizeCategory
  @Environment(\.switchWords) private var switchWords
  @Environment(\.rowMinHeight) private var minHeight
  @Environment(\.room) private var room

  public init(
    _ label: String, testID: String, icon: BayIcon? = nil, tint: Color? = nil, detail: String? = nil, detailLines: Int? = 2, badge: String? = nil, value: String? = nil,
    font: Font? = nil, chevron: Bool = false, choice: Bool = false, toggle: Bool? = nil, selected: Bool = false, destructive: Bool = false, disabled: Bool = false,
    progress: RowProgress? = nil, leading: AnyView? = nil, inset: CGFloat? = nil, gap: CGFloat? = nil, action: @escaping () -> Void
  ) {
    self.leading = leading
    self.inset = inset ?? rowInset
    self.gap = gap ?? rowGap
    self.label = label
    self.testID = testID
    self.icon = icon
    self.tint = tint
    self.detail = detail
    self.detailLines = detailLines
    self.badge = badge
    self.value = value
    self.font = font
    self.chevron = chevron
    self.choice = choice
    self.toggle = toggle
    self.selected = selected
    self.destructive = destructive
    self.disabled = disabled
    self.progress = progress
    self.action = action
  }

  public var body: some View {
    Button {
      if toggle != nil { Haptics.selection() }
      action()
    } label: {
      HStack(spacing: gap) {
        if let leading {
          leading
        } else if let icon, let tint {
          RowTile(icon, tint: tint)
        } else if let icon {
          BayIconView(icon, size: IconSize.control, color: destructive ? BayColor.danger : BayColor.foreground)
        }
        VStack(alignment: .leading, spacing: 1) {
          HStack(spacing: Space.sm) {
            if let font {
              Text(verbatim: label).font(font).foregroundColor(BayColor.foreground).lineLimit(1)
            } else {
              BayText(label, tone: destructive ? .danger : .default)
            }
            if let badge {
              BayText(badge, variant: .caption, weight: .semibold, tone: .muted)
                .padding(.horizontal, Space.sm)
                .padding(.vertical, 2)
                .background(BayColor.fill, in: Capsule())
            }
          }
          // At the largest text sizes the value goes under the name, which would have no room beside it.
          if let value, stacksValue { BayText(value, variant: .subhead, tone: .muted).accessibilityIdentifier("\(testID)-value") }
          if let detail { BayText(detail, variant: .subhead, tone: .muted).lineLimit(detailLines) }
        }
        Spacer(minLength: 0)
        // Drawn again over the row, where tests can read it; this copy only holds its place.
        if let value, !stacksValue { valueText(value).hidden() }
        trailing
      }
      .padding(.horizontal, inset)
      .padding(.vertical, Space.md)
      .frame(minHeight: minHeight)
      .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .disabled(disabled)
    .opacity(disabled ? 0.4 : 1)
    .accessibilityLabel(Text(verbatim: [label, badge].compactMap { $0 }.joined(separator: ", ")))
    .accessibilityValue(Text(verbatim: [toggle.map { $0 ? switchWords.on : switchWords.off }, value, detail].compactMap { $0 }.joined(separator: ", ")))
    .accessibilityAddTraits(selected ? .isSelected : [])
    .switchTrait(toggle != nil)
    .accessibilityIdentifier(testID)
    .overlay(alignment: .trailing) {
      // A button reads as one element, so the value it shows is its own element here, with its own identifier.
      if let value, !stacksValue {
        HStack(spacing: gap) {
          valueText(value).accessibilityIdentifier("\(testID)-value")
          trailing.hidden()
        }
        .padding(.horizontal, inset)
        .opacity(disabled ? 0.4 : 1)
        .allowsHitTesting(false)
      }
    }
  }

  private var stacksValue: Bool { sizeCategory.isAccessibilitySize }

  /// Beside the label, at most two fifths of the row and on up to two lines, as Android has it: at its full width a
  /// long value ("Same as all websites (Original font)") squeezed the label into a letter a line.
  private func valueText(_ value: String) -> some View {
    BayText(value, variant: .subhead, tone: .muted)
      .lineLimit(2)
      .multilineTextAlignment(.trailing)
      .fixedSize(horizontal: false, vertical: true)
      // No wider than its words: a frame that only sets a limit takes all of it, and the label wraps for nothing.
      .frame(maxWidth: min(min(room.width, BarSize.maxWidth) * 0.4, TextVariant.subhead.width(of: value, sizeCategory)), alignment: .trailing)
  }

  @ViewBuilder private var trailing: some View {
    if chevron { BayIconView(.chevron, size: IconSize.small, color: BayColor.muted) }
    if choice { BayIconView(.unfold, size: IconSize.small, color: BayColor.muted) }
    if let toggle { BayToggle(isOn: toggle) }
    switch progress {
    case .busy: ProgressView().frame(width: IconSize.row, height: IconSize.row)
    case .done: BayIconView(.tick, size: IconSize.row, color: BayColor.success)
    case .failed: BayIconView(.error, size: IconSize.row, color: BayColor.danger)
    case nil: EmptyView()
    }
    if selected { BayIconView(.tick, size: IconSize.row, color: BayColor.accent) }
  }
}

/// How the work a row started is going, shown at its end.
public enum RowProgress: Sendable { case busy, done, failed }

extension EnvironmentValues {
  /// A narrow phone's, for rows whose screen doesn't say.
  private struct Room: EnvironmentKey { static let defaultValue = CGSize(width: 375, height: 667) }

  /// How much the screen, the window or the side of one that this stands in has.
  public var room: CGSize {
    get { self[Room.self] }
    set { self[Room.self] = newValue }
  }

  private struct RowMinHeight: EnvironmentKey { static let defaultValue = Row.height }

  /// The least height of the rows inside: Settings gives its own a little more room than a sheet's.
  public var rowMinHeight: CGFloat {
    get { self[RowMinHeight.self] }
    set { self[RowMinHeight.self] = newValue }
  }
}

/// A row's icon in white on its own colour.
public struct RowTile: View {
  private let icon: BayIcon
  private let tint: Color

  public init(_ icon: BayIcon, tint: Color) {
    self.icon = icon
    self.tint = tint
  }

  public var body: some View {
    BayIconView(icon, size: IconSize.small, color: .white)
      .frame(width: 29, height: 29)
      .background(tint, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
  }
}

/// A row that is no button itself, with a control of its own at the end.
public struct ControlRow<Control: View>: View {
  private let label: String
  private let icon: BayIcon
  private let tint: Color?
  private let control: Control

  public init(_ label: String, icon: BayIcon, tint: Color? = nil, @ViewBuilder control: () -> Control) {
    self.label = label
    self.icon = icon
    self.tint = tint
    self.control = control()
  }

  public var body: some View {
    HStack(spacing: rowGap) {
      if let tint { RowTile(icon, tint: tint) } else { BayIconView(icon, size: IconSize.control) }
      BayText(label).lineLimit(2)
      Spacer(minLength: 0)
      control
    }
    .padding(.leading, rowInset)
    .padding(.trailing, Space.sm)
    .padding(.vertical, Space.xs)
    .frame(minHeight: Row.height)
  }
}
