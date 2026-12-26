import BayCore
import BayDesign
import SwiftUI
import UIKit

/// The words in search's field: what's typed, the site they search, and whether they may be completed.
struct SearchWords: Equatable {
  /// The address the field opened with; empty for a new search.
  var address = ""
  var text = ""
  /// The site the field searches, shown as a chip at its start.
  var scope: SearchScope?
  /// No inline completion over an address opened to edit, or straight after deleting.
  var suppressed = false

  init(_ session: SearchSession) {
    address = session.address
    text = session.address.isEmpty ? session.draft : session.address
    suppressed = !text.isEmpty
  }

  /// The field still holds the page's address it opened with.
  var untouched: Bool { !address.isEmpty && text == address && scope == nil }
}

/// Search's field: the chip of the site it searches or an icon, the words with their completion, and at its end clear,
/// voice and the glasses.
struct SearchField: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.dynamicTypeSize) private var typeSize
  let session: SearchSession
  @Binding var words: SearchWords
  let completion: String
  /// The chip has just arrived: the field shows the site's colour in full for a moment.
  let flash: Bool
  let listening: Bool
  let focused: FocusState<Bool>.Binding
  let onLeaveSite: () -> Void
  let onListen: () -> Void
  let onPrivate: () -> Void
  let onSubmit: () -> Void

  /// The mark before the words while the chip shows.
  private static let chipMark = "\u{200B}"

  private var privately: Bool { session.privately }
  private var text: Color { privately ? PrivateColor.ink : BayColor.foreground }
  private var secondary: Color { privately ? PrivateColor.muted : BayColor.muted }
  private var colors: ScopeColors? { ScopeColors(hex: words.scope?.color) }

  var body: some View {
    HStack(spacing: 0) {
      if let scope = words.scope {
        chip(scope).transition(.scale(scale: 0.6).combined(with: .opacity))
      } else {
        // Where the bar's address has it, so the pill's icon stays in place as it grows.
        icon.frame(width: IconSize.row).padding(.leading, Space.md)
      }
      input.padding(.leading, Space.sm)
      // Clears the words first, then the chip.
      if !words.text.isEmpty || words.scope != nil {
        button(.close, label: strings.t("search.clear"), color: secondary, size: IconSize.row) {
          if words.text.isEmpty { onLeaveSite() } else { clear() }
        }
        .accessibilityIdentifier("clear-address")
      }
      button(.mic, label: strings.t(listening ? "search.listening" : "search.voice"), color: listening ? text : secondary, action: onListen)
        .disabled(listening)
        .accessibilityIdentifier("voice-search")
      button(.private, label: strings.t("search.private"), color: privately ? text : secondary, action: onPrivate)
        .accessibilityAddTraits(privately ? .isSelected : [])
        .accessibilityIdentifier("private-toggle")
    }
    .frame(height: BarSize.button)
    .background(fill, in: Capsule())
  }

  /// The page's own icon while its address is untouched, as the bar shows it; then what a search has.
  @ViewBuilder private var icon: some View {
    if words.untouched {
      AddressIcon(address: address, url: session.address)
    } else {
      BayIconView(.search, size: IconSize.row, color: secondary)
    }
  }

  private var address: BarAddress {
    let preferences = app.preferences
    return barAddress(
      url: session.address, customUrl: preferences.searchEngineId == "custom" ? preferences.customSearchUrl : nil, privately: privately)
  }

  /// Where going somewhere from here ends up: this tab, a new one, or a private one.
  private var placeholder: String {
    if let scope = words.scope { return strings.t("search.withEngine", ["engine": scope.name]) }
    guard session.address.isEmpty else { return strings.t("search.placeholder") }
    if privately { return strings.t("search.inPrivateTab") }
    return strings.t(session.inNewTab ? "search.inNewTab" : "search.placeholder")
  }

  /// Follows the phone's text, up to where an address would no longer fit beside the buttons.
  private var font: Font {
    .system(size: min(TextVariant.headline.scaledSize(typeSize), TextVariant.headline.size * BarSize.textMaxScale))
  }

  private var input: some View {
    ZStack(alignment: .leading) {
      if !completion.isEmpty {
        Text(completed)
          .font(font)
          .lineLimit(1)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
          .accessibilityIdentifier("address-completion")
      }
      // The field holds an invisible mark before the words while the chip shows, the placeholder drawn over it: a
      // backspace with no words deletes the mark, which SwiftUI's field reports, and gives the chip back.
      if words.scope != nil, words.text.isEmpty {
        Text(verbatim: placeholder)
          .font(font)
          .foregroundColor(Color(UIColor.placeholderText))
          .lineLimit(1)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
      }
      TextField(words.scope == nil ? placeholder : "", text: marked)
        .font(font)
        .foregroundColor(text)
        .keyboardType(.webSearch)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.go)
        .focused(focused)
        .onSubmit(onSubmit)
        .accessibilityLabel(Text(verbatim: placeholder))
        .accessibilityIdentifier("address-input")
        // An address opens selected, so typing replaces it.
        .onReceive(NotificationCenter.default.publisher(for: UITextField.textDidBeginEditingNotification)) { note in
          guard words.untouched, let field = note.object as? UITextField else { return }
          DispatchQueue.main.async { field.selectAll(nil) }
        }
    }
  }

  /// The field's text: the words, after the chip's mark while there is a chip. A field emptied of the mark too (a
  /// backspace with nothing typed) leaves the site.
  private var marked: Binding<String> {
    Binding(
      get: { words.scope == nil ? words.text : Self.chipMark + words.text },
      set: { next in
        if words.scope != nil, next.isEmpty {
          onLeaveSite()
          return
        }
        let typed = next.replacingOccurrences(of: Self.chipMark, with: "")
        guard typed != words.text else { return }
        // Deleting shows what's left without completing it again.
        words.suppressed = typed.count < words.text.count
        words.text = typed
      })
  }

  private func clear() {
    words.suppressed = true
    words.text = ""
    focused.wrappedValue = true
  }

  /// The site's chip at the field's start; tapping it goes back to searching everything.
  private func chip(_ scope: SearchScope) -> some View {
    // A light chip (or none) gets an edge, so it shows on a light field.
    let edged = colors?.light ?? true
    return Button(action: onLeaveSite) {
      HStack(spacing: 6) {
        SiteIcon(url: scope.home, size: IconSize.small, bare: true)
        Text(verbatim: scope.name).font(.system(size: 15, weight: .semibold)).lineLimit(1)
      }
      .foregroundColor(colors?.ink ?? text)
      .padding(.leading, Space.sm)
      .padding(.trailing, Space.md)
      .frame(height: 32)
      .background(colors?.fill ?? (privately ? PrivateColor.fill : BayColor.background), in: Capsule())
      .overlay { if edged { Capsule().stroke(BayColor.hairline, lineWidth: 1) } }
    }
    .buttonStyle(.plain)
    .padding(.leading, Space.sm)
    .accessibilityLabel(Text(verbatim: strings.t("search.leaveSite", ["name": scope.name])))
    .accessibilityIdentifier("scope-chip")
  }

  /// The field's background: the site's colour, in full as the chip arrives, then a light wash of it.
  private var fill: Color {
    if let colors { return colors.fill.opacity(flash ? 0.85 : 0.2) }
    return privately ? PrivateColor.fill : BayColor.fill
  }

  /// The typed text (invisible, under the field's own) and the completion after it, tinted as selected text is.
  private var completed: AttributedString {
    var typed = AttributedString(words.text)
    typed.foregroundColor = .clear
    var rest = AttributedString(completion)
    rest.foregroundColor = text
    rest.backgroundColor = privately ? PrivateColor.muted.opacity(0.3) : BayColor.accent.opacity(0.22)
    return typed + rest
  }

  private func button(_ icon: BayIcon, label: String, color: Color, size: CGFloat = IconSize.control, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      BayIconView(icon, size: size, color: color).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(verbatim: label))
  }
}
