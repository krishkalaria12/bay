import SwiftUI

/// One of a list where a tap picks: a font, a language, a space, a folder.
public struct Choice: Identifiable {
  public let id: String
  let label: String
  let detail: String?
  let testID: String
  let icon: BayIcon?
  let leading: AnyView?
  let font: Font?
  /// How deep it sits in a tree.
  let depth: Int

  public init(id: String, label: String, detail: String? = nil, testID: String, icon: BayIcon? = nil, leading: AnyView? = nil, font: Font? = nil, depth: Int = 0) {
    self.id = id
    self.label = label
    self.detail = detail
    self.testID = testID
    self.icon = icon
    self.leading = leading
    self.font = font
    self.depth = depth
  }
}

/// The choices on one card, the one made ticked.
public struct ChoiceList: View {
  private let choices: [Choice]
  private let selected: String?
  private let choose: (String) -> Void

  public init(_ choices: [Choice], selected: String?, choose: @escaping (String) -> Void) {
    self.choices = choices
    self.selected = selected
    self.choose = choose
  }

  public var body: some View {
    RowGroup {
      ForEach(choices) { choice in
        if choice.id != choices.first?.id { RowDivider(afterIcon: choice.icon != nil) }
        ActionRow(
          choice.label, testID: choice.testID, icon: choice.icon, detail: choice.detail, font: choice.font, selected: choice.id == selected, leading: choice.leading
        ) { choose(choice.id) }
        .padding(.leading, CGFloat(choice.depth) * Space.lg)
      }
    }
  }
}

/// A sheet, or a page of one, that asks for one choice: what a row with two small arrows opens.
public struct ChoiceSheet: View {
  private let title: String
  private let testID: String
  private let words: SheetWords
  private let choices: [Choice]
  private let selected: String?
  private let note: String?
  /// Why the choice can't be followed here, over the list.
  private let problem: (text: String, testID: String)?
  private let onClose: () -> Void
  private let onBack: (() -> Void)?
  private let choose: (String) -> Void

  public init(
    title: String, testID: String, words: SheetWords, choices: [Choice], selected: String?, note: String? = nil, problem: (text: String, testID: String)? = nil,
    onClose: @escaping () -> Void, onBack: (() -> Void)? = nil, choose: @escaping (String) -> Void
  ) {
    self.title = title
    self.testID = testID
    self.words = words
    self.choices = choices
    self.selected = selected
    self.note = note
    self.problem = problem
    self.onClose = onClose
    self.onBack = onBack
    self.choose = choose
  }

  public var body: some View {
    PanelSheet(title: title, testID: testID, words: words, onClose: onClose, onBack: onBack) {
      if let problem {
        line(problem.text).padding(.bottom, Space.sm).accessibilityIdentifier(problem.testID)
      }
      ChoiceList(choices, selected: selected, choose: choose)
      if let note { line(note).padding(.top, Space.sm) }
    }
  }

  private func line(_ text: String) -> some View {
    BayText(text, variant: .footnote, tone: .muted).padding(.horizontal, Space.lg)
  }
}
