import BayCore
import BayEngine
import Foundation

/// Find in page and the page's outline.
extension BrowserModel {
  struct Outline: Decodable {
    struct Heading: Decodable {
      let depth: Int
      let label: String
    }
    let token: String
    let rows: [Heading]
  }

  func pageOutline() async -> Outline? {
    guard let view = activeView, let text = try? await view.runScript(.pageOutline),
      !Task.isCancelled, activeView === view,
      let outline = try? JSONDecoder().decode(Outline.self, from: Data(text.utf8)),
      (2...160).contains(outline.rows.count)
    else { return nil }
    return outline
  }

  func jumpToHeading(_ outline: Outline, index: Int) {
    guard let view = activeView else { return }
    if find != nil { endFind() }
    panel = nil
    Task { [weak self] in
      guard let self, activeView === view,
        (try? await view.runScript(.pageOutline, args: ["token": outline.token, "index": index])) == "true",
        activeView === view, activeTab?.private == false
      else { return }
      app.telemetry.browserAction(action: .outlineJump, nowMs: AppModel.now())
    }
  }

  func startFind() {
    endFind()
    find = FindState()
  }

  func findChanged(_ query: String) {
    // The field writes its text again as it lets go of the keyboard; that isn't a new search.
    guard var request = find, request.query != query else { return }
    request.query = query
    search(request, debounce: true)
  }

  func findOptions(matchCase: Bool, wholeWords: Bool) {
    guard var request = find else { return }
    request.matchCase = matchCase
    request.wholeWords = wholeWords
    request.reportedMatch = false
    search(request)
  }

  func search(_ request: FindState, debounce: Bool = false) {
    findTimer?.cancel()
    var pending = request
    pending.count = nil
    pending.index = nil
    find = pending
    guard let view = activeView else { return }
    findTimer = Task { [weak self] in
      if debounce && !request.query.isEmpty { try? await Task.sleep(nanoseconds: 150_000_000) }
      guard !Task.isCancelled, let self, activeView === view else { return }
      if request.query.isEmpty {
        _ = try? await view.runScript(.findClear)
        return
      }
      let text = try? await view.findMatches(query: request.query, matchCase: request.matchCase, wholeWords: request.wholeWords)
      guard !Task.isCancelled, activeView === view else { return }
      let result = text.flatMap { parseFindResult(json: $0) }
      var next = request
      next.count = Int(result?.count ?? 0)
      next.index = result?.index.map(Int.init)
      if next.index != nil, !next.reportedMatch, activeTab?.private == false {
        let action: BrowserAction
        switch (next.matchCase, next.wholeWords) {
        case (true, true): action = .findBoth
        case (true, false): action = .findCase
        case (false, true): action = .findWord
        case (false, false): action = .findDefault
        }
        app.telemetry.browserAction(action: action, nowMs: AppModel.now())
        next.reportedMatch = true
      }
      find = next
    }
  }

  func findStep(_ direction: FindDirection) {
    guard let request = find, !request.query.isEmpty, let view = activeView else { return }
    guard let count = request.count else {
      search(request)
      return
    }
    guard count > 0 else { return }
    findTimer?.cancel()
    findTimer = Task { [weak self] in
      guard let text = try? await view.stepMatch(direction),
        let found = parseFindResult(json: text),
        !Task.isCancelled, let self, activeView === view
      else { return }
      find?.count = Int(found.count)
      find?.index = found.index.map(Int.init)
    }
  }

  func endFind() {
    guard find != nil else { return }
    find = nil
    findTimer?.cancel()
    if let view = activeView { Task { _ = try? await view.runScript(.findClear) } }
  }
}
