import BayCore
import BayDesign
import BayEngine
import SwiftUI
import UIKit

/// Search: the bar's address pill grown into a field that rests on the keyboard, with what it finds stacked upward from
/// it, the best match nearest. The field stays where it is whatever is found; only the sheet's top moves.
///
/// Typing a site's name offers it ("Search IMDb"); choosing it, or a space after its keyword ("yt "), turns the field
/// into the site's chip, and the rows become the site's own.
struct SearchCard: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @Environment(\.dynamicTypeSize) private var typeSize
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduced
  @ObservedObject var browser: BrowserModel
  let session: SearchSession
  let safeBottom: CGFloat
  let onSettings: () -> Void

  @StateObject private var remote: TypingFetch<String>
  @StateObject private var siteResults: TypingFetch<Suggestion>
  @State private var words: SearchWords
  @StateObject private var motion = SearchMotion()
  /// The sheet and what's in it show, in place of the bar's pill.
  @State private var shown = false
  /// How much of the screen's foot the keyboard took when it was last up.
  @State private var lastKeyboard = Self.usualKeyboard
  @State private var flash = false
  @State private var listening = false
  /// The line the arrow keys are on.
  @State private var picked: Int?
  @State private var pins: [SearchPin] = []
  /// The search inside each pin's site, by the pin.
  @State private var pinSites: [String: SearchScope] = [:]
  @State private var canPaste = false
  /// The space whose history is about to go, while that is being asked.
  @State private var confirmSpace: String?
  /// The other device's tab whose choices are out.
  @State private var expanded: String?
  @FocusState private var focused: Bool
  @State private var kept = SearchFound()

  /// A phone's keyboard with its suggestions, until the real one has been up: how many rows fit is settled before it is.
  private static var usualKeyboard: CGFloat = 336

  init(browser: BrowserModel, session: SearchSession, safeBottom: CGFloat, onSettings: @escaping () -> Void) {
    self.browser = browser
    self.session = session
    self.safeBottom = safeBottom
    self.onSettings = onSettings
    _remote = StateObject(wrappedValue: TypingFetch(http: browser.app.http))
    _siteResults = StateObject(wrappedValue: TypingFetch(http: browser.app.http))
    _words = State(initialValue: SearchWords(session))
  }

  private var privately: Bool { session.privately }
  private var text: Color { privately ? PrivateColor.ink : BayColor.foreground }
  private var secondary: Color { privately ? PrivateColor.muted : BayColor.muted }
  private var showing: Bool { browser.overlay == .search }

  /// The page being edited, or under a new tab's search; only from the same side of Private.
  private var pageUnder: BrowserTab? {
    guard session.origin == .page, let tab = browser.activeTab, tab.private == privately, !tab.url.isEmpty else { return nil }
    return tab
  }

  /// Nothing has been asked yet: the field is empty, or still holds the page's address.
  private var resting: Bool { words.scope == nil && confirmSpace == nil && (words.text.isEmpty || words.untouched) }

  var body: some View {
    let found = kept.answer(to: question) {
      let search = addressSearch(words.text)
      return SearchFound.Answer(search: search, rows: suggestions(search), synced: synced(search))
    }
    let search = found.search
    GeometryReader { proxy in
      let showsPins = resting && !privately && !pins.isEmpty
      let taken = SearchSheet.chrome + (showsPins ? SearchPins.height(typeSize) : 0)
      let rowHeight = SearchSheet.rowHeight(typeSize)
      let room = proxy.size.height - max(0, lastKeyboard - safeBottom) - SearchSheet.peek - taken
      let lines = lines(found, fits: SearchSheet.rows(room: room, rowHeight: rowHeight))
      let marked = markedLine(lines, found.rows)
      ZStack(alignment: .bottom) {
        dim
        close
        VStack(spacing: 0) {
          VStack(spacing: 0) {
            if showsPins {
              SearchPins(pins: pins, sites: pinSites, open: { browser.openSearchPin($0.site) }, openHere: openHere, searchSite: enter)
                .frame(height: SearchPins.height(typeSize))
                .accessibilitySortPriority(SearchLine.pinsPriority)
            }
            SearchLineStack(lines: lines, room: room, rowHeight: rowHeight, query: words.text) { index, line in
              row(line, marked: marked == index)
            }
            .padding(.horizontal, Space.sm)
          }
          .padding(.top, SearchSheet.topInset)
          .opacity(shown ? 1 : 0)
          field(completion: found.rows.completion, submit: { submit(lines, found.rows) })
            .modifier(SearchWiden(grown: motion.grown, trailingButton: browser.hasPage || browser.tabsUp))
            .padding(.vertical, SearchSheet.gap)
            .accessibilitySortPriority(SearchLine.priority(-1))
        }
        .frame(maxWidth: BarSize.maxWidth + BarSize.margin * 2)
        .frame(maxWidth: .infinity)
        .background(sheet)
        .modifier(SearchKeyMoves(move: { pick(up: $0, lines) }, escape: dismiss))
        .modifier(SearchRise(motion, lower: SearchSheet.gap - (BarSize.clearance(above: safeBottom) - safeBottom)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(privately ? "search-card-private" : "search-sheet")
      }
      .frame(width: proxy.size.width, height: proxy.size.height, alignment: .bottom)
    }
    .ignoresSafeArea(.keyboard)
    .environment(\.colorScheme, privately ? .dark : scheme)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("search-card")
    .accessibilityAction(.escape, dismiss)
    .onAppear { begin(session) }
    .onChange(of: showing) { $0 ? rise() : fall() }
    .onChange(of: session) { next in
      if next.id != session.id {
        begin(next)
      } else {
        confirmSpace = nil
        fetch(next)
      }
    }
    .onChange(of: words) { [words] next in changed(from: words, to: next, search) }
    .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { note in
      guard let rise = KeyboardRise(note) else { return }
      stand(on: rise)
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in lookAtClipboard() }
    .onDisappear {
      remote.cancel()
      siteResults.cancel()
    }
  }

  // MARK: Coming and going

  private func begin(_ session: SearchSession) {
    words = SearchWords(session)
    (confirmSpace, expanded, picked) = (nil, nil, nil)
    pins = session.privately ? [] : app.store.searchPins(spaceId: app.activeSpaceId)
    canPaste = false
    lookAtClipboard()
    fetch(session)
    rise()
    if session.listening { listen() }
    findPinSites()
  }

  private func rise() {
    focused = true
    show(true)
  }

  private func fall() {
    focused = false
    show(false)
  }

  private func show(_ next: Bool) {
    motion.grow(next, reduced: reduced)
    withAnimation(reduced ? Motion.fade : .easeOut(duration: Motion.exitDuration)) { shown = next }
  }

  /// The field goes with the keyboard. How many rows fit follows only while it's up, so none come or go on the way out.
  private func stand(on keyboard: KeyboardRise) {
    motion.stand(on: keyboard, over: safeBottom)
    guard keyboard.height > safeBottom, showing else { return }
    lastKeyboard = keyboard.height
    Self.usualKeyboard = keyboard.height
  }

  private func dismiss() {
    // A site's chip or a narrowed search isn't words to come back to.
    let typed = words.scope == nil && !words.untouched && !words.text.hasPrefix("@") && !words.text.hasPrefix(">") ? words.text : ""
    browser.dismissSearch(typed: typed)
  }

  private func lookAtClipboard() {
    Task { canPaste = await BrowserModel.clipboardHasLink() }
  }

  /// Naming each pin's site reads the whole store, so it waits until the sheet is up.
  private func findPinSites() {
    Task {
      try? await Task.sleep(nanoseconds: SearchSheet.leaving)
      for pin in pins where pinSites[pin.site.id] == nil {
        guard showing else { return }
        guard let site = app.store.searchScope(text: hostOf(url: pin.site.url)), site.kind != .history else { continue }
        pinSites[pin.site.id] = site
        await Task.yield()
      }
    }
  }

  // MARK: What it looks like

  private var dim: some View {
    BayColor.backdrop.opacity(shown ? 1 : 0)
      .contentShape(Rectangle())
      .ignoresSafeArea()
      .onTapGesture(perform: dismiss)
      .accessibilityHidden(true)
  }

  /// Closing, for a screen reader: over the strip the sheet never covers, since it presses a button at its middle.
  private var close: some View {
    Color.clear.frame(height: SearchSheet.peek)
      .contentShape(Rectangle())
      .onTapGesture(perform: dismiss)
      .accessibilityElement()
      .accessibilityAddTraits(.isButton)
      .accessibilityLabel(Text(verbatim: strings.t("search.close")))
      .accessibilityIdentifier("search-dismiss")
      // The rest takes no touch once it has faded. Turning touches off for the whole card would have the text field and
      // the held rows drawn anew in the wrong place on their way out.
      .allowsHitTesting(showing)
      .accessibilityHidden(!showing)
      .frame(maxHeight: .infinity, alignment: .top)
  }

  private var sheet: some View {
    (privately ? PrivateColor.surface : BayColor.background)
      .clipShape(RoundedCornerShape(radius: SearchSheet.cornerRadius))
      // On down behind the keyboard it stands on, and past the edge when it's pulled.
      .padding(.bottom, -lastKeyboard)
      .opacity(shown ? 1 : 0)
  }

  private func field(completion: String, submit: @escaping () -> Void) -> some View {
    SearchField(
      session: session, words: $words, completion: completion, flash: flash, listening: listening, focused: $focused,
      onLeaveSite: leave, onListen: listen, onPrivate: { browser.searching?.privately.toggle() }, onSubmit: submit)
      .opacity(shown ? 1 : 0)
      // The bar's own pill at first and last, so neither the first frame nor the one that hands back shows a change.
      .background { if !browser.tabsUp { SearchPill(browser: browser).opacity(shown ? 0 : 1) } }
      .gesture(
        DragGesture(minimumDistance: 8)
          .onChanged { motion.pulled.set(max(0, $0.translation.height)) }
          .onEnded { value in
            if value.translation.height > 80 || value.predictedEndTranslation.height > 200 {
              dismiss()
            } else {
              motion.pulled.spring(to: 0, Motion.settle)
            }
          })
  }

  @ViewBuilder private func row(_ line: SearchLine, marked: Bool) -> some View {
    switch line.kind {
    case .suggestion(let row, let index):
      SuggestionRow(
        row: row, index: index, engineName: browser.engine.name, text: text, secondary: secondary, marked: marked,
        open: { choose(row) }, fill: fill, openNew: { openNew(row) })
    case .page(let tab):
      SearchPageRow(
        title: pageTitle(title: tab.title, url: tab.url), url: tab.url, text: text, secondary: secondary,
        copy: { UIPasteboard.general.string = cleanUrl(url: tab.url) },
        share: {
          dismiss()
          browser.share()
        })
    case .act(let act):
      SearchLineFace(act: act, id: line.id, text: text, secondary: secondary, marked: marked)
    case .label(let words):
      BayText(words, variant: .footnote, color: secondary)
        .padding(.horizontal, Space.sm)
        .padding(.vertical, Space.xs)
        .accessibilityIdentifier(line.id)
    }
  }

  // MARK: What it finds

  /// All that what's found depends on.
  private var question: SearchFound.Question {
    SearchFound.Question(
      session: session, words: words, asking: confirmSpace != nil, engine: remote.items, site: siteResults.items, page: pageUnder?.url,
      locked: privately && browser.locked, space: app.activeSpaceId, sync: privately ? nil : app.syncView)
  }

  private func addressSearch(_ value: String) -> AddressSearch {
    app.store.addressSearch(
      text: words.scope == nil && !words.untouched ? value : "", locale: strings.locale, page: pageUnder != nil,
      reading: browser.readerTab == app.activeTabId, privately: privately)
  }

  private func suggestions(_ search: AddressSearch) -> SearchFound.Rows {
    if confirmSpace != nil { return .init() }
    if let scope = words.scope {
      return .init(items: app.store.scopedSuggestions(
        scope: scope, query: words.text, results: privately ? [] : siteResults.items, now: Double(AppModel.now()), privately: privately))
    }
    if search.scope != .web {
      return .init(items: unlocked(app.store.localSuggestions(scope: search.scope, query: search.query, privately: privately)))
    }
    let result = app.store.suggestions(
      query: words.untouched ? "" : words.text, remote: search.localOnly ? [] : remote.items, currentUrl: pageUnder?.url,
      now: Double(AppModel.now()), privately: privately)
    return .init(items: unlocked(result.items), completion: words.suppressed || !search.commands.isEmpty ? "" : result.completion)
  }

  /// Private tabs stay out of what is found while they're locked.
  private func unlocked(_ rows: [Suggestion]) -> [Suggestion] {
    guard privately, browser.locked else { return rows }
    return rows.filter { row in
      if case .page(_, _, _, .some, _, _, _, _) = row { return false }
      return true
    }
  }

  private func fetch(_ session: SearchSession) {
    guard !session.fromShortcut, !session.privately else {
      remote.request(nil) { _ in [] }
      siteResults.request(nil) { _ in [] }
      return
    }
    let enabled = app.preferences.searchSuggestions && !words.untouched && !addressSearch(words.text).localOnly
    let typed = words.text
    if let scope = words.scope {
      siteResults.request(enabled ? scopeSuggestRequest(scope: scope, query: typed) : nil) { parseScopeSuggestions(scope: scope, body: $0) }
    } else {
      remote.request(enabled ? suggestionsRequestUrl(engine: browser.engine, query: typed) : nil) { parseSuggestionsBody(body: $0) }
    }
  }

  /// Tabs open on other devices that match.
  private func synced(_ search: AddressSearch) -> [SyncedTabMatch] {
    guard !privately, words.scope == nil, !search.query.isEmpty, search.scope == .tabs || search.scope == .web else { return [] }
    return app.syncedTabMatches(query: search.query)
  }

  /// Everything over the field, best first.
  private func lines(_ found: SearchFound.Answer, fits: Int) -> [SearchLine] {
    if let confirmSpace { return confirmation(confirmSpace) }
    let (search, rows) = (found.search, found.rows.items)
    let suggested = rows.enumerated().map { SearchLine(id: "suggestion-\($0.offset)", kind: .suggestion($0.element, index: $0.offset)) }
    if resting { return restingLines(suggested, fits: fits) }
    let synced = syncedLines(found.synced)
    let narrowed = search.scope != .web || !search.commands.isEmpty
    // Another device's tabs come before what the engine suggests, which arrives late and may only add at the far end.
    let engine = suggested.firstIndex { if case .suggestion(.search(_, _, _, true), _) = $0.kind { return true } else { return false } }
    let own = suggested[..<(engine ?? suggested.count)]
    let all = search.commands.map(commandLine) + spaceLines(search) + own + synced + suggested[(engine ?? suggested.count)...]
    if all.isEmpty, search.scope != .web {
      return [SearchLine(id: "search-no-matches", kind: .label(strings.t("find.noMatches")))]
    }
    return narrowed || expanded != nil ? all : Array(all.prefix(fits))
  }

  /// Before anything is typed: the page, what was copied, and recent pages as far as there's room.
  private func restingLines(_ recent: [SearchLine], fits: Int) -> [SearchLine] {
    var lines: [SearchLine] = []
    if words.untouched, let pageUnder { lines.append(SearchLine(id: "search-this-page", kind: .page(pageUnder))) }
    if canPaste {
      lines.append(act("search-paste", .paste, strings.t("search.pasteAndGo")) {
        guard let url = browser.clipboardTarget else { return }
        open(.url(url))
      })
    }
    if privately {
      lines.append(SearchLine(id: "private-notice", kind: .label(strings.t("private.notice"))))
      return lines
    }
    let shown = recent.prefix(max(0, fits - lines.count))
    guard !shown.isEmpty else { return lines }
    return lines + shown + [SearchLine(id: "search-recent", kind: .label(strings.t("start.recent")))]
  }

  private func act(
    _ id: String, _ icon: BayIcon, _ label: String, detail: String? = nil, destructive: Bool = false, run: @escaping () -> Void
  ) -> SearchLine {
    SearchLine(id: id, kind: .act(.init(icon: icon, label: label, detail: detail, destructive: destructive, run: run)))
  }

  private func commandLine(_ command: AddressCommand) -> SearchLine {
    act(
      "search-command-\(command.keyword.replacingOccurrences(of: " ", with: "-"))", command.action.icon, command.title,
      detail: command.keyword.hasPrefix("@") ? command.keyword : "> " + command.keyword) { run(command) }
  }

  private func spaceLines(_ search: AddressSearch) -> [SearchLine] {
    guard search.scope == .spaces else { return [] }
    return app.spaces.filter { search.query.isEmpty || spaceName($0, strings).localizedCaseInsensitiveContains(search.query) }.map { space in
      act("search-space-\(space.id)", .tabs, strings.t("tabs.switchSpace", ["name": spaceName(space, strings)])) {
        browser.dismissSearch()
        browser.switchSpace(space.id)
      }
    }
  }

  /// One open on several devices, or read part of the way, offers its choices over it.
  private func syncedLines(_ matches: [SyncedTabMatch]) -> [SearchLine] {
    guard !matches.isEmpty else { return [] }
    let lines = matches.enumerated().flatMap { index, match -> [SearchLine] in
      guard let first = match.sources.first else { return [] }
      let id = "synced-tab-\(index)"
      let choices = match.sources.count > 1
      let detail = match.offline ? "\(strings.t("sync.status.offline")) · \(match.where)" : match.where
      let line = act(id, .sync, match.title, detail: detail) {
        if choices { expanded = expanded == match.url ? nil : match.url } else { browser.reviewHandoff(space: match.spaceId, device: first.deviceId, url: first.url) }
      }
      return [line] + (choices && expanded == match.url ? sourceLines(match, id: id) : [])
    }
    return lines + [SearchLine(id: "synced-tabs", kind: .label(strings.t("search.otherDevices")))]
  }

  private func sourceLines(_ match: SyncedTabMatch, id: String) -> [SearchLine] {
    match.sources.enumerated().map { offset, source in
      act("\(id)-\(offset)", .link, strings.t("search.openSynced", ["device": source.name]), detail: source.age) {
        browser.reviewHandoff(space: match.spaceId, device: source.deviceId, url: source.url)
      }
    }
  }

  private func confirmation(_ space: String) -> [SearchLine] {
    [
      act("search-clear-cancel", .back, strings.t("history.keep")) {
        confirmSpace = nil
        focused = true
      },
      act("search-clear-confirm", .delete, strings.t("history.clearAll"), detail: strings.t("history.clearAll.detail"), destructive: true) {
        guard !privately, app.activeSpaceId == space else { return }
        browser.dismissSearch()
        app.dispatch(.clearHistory(spaceId: space))
      },
    ]
  }

  // MARK: Keys

  /// The line drawn as chosen: the arrow keys', else the best match when it is what Return opens.
  private func markedLine(_ lines: [SearchLine], _ found: SearchFound.Rows) -> Int? {
    if let picked { return picked }
    guard !resting, let first = lines.first, case .suggestion(let row, _) = first.kind else { return nil }
    if !found.completion.isEmpty { return 0 }
    switch row {
    case .search, .calc: return 0
    default: return nil
    }
  }

  private func pick(up: Bool, _ lines: [SearchLine]) {
    picked = SearchKeys.moved(picked, up: up, opens: lines.map(\.opens))
  }

  // MARK: The words

  private func changed(from was: SearchWords, to next: SearchWords, _ search: AddressSearch) {
    guard was.text != next.text || was.scope != next.scope else { return }
    (confirmSpace, expanded, picked) = (nil, nil, nil)
    // A space after a site's keyword or name ("yt ", "imdb ", "!w ") turns the field into its chip.
    if !(session.fromShortcut && next.text == session.draft), next.scope == nil, was.scope == nil, next.text.hasSuffix(" "), !next.text.dropLast().contains(" "), search.scope == .web,
       search.commands.isEmpty, let found = app.store.searchScope(text: String(next.text.dropLast())),
       !privately || (found.engineId != "opensearch" && found.kind != .history) {
      enter(found)
      return
    }
    if let current = browser.searching { fetch(current) }
  }

  private func fill(_ text: String) {
    words.suppressed = true
    words.text = text
    focused = true
  }

  private func enter(_ site: SearchScope) {
    remote.cancel()
    flash = true
    withAnimation(Motion.settle.animation) {
      words.suppressed = true
      words.scope = site
      words.text = ""
    }
    focused = true
    withAnimation(.easeOut(duration: 0.6).delay(0.25)) { flash = false }
  }

  private func leave() {
    siteResults.cancel()
    withAnimation(Motion.settle.animation) { words.scope = nil }
    focused = true
  }

  /// Voice search (B16): the engine listens once, and what it hears replaces the field, like a paste.
  private func listen() {
    guard !listening else { return }
    listening = true
    Task {
      let heard = await Engine.listen()
      listening = false
      if let heard, showing { fill(heard) }
    }
  }

  // MARK: Going somewhere

  private func open(_ target: OpenTarget) {
    browser.open(target, privately: privately)
  }

  private func choose(_ row: Suggestion) {
    switch row {
    case .scope(let site):
      enter(site)
    case .page(let url, _, _, nil, nil, _, _, let place?) where place.spaceId != app.activeSpaceId:
      // A bookmark from another space opens in that space.
      browser.selectSpace(place.spaceId)
      open(.url(url))
    default:
      if case .search = row { recordSiteSearch() }
      open(target(for: row))
    }
  }

  private func openNew(_ row: Suggestion) {
    switch target(for: row) {
    case .tab(let id):
      guard let tab = app.allTabs.first(where: { $0.id == id && $0.private == privately }) else { return }
      browser.openBeside(tab.url, privately: privately, spaceId: tab.spaceId)
    case .archived(let id): open(.archived(id))
    case .url(let url): browser.openBeside(url, privately: privately)
    }
  }

  /// A pin's site in the tab showing, instead of its own tab; a search for a new tab has no such tab.
  private var openHere: ((SearchPin) -> Void)? {
    session.inNewTab ? nil : { open(.url($0.site.url)) }
  }

  private func submit(_ lines: [SearchLine], _ found: SearchFound.Rows) {
    if let picked, lines.indices.contains(picked) {
      switch lines[picked].kind {
      case .suggestion(let row, _): choose(row)
      case .act(let act): act.run()
      case .page, .label: break
      }
      return
    }
    guard confirmSpace == nil else { return }
    if let scope = words.scope {
      recordSiteSearch()
      open(.url(scopedSearchUrl(scope: scope, query: words.text, defaultEngineUrl: browser.engine.url)))
      return
    }
    let search = addressSearch(words.text)
    if search.scope != .web {
      submitNarrowed(search, found.items)
      return
    }
    if !found.completion.isEmpty, let first = found.items.first {
      open(target(for: first))
      return
    }
    // A bang ("font !w") goes where its row says.
    if case .search(_, let url, let engine, false) = found.items.first, engine != browser.engine.name, words.text.contains("!") {
      open(.url(url))
      return
    }
    if let url = addressFor(input: words.text, engine: browser.engine) { open(.url(url)) }
  }

  private func submitNarrowed(_ search: AddressSearch, _ rows: [Suggestion]) {
    if !search.query.isEmpty, let command = search.commands.first {
      run(command)
    } else if let first = rows.first {
      choose(first)
    } else if case .act(let act) = spaceLines(search).first?.kind {
      act.run()
    } else {
      focused = true
    }
  }

  private func run(_ command: AddressCommand) {
    if !privately { app.telemetry.browserAction(action: .commandRun, nowMs: AppModel.now()) }
    switch command.action {
    case .searchTabs, .searchHistory, .searchSpaces: return fill(command.keyword + " ")
    case .commands: return fill(">")
    case .clearHistory:
      confirmSpace = app.activeSpaceId
      return
    default: break
    }
    dismiss()
    switch command.action {
    case .downloads: browser.openDrawer(.downloads)
    case .history: browser.openDrawer(.history)
    case .settings: onSettings()
    case .bookmarks: browser.openDrawer()
    case .reader: browser.openReader()
    case .translate: browser.translate()
    case .find: browser.startFind()
    case .siteSettings: browser.panel = .siteSettings
    case .copyLink: browser.copyLink()
    case .share: browser.share()
    case .searchTabs, .searchHistory, .searchSpaces, .commands, .clearHistory: break
    }
  }

  private func recordSiteSearch() {
    if !privately, words.scope?.engineId == "opensearch", !words.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
      app.telemetry.browserAction(action: .siteSearchUsed, nowMs: AppModel.now())
    }
  }

  private func target(for row: Suggestion) -> OpenTarget {
    switch row {
    case .page(let url, _, _, let tabId, let cleanedId, _, _, _):
      if let tabId { return .tab(tabId) }
      if let cleanedId { return .archived(cleanedId) }
      return .url(url)
    case .search(_, let url, _, _): return .url(url)
    case .calc(_, _, let url): return .url(url)
    case .result(_, _, _, let url): return .url(url)
    case .scope(let site): return .url(site.home)
    case .emoji, .create: return .url("")
    }
  }
}

/// The browser draws itself again as the keyboard starts, which is when the card can least afford to follow.
extension SearchCard: Equatable {
  nonisolated static func == (one: SearchCard, other: SearchCard) -> Bool {
    MainActor.assumeIsolated { one.session == other.session && one.safeBottom == other.safeBottom && one.browser === other.browser }
  }
}
