import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// Find in page: takes the bar's place, on the keyboard, until Done. The first Next closes the keyboard, so the page can be
/// read.
struct FindBar: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  @FocusState private var focused: Bool
  @State private var outline: BrowserModel.Outline?

  var body: some View {
    let find = browser.find ?? .init()
    let matches = (find.count ?? 0) > 0
    let status =
      find.query.isEmpty || find.count == nil
      ? "" : find.count == 0 ? strings.t("find.noMatches") : strings.t("find.matchCount", ["index": "\(find.index.map { $0 + 1 } ?? 0)", "count": "\(find.count ?? 0)"])
    HStack(spacing: 0) {
      options(find)
      // A closure, not the method itself: Xcode 26's compiler crashes converting a main-actor method to the setter.
      TextField(strings.t("find.placeholder"), text: Binding(get: { browser.find?.query ?? "" }, set: { browser.findChanged($0) }))
        .focused($focused)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.search)
        .onSubmit { browser.findStep(.next) }
        .onFieldEscape(browser.endFind)
        .accessibilityLabel(Text(verbatim: strings.t("find.placeholder")))
        .accessibilityIdentifier("find-input")
      BayText(status, variant: .footnote, tone: .muted)
        .lineLimit(1).minimumScaleFactor(0.8).layoutPriority(1).padding(.horizontal, Space.xs)
        .accessibilityIdentifier("find-count")
      button(.up, id: "find-previous", label: strings.t("find.previous"), disabled: !matches) { step(.previous) }
      button(.down, id: "find-next", label: strings.t("find.next"), disabled: !matches) { step(.next) }
      button(.close, id: "find-done", label: strings.t("find.done"), disabled: false) { browser.endFind() }
    }
    .padding(.horizontal, Space.xxs)
    .frame(height: BarSize.height)
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .bayCapsule()
    .elevation(.floating)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("find-bar")
    .onChange(of: status) { said in
      if !said.isEmpty { UIAccessibility.post(notification: .announcement, argument: said) }
    }
    .onAppear { focused = true }
    .loadOutline(browser, into: $outline)
  }

  private func step(_ direction: FindDirection) {
    focused = false
    browser.findStep(direction)
  }

  private func options(_ find: BrowserModel.FindState) -> some View {
    let active = find.matchCase || find.wholeWords
    return Menu {
      Toggle(isOn: Binding(get: { find.matchCase }, set: { browser.findOptions(matchCase: $0, wholeWords: find.wholeWords) })) {
        Text(verbatim: strings.t("find.matchCase"))
      }
      .accessibilityIdentifier("find-match-case")
      Toggle(isOn: Binding(get: { find.wholeWords }, set: { browser.findOptions(matchCase: find.matchCase, wholeWords: $0) })) {
        Text(verbatim: strings.t("find.wholeWords"))
      }
      .accessibilityIdentifier("find-whole-words")
      if let outline {
        Menu(strings.t("pageMenu.outline")) {
          ForEach(outline.rows.indices, id: \.self) { index in
            let row = outline.rows[index]
            Button(String(repeating: "　", count: max(0, min(row.depth, 5))) + row.label) {
              browser.jumpToHeading(outline, index: index)
            }
            .accessibilityIdentifier("outline-\(index)")
          }
        }
        .accessibilityIdentifier("find-outline")
      }
    } label: {
      BayIconView(.tune, size: 22, color: active ? BayColor.accent : BayColor.muted).frame(width: 44, height: 44)
    }
    .accessibilityLabel(Text(verbatim: strings.t("find.options")))
    .accessibilityAddTraits(active ? .isSelected : [])
    .accessibilityIdentifier("find-options")
  }

  private func button(_ icon: BayIcon, id: String, label: String, disabled: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      BayIconView(icon, size: 22).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .disabled(disabled)
    .opacity(disabled ? 0.35 : 1)
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityIdentifier(id)
  }
}
