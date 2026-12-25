import BayCore
import BayDesign
import SwiftUI

// MARK: Lists

/// One of the Library's lists: it scrolls, keeps its place for the next time it's opened, and puts the keyboard away as
/// it's scrolled.
struct LibraryList<Content: View>: View {
  let library: LibraryState
  /// Which list this is, or nil while a search has it, whose place isn't kept.
  let place: String?
  /// A row to bring into view as the list opens.
  var focus: String?
  @ViewBuilder let content: () -> Content

  var body: some View {
    ScrollViewReader { reader in
      ScrollView {
        content()
          .padding(.horizontal, Space.sm)
          .padding(.bottom, Space.lg)
          .background(KeepsPlace(library: library, place: place))
      }
      .onAppear {
        guard let focus else { return }
        DispatchQueue.main.async { reader.scrollTo(focus, anchor: .center) }
      }
      .onChange(of: focus) { row in
        if let row { withAnimation(Motion.settle.animation) { reader.scrollTo(row, anchor: .center) } }
      }
    }
    .modifier(KeyboardFollows())
    .coordinateSpace(name: "library-list")
  }
}

/// Entries by day, each day's heading staying in view until the next one takes its place.
struct LibraryDays<Entry, Row: View>: View {
  @EnvironmentObject private var strings: Strings
  let entries: [Entry]
  let at: (Entry) -> Int64
  let id: KeyPath<Entry, String>
  @ViewBuilder let row: (Entry) -> Row

  var body: some View {
    LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
      ForEach(dayGroups(entries, at: at), id: \.id) { group in
        Section {
          ForEach(group.entries, id: id) { row($0).id($0[keyPath: id]) }
        } header: {
          BayText(strings.t("history.group.\(group.id)"), variant: .footnote, weight: .semibold, tone: .muted)
            .padding(.horizontal, Space.md)
            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
            .background(BayColor.background)
            .accessibilityAddTraits(.isHeader)
        }
      }
    }
  }
}

private struct KeyboardFollows: ViewModifier {
  func body(content: Content) -> some View {
    if #available(iOS 16, *) { content.scrollDismissesKeyboard(.immediately) } else { content }
  }
}

/// Puts a list back where it was left and notes where it goes. SwiftUI can't do either before iOS 17, so this watches
/// the scroll view it sits in, without taking its delegate.
private struct KeepsPlace: UIViewRepresentable {
  let library: LibraryState
  let place: String?

  func makeUIView(context: Context) -> Watch { Watch() }

  func updateUIView(_ view: Watch, context: Context) {
    view.library = library
    view.place = place
  }

  final class Watch: UIView {
    weak var library: LibraryState?
    var place: String?
    private var observation: NSKeyValueObservation?

    override func didMoveToWindow() {
      super.didMoveToWindow()
      observation = nil
      guard window != nil else { return }
      DispatchQueue.main.async { [weak self] in self?.follow() }
    }

    private func follow() {
      var parent = superview
      while let view = parent, !(view is UIScrollView) { parent = view.superview }
      guard window != nil, let scroll = parent as? UIScrollView else { return }
      if let place, let top = library?.places[place], top > 0 {
        scroll.layoutIfNeeded()
        scroll.contentOffset.y = min(top, max(0, scroll.contentSize.height - scroll.bounds.height))
      }
      observation = scroll.observe(\.contentOffset) { [weak self] scroll, _ in
        MainActor.assumeIsolated {
          guard let self, let place = self.place else { return }
          self.library?.places[place] = scroll.contentOffset.y
        }
      }
    }
  }
}

// MARK: Rows

/// How far a row is swiped before letting go removes it, and how far it slides away then.
private let removeDistance: CGFloat = 96
private let removeWidth: CGFloat = 420

/// One row of the Library: its icon, its name and a line under it. A tap opens it, a swipe to the left removes it, and
/// holding it starts picking rows, which taps then add to. Screen readers get removing and picking as its actions.
struct LibraryRow<Icon: View, Extra: View>: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var library: LibraryState
  let id: String
  let title: String
  let detail: String
  let testID: String
  /// Lit because a message led here.
  var lit = false
  /// A tap has nothing to open (a download still coming in).
  var opens = true
  let onOpen: () -> Void
  let onRemove: () -> Void
  @ViewBuilder let icon: () -> Icon
  @ViewBuilder let extra: () -> Extra
  @Environment(\.dynamicTypeSize) private var textSize
  @State private var held = false
  @State private var offset: CGFloat = 0
  /// Whether the drag under way is this row's, once that's known.
  @State private var swipes: Bool?

  var body: some View {
    let picked = library.selected?.contains(id)
    HStack(spacing: Space.md) {
      if let picked { PickMark(picked: picked) }
      icon()
      VStack(alignment: .leading, spacing: 1) {
        BayText(title, variant: .callout).lineLimit(textSize.isAccessibilitySize ? 2 : 1)
        BayText(detail, variant: .footnote, tone: .muted).lineLimit(textSize.isAccessibilitySize ? 2 : 1)
        extra()
      }
      Spacer(minLength: 0)
    }
    .padding(.horizontal, Space.md)
    .padding(.vertical, Space.sm)
    .frame(minHeight: 56)
    .background(
      picked == true || lit ? BayColor.accent.opacity(0.14) : held ? BayColor.fill : .clear,
      in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    )
    .contentShape(Rectangle())
    .offset(x: offset)
    .background(alignment: .trailing) { uncovered }
    .onTapGesture(perform: act)
    .onLongPressGesture(minimumDuration: 0.4) {
      guard library.selected == nil, swipes != true else { return }
      Haptics.tick()
      library.pick(id)
    } onPressingChanged: { held = $0 }
    .simultaneousGesture(swipe, including: library.selected == nil ? .all : .subviews)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: title))
    .accessibilityValue(Text(verbatim: detail))
    .accessibilityAddTraits(picked == true ? [.isButton, .isSelected] : .isButton)
    .accessibilityAction(.default, act)
    .accessibilityAction(named: Text(verbatim: strings.t("drawer.remove")), onRemove)
    .accessibilityAction(named: Text(verbatim: strings.t("tabGroup.select"))) { library.pick(id) }
    .accessibilityIdentifier(testID)
    .animation(Motion.tint, value: held)
    .animation(Motion.tint, value: picked)
  }

  private func act() {
    guard swipes != true else { return }
    if library.selected != nil {
      Haptics.selection()
      library.pick(id)
    } else if opens {
      onOpen()
    }
  }

  /// What a swipe does, in the space the row leaves.
  @ViewBuilder private var uncovered: some View {
    if offset < 0 {
      let counts = offset <= -removeDistance
      HStack(spacing: Space.xs) {
        BayIconView(.delete, size: IconSize.small, color: BayColor.danger)
        BayText(strings.t("drawer.remove"), variant: .subhead, weight: .semibold, tone: .danger).lineLimit(1)
      }
      .padding(.trailing, Space.md)
      .opacity(counts ? 1 : 0.6)
      .opacity(Double(min(1, -offset / (removeDistance * 0.7))))
      .accessibilityHidden(true)
    }
  }

  /// To the left only: up and down is the list's, and to the right puts the Library away.
  private var swipe: some Gesture {
    DragGesture(minimumDistance: 18)
      .onChanged { drag in
        let across = drag.translation.width
        if swipes == nil { swipes = across < 0 && -across > abs(drag.translation.height) }
        guard swipes == true else { return }
        let before = offset <= -removeDistance
        offset = min(0, across)
        if before != (offset <= -removeDistance) { Haptics.tick() }
      }
      .onEnded { drag in
        guard swipes == true else { return swipes = nil }
        // The lift that ends a swipe isn't a tap.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { swipes = nil }
        guard offset < -removeDistance || drag.predictedEndTranslation.width < -removeWidth else {
          return withAnimation(Motion.settle.animation) { offset = 0 }
        }
        Haptics.commit()
        withAnimation(Motion.exit) { offset = -removeWidth }
        DispatchQueue.main.asyncAfter(deadline: .now() + Motion.exitDuration) {
          withAnimation(Motion.settle.animation, onRemove)
          // Undo brings the same row back, in its place.
          offset = 0
        }
      }
  }
}

extension LibraryRow where Extra == EmptyView {
  init(
    library: LibraryState, id: String, title: String, detail: String, testID: String, onOpen: @escaping () -> Void, onRemove: @escaping () -> Void,
    @ViewBuilder icon: @escaping () -> Icon
  ) {
    self.init(
      library: library, id: id, title: title, detail: detail, testID: testID, onOpen: onOpen, onRemove: onRemove, icon: icon, extra: { EmptyView() })
  }
}

/// Whether a row is picked.
struct PickMark: View {
  let picked: Bool

  var body: some View {
    ZStack {
      if picked {
        Circle().fill(BayColor.accentFill)
        BayIconView(.tick, size: IconSize.inline, color: BayColor.accentForeground, weight: .bold)
      } else {
        Circle().strokeBorder(BayColor.switchOff, lineWidth: 1.5)
      }
    }
    .frame(width: 24, height: 24)
    .transition(.move(edge: .leading).combined(with: .opacity))
    .accessibilityHidden(true)
  }
}

/// What an empty list says: that it's empty, how things get there, and a way to start where there is one.
struct LibraryEmpty<Actions: View>: View {
  let icon: BayIcon
  let title: String
  var detail: String?
  let testID: String
  @ViewBuilder let actions: () -> Actions

  var body: some View {
    VStack(spacing: Space.sm) {
      BayIconView(icon, size: 34, color: BayColor.muted).padding(.bottom, Space.xs)
      BayText(title, variant: .headline).multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
      if let detail { BayText(detail, variant: .subhead, tone: .muted).multilineTextAlignment(.center) }
      VStack(spacing: Space.sm) { actions() }.padding(.top, Space.sm)
    }
    .padding(.horizontal, Space.lg)
    .padding(.vertical, 56)
    .frame(maxWidth: .infinity)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier(testID)
  }
}

extension LibraryEmpty where Actions == EmptyView {
  init(icon: BayIcon, title: String, detail: String? = nil, testID: String) {
    self.init(icon: icon, title: title, detail: detail, testID: testID, actions: { EmptyView() })
  }
}

struct NoMatches: View {
  let text: String
  let testID: String

  var body: some View {
    BayText(text, tone: .muted).multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.horizontal, Space.lg).padding(.vertical, Space.xxl)
      .accessibilityIdentifier(testID)
  }
}

// MARK: Days

/// Entries (newest first) in the day groups the core picks by the phone's calendar: Today, Yesterday, This week, Earlier.
func dayGroups<T>(_ entries: [T], at time: (T) -> Int64, now: Date = Date()) -> [(id: DayGroupId, entries: [T])] {
  let calendar = Calendar.current
  let today = calendar.startOfDay(for: now)
  let millis = { (date: Date?) in Int64((date ?? today).timeIntervalSince1970 * 1000) }
  let bounds = DayBounds(
    today: millis(today), yesterday: millis(calendar.date(byAdding: .day, value: -1, to: today)),
    week: millis(calendar.date(byAdding: .day, value: -6, to: today)))
  return groupByDay(times: entries.map(time), bounds: bounds).map { group in
    (group.id, group.entries.map { entries[Int($0)] })
  }
}

/// "14:05" or "2:05 PM", as the language writes a time.
func clockTime(_ millis: Int64, _ locale: String) -> String {
  let formatter = DateFormatter()
  formatter.locale = Locale(identifier: locale)
  formatter.dateStyle = .none
  formatter.timeStyle = .short
  return formatter.string(from: Date(timeIntervalSince1970: TimeInterval(millis) / 1000))
}
