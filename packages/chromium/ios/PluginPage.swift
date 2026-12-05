import AppKit
import WebKit

// A plugin's sandbox (lib/plugins): a WebKit page of its own at bay-plugin://<id>/__bay/host.html, shared by the
// React Native app's PluginsModule.swift and the desktop app's Plugins.swift. It reads only its plugin's files, under
// bay-plugins' content security policy, and talks to its owner through `message` and `post`.

private let pluginScheme = "bay-plugin"

enum PluginFolder {
  static func validId(_ id: String) -> Bool {
    (2...40).contains(id.count) && id.first?.isLowercase == true && !id.hasSuffix("-")
      && id.unicodeScalars.allSatisfy { ("a"..."z").contains($0) || ("0"..."9").contains($0) || $0 == "-" }
  }

  /// Bay's plugins folder: beside the app's documents (BAY_DATA_DIR in tests).
  static func root() throws -> URL {
    let dir: URL
    if let custom = ProcessInfo.processInfo.environment["BAY_DATA_DIR"] {
      dir = URL(fileURLWithPath: custom, isDirectory: true)
    } else {
      let base = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
      dir = base.appendingPathComponent(Bundle.main.bundleIdentifier ?? "Bay", isDirectory: true)
    }
    let root = dir.appendingPathComponent("Plugins", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
  }
}

/// Serves one plugin's files to its own page, and nothing else.
private final class PluginFiles: NSObject, WKURLSchemeHandler {
  let id: String
  init(id: String) { self.id = id }

  func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
    guard let url = task.request.url, url.scheme == pluginScheme, url.host == id,
          let root = try? PluginFolder.root().path,
          let file = NNCorePlugins.file(path: url.path, id: id, root: root),
          let data = file["data"] as? Data, let mime = file["mime"] as? String,
          let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: [
            "Content-Type": mime,
            "Content-Length": String(data.count),
            "Content-Security-Policy": NNCorePlugins.contentSecurityPolicy(),
            "Cache-Control": "no-store",
          ]) else {
      task.didFailWithError(URLError(.fileDoesNotExist))
      return
    }
    task.didReceive(response)
    task.didReceive(data)
    task.didFinish()
  }

  func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

final class PluginPage: NSObject, WKScriptMessageHandler, WKNavigationDelegate, WKUIDelegate {
  let id: String
  let web: WKWebView
  private let message: (PluginPage, String) -> Void
  private let ended: (PluginPage, String) -> Void

  init(id: String, message: @escaping (PluginPage, String) -> Void, ended: @escaping (PluginPage, String) -> Void) {
    self.id = id
    self.message = message
    self.ended = ended
    let config = WKWebViewConfiguration()
    config.websiteDataStore = .nonPersistent()
    config.setURLSchemeHandler(PluginFiles(id: id), forURLScheme: pluginScheme)
    config.preferences.javaScriptCanOpenWindowsAutomatically = false
    config.mediaTypesRequiringUserActionForPlayback = .all
    config.suppressesIncrementalRendering = true
    web = WKWebView(frame: NSRect(x: 0, y: 0, width: 1, height: 1), configuration: config)
    super.init()
    // The content controller holds this page until stop() removes the handler.
    config.userContentController.add(self, name: "bay")
    web.navigationDelegate = self
    web.uiDelegate = self
  }

  func load() {
    guard let url = URL(string: "\(pluginScheme)://\(id)/__bay/host.html") else { return }
    web.load(URLRequest(url: url))
  }

  func stop() {
    web.configuration.userContentController.removeScriptMessageHandler(forName: "bay")
    web.stopLoading()
    web.navigationDelegate = nil
    web.uiDelegate = nil
    // A blank page ends the plugin's script and frees its content process.
    web.loadHTMLString("", baseURL: nil)
  }

  func post(_ message: String) {
    web.callAsyncJavaScript("window.__bayDeliver && window.__bayDeliver(message)", arguments: ["message": message], in: nil, in: .page) { _ in }
  }

  func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
    guard message.frameInfo.isMainFrame, let text = message.body as? String, text.utf8.count <= 8 * 1024 * 1024 else { return }
    self.message(self, text)
  }

  // Its own files only: no other page, no link opened elsewhere.
  func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
    let url = action.request.url
    decisionHandler(url?.scheme == pluginScheme && url?.host == id ? .allow : .cancel)
  }

  func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction,
               windowFeatures: WKWindowFeatures) -> WKWebView? { nil }

  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    ended(self, "crashed")
  }

  func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
    ended(self, "didn't start")
  }

  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
    ended(self, "didn't start")
  }
}

