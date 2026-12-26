import BayCore
import BayDesign
import SwiftUI

/// No WebKit cookie jar, URL credentials, HTTP cache or redirects. Cap the decoded
/// body even when the server omits Content-Length or compresses the response.
final class FeedTransport: NSObject, URLSessionDataDelegate, @unchecked Sendable {
  private let limit: Int
  private let result: AsyncStream<Data>.Continuation
  // One task per session. Only URLSession's serial delegate queue touches the body.
  private var body: Data?

  private init(limit: Int, result: AsyncStream<Data>.Continuation) {
    self.limit = limit
    self.result = result
  }

  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
  ) {
    guard body == nil, (response as? HTTPURLResponse)?.statusCode == 200,
          response.expectedContentLength <= limit else {
      body = nil
      completionHandler(.cancel)
      return
    }
    body = Data()
    completionHandler(.allow)
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
    guard let count = body?.count, data.count <= limit - count else {
      body = nil
      dataTask.cancel()
      return
    }
    body?.append(data)
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    if error == nil, let body { result.yield(body) }
    result.finish()
  }

  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest
  ) async -> URLRequest? { nil }

  func urlSession(
    _ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge
  ) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
    challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust
      ? (.performDefaultHandling, nil) : (.cancelAuthenticationChallenge, nil)
  }

  static func load(_ request: FeedRequest, protocolClasses: [AnyClass]? = nil) async -> Data? {
    guard let url = URL(string: request.url), url.scheme == "https" else { return nil }
    let config = URLSessionConfiguration.ephemeral
    if let protocolClasses { config.protocolClasses = protocolClasses }
    config.httpCookieStorage = nil
    config.httpShouldSetCookies = false
    config.urlCredentialStorage = nil
    config.urlCache = nil
    config.timeoutIntervalForResource = 20
    let (stream, result) = AsyncStream<Data>.makeStream(bufferingPolicy: .bufferingOldest(1))
    let delegate = FeedTransport(limit: Int(request.maxBytes), result: result)
    let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
    defer { session.invalidateAndCancel() }
    var query = URLRequest(url: url)
    query.setValue("application/rss+xml, application/atom+xml, application/xml, text/xml", forHTTPHeaderField: "Accept")
    guard !Task.isCancelled else { return nil }
    session.dataTask(with: query).resume()
    // Cancellation ends the wait and the defer cancels the underlying request.
    var iterator = stream.makeAsyncIterator()
    let data = await iterator.next()
    return Task.isCancelled ? nil : data
  }
}

/// The space's live folders, shown when it has one, and the field for another feed's address.
struct FeedFolders: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let space: String
  let folders: [FeedFolder]
  @Binding var adding: Bool
  let reload: () -> Void
  @State private var address = ""
  @State private var invalid = false

  var body: some View {
    VStack(alignment: .leading, spacing: Space.xs) {
      Button {
        adding.toggle()
        address = ""
        invalid = false
      } label: {
        HStack {
          BayText(strings.t("feeds.title"), variant: .footnote, weight: .medium, tone: .overWallpaper)
          Spacer()
          BayIconView(adding ? .close : .add, size: IconSize.inline, color: BayColor.muted)
        }.padding(.horizontal, Space.sm).frame(minHeight: 44).contentShape(Rectangle())
      }
      .accessibilityLabel(Text(verbatim: strings.t(adding ? "tabs.cancel" : "feeds.subscribe")))
      .accessibilityIdentifier("feeds-toggle")
      if adding {
        TextField(strings.t("feeds.address"), text: $address)
          .keyboardType(.URL).textInputAutocapitalization(.never).disableAutocorrection(true)
          .textFieldStyle(.roundedBorder).submitLabel(.done).onSubmit(subscribe)
          .accessibilityIdentifier("feeds-address")
        if invalid { BayText(strings.t("feeds.invalid"), variant: .footnote, tone: .danger) }
        Button { subscribe() } label: {
          BayText(strings.t("feeds.subscribe"), variant: .callout, weight: .medium, tone: .accent)
            .frame(minHeight: 44)
        }.accessibilityIdentifier("feeds-subscribe")
      }
      ForEach(folders, id: \.id) { folder in
        FeedRow(browser: browser, folder: folder, reload: reload)
      }
    }
  }

  private func subscribe() {
    guard app.store.subscribeFeed(space: space, url: address, now: AppModel.now()) != nil else {
      invalid = true
      return
    }
    app.telemetry.feedSubscribed(nowMs: AppModel.now())
    adding = false
    address = ""
    reload()
  }
}

private struct FeedRow: View {
  @EnvironmentObject private var app: AppModel
  @EnvironmentObject private var strings: Strings
  @Environment(\.scenePhase) private var phase
  @ObservedObject var browser: BrowserModel
  let folder: FeedFolder
  let reload: () -> Void
  @State private var expanded = false
  @State private var refreshing = false
  @State private var retry = 0
  @State private var handled = 0

  var body: some View {
    let unread = folder.entries.filter(\.unread).count
    HStack(spacing: Space.sm) {
      Button { expanded.toggle() } label: {
        HStack(spacing: Space.sm) {
          BayIconView(.folder, size: IconSize.small)
          BayText(folder.name, variant: .callout, weight: .medium).lineLimit(2)
          Spacer()
          if refreshing { ProgressView() }
          if unread > 0 { BayText(String(unread), variant: .caption, tone: .accent) }
          BayIconView(.chevron, size: IconSize.inline).rotationEffect(.degrees(expanded ? 90 : 0))
        }.frame(minHeight: 44).contentShape(Rectangle())
      }
      .accessibilityLabel(Text(verbatim: strings.t("pin.count", ["name": folder.name, "count": String(unread)])))
      .accessibilityIdentifier("feed-\(folder.id)")
      Menu {
        if !folder.paused {
          Button(strings.t("pageMenu.reload")) { retry += 1 }
            .disabled(refreshing).accessibilityIdentifier("feed-refresh-\(folder.id)")
        }
        Button(strings.t(folder.paused ? "settings.paused.resume" : "player.pause")) {
          app.store.setFeedPaused(id: folder.id, paused: !folder.paused)
          reload()
        }.accessibilityIdentifier("feed-pause-\(folder.id)")
        Button(strings.t("feeds.remove"), role: .destructive) {
          app.store.removeFeed(id: folder.id)
          reload()
        }.accessibilityIdentifier("feed-remove-\(folder.id)")
      } label: {
        BayIconView(.more, size: IconSize.small).frame(width: 44, height: 44)
      }.accessibilityLabel(Text(verbatim: strings.t("bar.more"))).accessibilityIdentifier("feed-menu-\(folder.id)")
    }
    .task(id: "\(phase)-\(folder.paused)-\(retry)") {
      guard phase == .active, !folder.paused else { return }
      while !Task.isCancelled {
        let manual = retry != handled
        handled = retry
        let store = app.store
        if let request = store.startFeed(id: folder.id, now: AppModel.now(), manual: manual) {
          refreshing = true
          let data = await FeedTransport.load(request)
          let now = AppModel.now()
          await Task.detached { store.finishFeed(request: request, body: data, now: now) }.value
          refreshing = false
          if !Task.isCancelled { reload() }
        }
        try? await Task.sleep(nanoseconds: 30_000_000_000)
      }
    }
    if folder.paused || folder.failed {
      BayText(strings.t(folder.paused ? "player.paused" : "feeds.failed"), variant: .footnote, tone: .overWallpaper)
    }
    if expanded {
      if folder.entries.isEmpty && !folder.failed && !refreshing {
        BayText(strings.t("folder.empty"), variant: .footnote, tone: .overWallpaper)
      }
      ForEach(folder.entries, id: \.id) { item in
        entry(item)
      }
    }
  }

  private func entry(_ item: FeedEntry) -> some View {
    let saved = app.pins.contains { $0.url == item.url }
    return HStack {
      Button {
        app.store.readFeedEntry(id: folder.id, entry: item.id)
        browser.openListed(item.url)
      } label: {
        BayText(item.title, variant: .callout, weight: item.unread ? .semibold : .regular)
          .multilineTextAlignment(.leading).lineLimit(3)
          .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
      }.accessibilityIdentifier("feed-open-\(folder.id)-\(item.id)")
      Button {
        _ = app.store.pinFeedEntry(id: folder.id, entry: item.id)
      } label: {
        BayIconView(saved ? .check : .pin, size: IconSize.small).frame(width: 44, height: 44)
      }.disabled(saved).accessibilityLabel(Text(verbatim: strings.t(saved ? "pin.pinned" : "pin.pinAs")))
        .accessibilityIdentifier("feed-save-\(folder.id)-\(item.id)")
    }.padding(.leading, Space.lg)
  }
}
