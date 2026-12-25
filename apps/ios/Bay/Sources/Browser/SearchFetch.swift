import BayCore
import Foundation

/// Answers that follow typing, asked a moment after it stops with the latest kept: the engine's suggestions, or the
/// site's own results while the field shows its chip (IMDb's titles, Wikipedia's articles).
@MainActor
final class TypingFetch<Item>: ObservableObject {
  @Published private(set) var items: [Item] = []
  private var task: Task<Void, Never>?
  private let http: HttpClient

  /// How long typing has to pause before anything is asked.
  private static var delay: UInt64 { 120_000_000 }

  init(http: HttpClient) {
    self.http = http
  }

  /// Asks `url`, reading its answer with `parse`; no address (nothing typed, suggestions off) clears the answer.
  func request(_ url: String?, parse: @escaping @Sendable (String) -> [Item]) {
    task?.cancel()
    guard let url else {
      if !items.isEmpty { items = [] }
      return
    }
    task = Task { [http] in
      try? await Task.sleep(nanoseconds: Self.delay)
      guard !Task.isCancelled else { return }
      let request = HttpRequest(method: "GET", url: url, headers: [:], body: nil, followRedirects: true, timeoutMs: 4000)
      guard let response = try? await http.send(request: request), response.status == 200,
            let body = String(data: response.body, encoding: .utf8), !Task.isCancelled
      else { return }
      items = parse(body)
    }
  }

  func cancel() {
    task?.cancel()
  }
}
