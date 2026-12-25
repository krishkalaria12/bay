import BayCore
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

  struct Found: Decodable {
    let count: Int
    let index: Int
  }

  func search(_ request: FindState, debounce: Bool = false) {
    findTimer?.cancel()
    var pending = request
    pending.count = nil
    pending.index = -1
    find = pending
    guard let view = activeView else { return }
    findTimer = Task { [weak self] in
      if debounce && !request.query.isEmpty { try? await Task.sleep(nanoseconds: 150_000_000) }
      guard !Task.isCancelled, let self, activeView === view else { return }
      if request.query.isEmpty {
        _ = try? await view.runScript(.findClear)
        return
      }
      let text = try? await view.runScript(.find, args: [
        "query": request.query, "matchCase": request.matchCase, "wholeWords": request.wholeWords,
      ])
      guard !Task.isCancelled, activeView === view else { return }
      let result = text.flatMap { try? JSONDecoder().decode(Found.self, from: Data($0.utf8)) }
      var next = request
      next.count = result?.count ?? 0
      next.index = result?.index ?? -1
      if next.index >= 0, !next.reportedMatch, activeTab?.private == false {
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

  func findStep(_ step: Int) {
    guard let request = find, !request.query.isEmpty, let view = activeView else { return }
    guard let count = request.count else {
      search(request)
      return
    }
    guard count > 0 else { return }
    findTimer?.cancel()
    findTimer = Task { [weak self] in
      guard let text = try? await view.runScript(.findStep, args: ["step": step]),
        let found = try? JSONDecoder().decode(Found.self, from: Data(text.utf8)),
        !Task.isCancelled, let self, activeView === view
      else { return }
      find?.count = found.count
      find?.index = found.index
    }
  }

  func endFind() {
    guard find != nil else { return }
    find = nil
    findTimer?.cancel()
    if let view = activeView { Task { _ = try? await view.runScript(.findClear) } }
  }
}
