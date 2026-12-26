import BayCore
import BayDesign
import SwiftUI

/// What the Library holds, in the order of the buttons at its foot.
enum LibraryPart: String, CaseIterable {
  case bookmarks, history, downloads, archive

  var icon: BayIcon {
    switch self {
    case .bookmarks: return .bookmark
    case .history: return .history
    case .downloads: return .download
    case .archive: return .archive
    }
  }

  /// Its name, under its button and over its list.
  var title: String {
    switch self {
    case .bookmarks: return "drawer.title"
    case .history: return "history.title"
    case .downloads: return "downloads.title"
    case .archive: return "archive.title"
    }
  }

  var searchHint: String { "\(rawValue).search" }
}

/// What the Library shows and where it was left: it opens again on the same folders, at the same place in each list.
@MainActor
final class LibraryState: ObservableObject {
  @Published var part: LibraryPart = .bookmarks {
    didSet {
      guard part != oldValue else { return }
      query = ""
      selected = nil
    }
  }
  @Published var query = ""
  /// The rows picked, once holding one has started that.
  @Published var selected: Set<String>?
  /// The folders open in each space's bookmarks.
  @Published var folders: [String: Set<String>] = [:]
  /// The bookmark being renamed where it sits.
  @Published var renaming: String?
  /// How far down each list was, by part and space.
  var places: [String: CGFloat] = [:]

  var needle: String { query.trimmingCharacters(in: .whitespaces) }

  /// Starts picking rows with this one, or picks it or lets it go.
  func pick(_ id: String) {
    var picked = selected ?? []
    if picked.remove(id) == nil { picked.insert(id) }
    selected = picked
  }

  /// Ready for another look: no search, nothing picked.
  func rest() {
    query = ""
    selected = nil
    renaming = nil
  }
}

/// The Library: a panel the height of the screen sliding out over the page from the right, a sliver of the page still
/// showing at its left. The spaces are in a row at its top; its foot has a search and a button for each part, where the
/// thumb is. Dragging it right, a tap on the sliver, or VoiceOver's escape puts it away.
struct LibraryDrawer: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  /// How far a finger has it on its way out.
  @State private var slide = SpringValue()
  @Environment(\.accessibilityReduceMotion) private var reduced

  /// How much of the screen the panel covers, and the most it does on a wide one.
  private static let share: CGFloat = 0.86
  private static let maxWidth: CGFloat = 420

  var body: some View {
    GeometryReader { area in
      let width = min(area.size.width * Self.share, Self.maxWidth)
      ZStack(alignment: .trailing) {
        if browser.drawerOpen {
          Paint.overPicture
            .modifier(DrawerSlide(slide: slide, width: width, dims: true))
            .transition(.opacity)
          Color.clear
            .frame(width: area.size.width - width)
            .contentShape(Rectangle())
            .onTapGesture(perform: browser.closeDrawer)
            .accessibilityElement()
            .accessibilityLabel(Text(verbatim: strings.t("library.close")))
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("drawer-close")
            .frame(maxWidth: .infinity, alignment: .leading)
            .transition(.opacity)
          LibraryPanel(browser: browser, library: browser.library, slide: slide, width: width, safeBottom: area.safeAreaInsets.bottom)
            .padding(.top, area.safeAreaInsets.top)
            .frame(width: width)
            .modifier(DrawerSlide(slide: slide, width: width, dims: false))
            .transition(reduced ? .opacity : .move(edge: .trailing))
        }
      }
      .ignoresSafeArea()
      .animation(reduced ? Motion.fade : Motion.settle.animation, value: browser.drawerOpen)
    }
    .onChange(of: browser.drawerOpen) { open in
      if open { slide.set(0) }
    }
  }
}

/// The panel under the finger, or the dark behind it, which lifts as the panel goes.
private struct DrawerSlide: ViewModifier {
  @ObservedObject var slide: SpringValue
  let width: CGFloat
  let dims: Bool

  func body(content: Content) -> some View {
    content
      .offset(x: dims ? 0 : slide.value)
      .opacity(dims ? 1 - Double(min(1, slide.value / width)) : 1)
  }
}

private struct LibraryPanel: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @ObservedObject var library: LibraryState
  let slide: SpringValue
  let width: CGFloat
  /// The home indicator's room, or the keyboard's while it's up.
  let safeBottom: CGFloat
  @FocusState private var searching: Bool
  @Environment(\.accessibilityReduceMotion) private var reduced

  var body: some View {
    let space = app.spaces.first { $0.id == app.activeSpaceId }
    let corner = RoundedCornerShape(radius: Radius.panel, corners: [.topLeft])
    VStack(alignment: .leading, spacing: 0) {
      VStack(alignment: .leading, spacing: Space.xs) {
        if app.spaces.count > 1 {
          SpaceChips(spaces: app.spaces, chosen: app.activeSpaceId, inset: Space.lg) { browser.switchSpace($0, announce: false) }
        }
        LibraryHead(browser: browser, library: library)
      }
      .padding(.top, Space.md)
      // The space's color ends with the head: the days' own headings below are solid and would show against it.
      .background(
        LinearGradient(colors: [space.map { spaceColor($0.color).opacity(0.22) } ?? .clear, .clear], startPoint: .top, endPoint: .bottom)
          .animation(Motion.tint, value: app.activeSpaceId)
          .clipShape(corner))
      Group {
        switch library.part {
        case .bookmarks: LibraryBookmarks(browser: browser, library: library)
        case .history: LibraryHistory(browser: browser, library: library)
        case .downloads: LibraryDownloads(browser: browser, library: library)
        case .archive: LibraryArchive(browser: browser, library: library)
        }
      }
      .id("\(library.part)-\(app.activeSpaceId)")
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .contentShape(Rectangle())
      .modifier(DrawerPull(slide: slide, width: width, close: browser.closeDrawer))
      foot.modifier(DrawerPull(slide: slide, width: width, close: browser.closeDrawer))
    }
    .background(BayColor.background.clipShape(corner))
    .accessibilityElement(children: .contain)
    .accessibilityAddTraits(.isModal)
    .accessibilityLabel(Text(verbatim: strings.t("library.title")))
    .accessibilityAction(.escape, browser.closeDrawer)
    .accessibilityIdentifier("library")
    .onChange(of: app.activeSpaceId) { _ in library.rest() }
    .onDisappear { library.rest() }
  }

  /// The message with its Undo, then the search and the parts, or what can be done with the rows picked.
  private var foot: some View {
    VStack(spacing: Space.sm) {
      if let toast = browser.toast {
        ToastView(toast: toast, onDone: browser.dismissToast).id(toast.id)
          .transition(reduced ? .opacity : .move(edge: .bottom).combined(with: .opacity))
      }
      if library.selected != nil {
        LibraryActions(browser: browser, library: library)
      } else {
        HStack(spacing: Space.sm) {
          searchField
          if library.part == .bookmarks, browser.hasPage, !searching { saveButton }
        }
        if !searching { LibraryParts(library: library) }
      }
    }
    .padding(.horizontal, Space.md)
    .padding(.top, Space.sm)
    .padding(.bottom, searching ? safeBottom + Space.sm : max(safeBottom, Space.sm))
    .overlay(alignment: .top) { Rectangle().fill(BayColor.hairline).frame(height: 0.5) }
    .animation(reduced ? Motion.fade : Motion.settle.animation, value: browser.toast?.id)
    .animation(reduced ? Motion.fade : Motion.snap.animation, value: library.selected == nil)
  }

  private var searchField: some View {
    HStack(spacing: Space.sm) {
      BayIconView(.search, size: IconSize.small, color: BayColor.muted)
      TextField(strings.t(library.part.searchHint), text: $library.query)
        .fieldFont()
        .focused($searching)
        .onFieldEscape(browser.closeDrawer)
        .textInputAutocapitalization(.never)
        .disableAutocorrection(true)
        .submitLabel(.done)
        .accessibilityIdentifier("library-search")
      if searching || !library.query.isEmpty {
        Button {
          library.query = ""
          searching = false
        } label: {
          BayIconView(.close, size: IconSize.small, color: BayColor.muted).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("search.clear")))
        .accessibilityIdentifier("library-search-clear")
      }
    }
    .padding(.leading, Space.lg)
    .padding(.trailing, searching || !library.query.isEmpty ? 0 : Space.lg)
    .frame(minHeight: BarSize.target)
    .background(BayColor.fill, in: Capsule())
  }

  /// Saves the page showing here.
  private var saveButton: some View {
    Button {
      browser.closeDrawer()
      browser.panel = .save
    } label: {
      BayIconView(.add, size: IconSize.control).frame(width: BarSize.target, height: BarSize.target).background(BayColor.fill, in: Circle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: strings.t("drawer.saveHere")))
    .accessibilityIdentifier("drawer-add")
  }
}

/// The Library's four parts, each its icon over its name.
private struct LibraryParts: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var library: LibraryState

  var body: some View {
    HStack(spacing: 0) {
      ForEach(LibraryPart.allCases, id: \.self) { part in
        let shown = part == library.part
        Button { library.part = part } label: {
          VStack(spacing: Space.xxs) {
            BayIconView(part.icon, size: IconSize.control, color: shown ? BayColor.accent : BayColor.muted, weight: shown ? .semibold : .regular)
              .frame(height: 26)
            BayText(strings.t(part.title), variant: .caption, tone: shown ? .accent : .muted).lineLimit(1).minimumScaleFactor(0.7)
          }
          .frame(maxWidth: .infinity, minHeight: 52)
          .contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityAddTraits(shown ? .isSelected : [])
        .accessibilityIdentifier("library-\(part.rawValue)")
        .accessibilityShowsLargeContentViewer {
          Image(systemName: part.icon.symbol)
          Text(verbatim: strings.t(part.title))
        }
      }
    }
    // Four names side by side have no room to grow, so holding one shows it large, as the phone's own bars do.
    .dynamicTypeSize(...DynamicTypeSize.xLarge)
    .accessibilityElement(children: .contain)
  }
}

/// The name of the list, with what clears it at the end; while rows are picked, how many, and the way out.
private struct LibraryHead: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  @ObservedObject var library: LibraryState

  var body: some View {
    HStack(spacing: Space.xs) {
      if let selected = library.selected {
        Button { library.selected = nil } label: {
          BayIconView(.close, size: IconSize.control).frame(width: BarSize.target, height: BarSize.target).contentShape(Rectangle())
        }
        .buttonStyle(.pressFeedback)
        .accessibilityLabel(Text(verbatim: strings.t("tabs.cancel")))
        .accessibilityIdentifier("library-select-done")
        BayText(strings.t("tabGroup.selected", ["count": "\(selected.count)"]), variant: .headline)
          .accessibilityAddTraits(.isHeader)
          .accessibilityIdentifier("library-selected")
        Spacer(minLength: Space.sm)
        let all = browser.libraryIds
        let full = selected.count >= all.count
        textButton(strings.t(full ? "tabGroup.none" : "tabGroup.all"), testID: "library-select-all") { library.selected = full ? [] : Set(all) }
      } else {
        BayText(strings.t(library.part.title), variant: .title).lineLimit(1).minimumScaleFactor(0.7)
          .accessibilityAddTraits(.isHeader)
        Spacer(minLength: Space.sm)
        if let clear {
          textButton(strings.t("tabs.clear"), spoken: clear.label, testID: "\(library.part.rawValue)-clear", action: clear.action)
        }
      }
    }
    .padding(.leading, library.selected == nil ? Space.lg : Space.xs)
    .padding(.trailing, Space.xs)
    .frame(minHeight: BarSize.target)
  }

  /// What Clear does here: History asks how far back on a page of its own; the lists that lose nothing else go at once,
  /// with Undo. Bookmarks have none.
  private var clear: (label: String, action: () -> Void)? {
    guard library.needle.isEmpty, library.part != .bookmarks, !browser.libraryIds.isEmpty else { return nil }
    switch library.part {
    case .bookmarks: return nil
    case .history: return (strings.t("history.clear"), browser.openClearData)
    case .downloads: return (strings.t("downloads.clearList"), browser.clearDownloadList)
    case .archive: return (strings.t("archive.clear"), browser.clearArchive)
    }
  }

  private func textButton(_ label: String, spoken: String? = nil, testID: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      BayText(label, variant: .callout, weight: .medium, tone: .accent).lineLimit(1)
        .padding(.horizontal, Space.md)
        .frame(minHeight: BarSize.target)
        .contentShape(Rectangle())
    }
    .buttonStyle(.pressFeedback)
    .accessibilityLabel(Text(verbatim: spoken ?? label))
    .accessibilityIdentifier(testID)
  }
}

/// A finger going right takes the panel with it, and lets it go or puts it away with the speed it had. A drag that
/// starts down the list or to the left isn't the panel's.
struct DrawerPull: ViewModifier {
  let slide: SpringValue
  let width: CGFloat
  let close: () -> Void
  /// Whether this drag is the panel's, once it's known, and where the panel stood as it began.
  @State private var pulls: Bool?
  @State private var from: CGFloat = 0
  @State private var speed = FingerSpeed()
  @GestureState private var touching = false

  private static let slop: CGFloat = 14

  func body(content: Content) -> some View {
    content
      // Beside the list's own scrolling, which a plain gesture here would take over.
      .simultaneousGesture(
        DragGesture(minimumDistance: Self.slop, coordinateSpace: .global)
          .updating($touching) { _, held, _ in held = true }
          .onChanged { drag in
            if pulls == nil {
              let across = drag.translation.width
              pulls = across > 0 && across > abs(drag.translation.height) * 1.5
              from = slide.value - across
              speed = FingerSpeed()
            }
            guard pulls == true else { return }
            speed.moved(to: drag.translation.width, at: drag.time)
            slide.set(max(0, from + drag.translation.width))
          }
          .onEnded { drag in ended(speed.lifted(at: drag.time)) })
      .onChange(of: touching) { held in
        // Cut short (the system took the finger), the panel goes back.
        if !held { ended(0) }
      }
  }

  private func ended(_ velocity: CGFloat) {
    let mine = pulls == true
    pulls = nil
    guard mine else { return }
    if Self.closes(at: slide.value, velocity: velocity, width: width) {
      Haptics.commit()
      slide.spring(to: width, Motion.open, velocity: velocity, arrived: close)
    } else {
      slide.spring(to: 0, Motion.settle, velocity: velocity)
    }
  }

  nonisolated static func closes(at place: CGFloat, velocity: CGFloat, width: CGFloat) -> Bool {
    velocity > -240 && place + velocity * Motion.foresight > width / 3
  }
}
