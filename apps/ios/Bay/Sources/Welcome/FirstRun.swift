import BayCore
import BayDesign
import SwiftUI
import UIKit

// The first launch, ported from Yab's first run (Phone/Sources/Welcome/FirstRun.swift, Apache-2.0) with Bay's pages:
// full pages on one ground, ‹, the dots and Skip at the top, a big title, one line of words, at most one real setting
// and one button. One glass object goes through every page and becomes the next page's thing: the name's letters
// squeeze into the desktop link, that becomes the field, the private field, a tab, and at the end the real search
// field. Which page follows which, the stage's numbers and the demonstrations' content come from the core
// (`welcomeForward`, `hero`, `welcomeContent`); this draws them.

/// The welcome's state: the page on screen and the pages' own life.
@MainActor
final class FirstRun: ObservableObject {
  @Published private(set) var step: WelcomeStep = .welcome
  /// The private page's glasses are on: the page is night.
  @Published private(set) var privateOn = false
  /// A finger on the name: its jelly, counted.
  @Published private(set) var pokes = 0
  /// The field page: what the field is typing, what landed in each way, and the way just lit.
  @Published private(set) var typed = ""
  @Published private(set) var landed = ["", "", ""]
  @Published private(set) var lit: Int?
  /// The links page: the tab in front, and a link on its way in from another app.
  @Published private(set) var linkShown = 0
  @Published private(set) var linkComing: Int?
  @Published private(set) var linkLanding = false
  /// The welcome is fading off the browser.
  @Published private(set) var leaving = false

  let content = welcomeContent()
  /// Asked once, as the welcome comes up: whether Bay may ask to be the default browser.
  let asksLinks = asksAboutLinks(status: DefaultBrowserStatus.current)
  let reduced = UIAccessibility.isReduceMotionEnabled
  private let strings: Strings
  /// Reveals the browser; `true` when skipped early, so the real field takes over from the glass.
  private let onDone: (Bool) -> Void
  private var loop: Task<Void, Never>?
  private var phrase = 0
  private var finished = false

  init(strings: Strings, onDone: @escaping (Bool) -> Void) {
    self.strings = strings
    self.onDone = onDone
  }

  var pages: Int { Int(welcomePageCount(asksLinks: asksLinks)) }
  var page: Int { Int(welcomePageOf(step: step, asksLinks: asksLinks)) }

  /// A view's animation, or a short fade with Reduce Motion on.
  func motion(_ animation: Animation) -> Animation {
    reduced ? .easeOut(duration: 0.2) : animation
  }

  func spring(_ spring: WelcomeSpring) -> Animation {
    motion(.spring(response: spring.response, dampingFraction: spring.dampingRatio))
  }

  var morph: Animation { spring(content.motion.morph) }

  // MARK: The way through

  func go(_ next: WelcomeStep) {
    loop?.cancel()
    withAnimation(morph) {
      step = next
      if next != .private { privateOn = false }
    }
    switch next {
    case .field: startTyping(now: false)
    case .links: startLinks()
    default: break
    }
  }

  /// The page's one button. Links ends the welcome with its own question.
  func forward() {
    if step == .links {
      DefaultBrowserStatus.openSetting()
      finish(openField: false)
      return
    }
    switch welcomeForward(step: step, asksLinks: asksLinks) {
    case .to(let next): go(next)
    case .finish: finish(openField: false)
    }
  }

  func back() {
    guard let previous = welcomeBack(step: step) else { return }
    go(previous)
  }

  func skip() {
    finish(openField: skipOpensField(step: step))
  }

  private func finish(openField: Bool) {
    guard !finished else { return }
    finished = true
    loop?.cancel()
    if openField { go(.end) }
    // The glass reaches the field's place before the welcome fades off it.
    let after: UInt64 = openField && !reduced ? 420 : 0
    Task { @MainActor in
      try? await Task.sleep(nanoseconds: after * 1_000_000)
      withAnimation(.easeOut(duration: reduced ? 0.15 : 0.3)) { leaving = true }
      try? await Task.sleep(nanoseconds: (reduced ? 150 : 300) * 1_000_000)
      onDone(openField)
    }
  }

  // MARK: The pages' own life

  func poke() {
    pokes += 1
  }

  func togglePrivate() {
    withAnimation(motion(.easeInOut(duration: 0.45))) { privateOn.toggle() }
  }

  func tapField() {
    startTyping(now: true)
  }

  /// The field types a phrase, and the phrase lands in its way: Search, Go to site or Your tabs. A tap on the field
  /// types the next one at once.
  private func startTyping(now: Bool) {
    loop?.cancel()
    typed = ""
    let phrases = content.phrases
    guard !reduced else {
      landed = phrases.prefix(3).map { strings.t($0.landed) }
      return
    }
    loop = Task { @MainActor [weak self] in
      if !now { try? await Task.sleep(nanoseconds: 500_000_000) }
      while let self, !Task.isCancelled, self.step == .field {
        let next = phrases[self.phrase % phrases.count]
        self.phrase += 1
        for letter in self.strings.t(next.typed) {
          guard !Task.isCancelled else { return }
          self.typed.append(letter)
          try? await Task.sleep(nanoseconds: 42_000_000)
        }
        try? await Task.sleep(nanoseconds: 380_000_000)
        guard !Task.isCancelled else { return }
        let way = Self.index(next.way)
        withAnimation(self.spring(self.content.motion.land)) {
          self.landed[way] = self.strings.t(next.landed)
          self.typed = ""
          self.lit = way
        }
        try? await Task.sleep(nanoseconds: 450_000_000)
        withAnimation(self.motion(.easeOut(duration: 0.3))) { self.lit = nil }
        try? await Task.sleep(nanoseconds: 900_000_000)
      }
    }
  }

  private static func index(_ way: WelcomeWay) -> Int {
    switch way {
    case .search: return 0
    case .goToSite: return 1
    case .yourTabs: return 2
    }
  }

  /// A link comes in from another app every couple of seconds and becomes the tab in front.
  private func startLinks() {
    loop?.cancel()
    guard !reduced else { return }
    let count = content.links.count
    loop = Task { @MainActor [weak self] in
      while let self, !Task.isCancelled, self.step == .links {
        try? await Task.sleep(nanoseconds: 1_100_000_000)
        guard !Task.isCancelled else { return }
        let next = (self.linkShown + 1) % count
        withAnimation(self.spring(self.content.motion.link)) {
          self.linkComing = next
          self.linkLanding = false
        }
        try? await Task.sleep(nanoseconds: 900_000_000)
        guard !Task.isCancelled else { return }
        withAnimation(self.morph) { self.linkLanding = true }
        try? await Task.sleep(nanoseconds: 380_000_000)
        withAnimation(self.motion(.easeOut(duration: 0.25))) {
          self.linkShown = next
          self.linkComing = nil
          self.linkLanding = false
        }
      }
    }
  }
}

// MARK: - The screen

extension PreferencesUpdate {
  /// An update that changes only whether search opens when Bay starts.
  static func openSearchOnLaunch(_ on: Bool) -> PreferencesUpdate {
    PreferencesUpdate(
      theme: nil, textSize: nil, searchSuggestions: nil, skipAmp: nil, pullToRefresh: nil, startPageAfterHours: nil, youtube: nil,
      welcomed: nil, openSearchOnLaunch: on, swipeToNavigate: nil, appLinks: nil, siteFont: nil)
  }

  /// An update that marks the welcome done.
  static var welcomedNow: PreferencesUpdate {
    PreferencesUpdate(
      theme: nil, textSize: nil, searchSuggestions: nil, skipAmp: nil, pullToRefresh: nil, startPageAfterHours: nil, youtube: nil,
      welcomed: true, openSearchOnLaunch: nil, swipeToNavigate: nil, appLinks: nil, siteFont: nil)
  }
}
