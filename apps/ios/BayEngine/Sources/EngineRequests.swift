import UIKit
import WebKit

/// What a page asks: alerts, sign-ins and the camera or microphone, held until the shared sheet answers.
extension EngineView {
  public func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
               initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) {
    let id = UUID().uuidString
    pendingPageRequests[id] = { _, _ in completionHandler() }
    emitPageRequest(id: id, kind: .alert, message: message, defaultValue: nil)
  }

  public func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
               initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
    let id = UUID().uuidString
    pendingPageRequests[id] = { accepted, _ in completionHandler(accepted) }
    emitPageRequest(id: id, kind: .confirm, message: message, defaultValue: nil)
  }

  public func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?,
               initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (String?) -> Void) {
    let id = UUID().uuidString
    // WebKit takes the text the page gets: nothing when the sheet is dismissed.
    pendingPageRequests[id] = { accepted, value in
      completionHandler(accepted ? (value ?? "") : nil)
    }
    emitPageRequest(id: id, kind: .prompt, message: prompt, defaultValue: defaultText)
  }

  func emitPageRequest(id: String, kind: PageRequestKind, message: String, defaultValue: String?, realm: String? = nil,
                               externalUrl: String? = nil, permission: String? = nil) {
    emit(.pageRequest(PageRequest(
      id: id, kind: kind, message: String(message.prefix(2000)), defaultValue: defaultValue.map { String($0.prefix(2000)) },
      realm: realm.flatMap { $0.isEmpty ? nil : String($0.prefix(200)) }, externalUrl: externalUrl.map { String($0.prefix(2048)) },
      permission: permission, url: webView.url?.absoluteString ?? ""
    )))
  }

  /// The server's HTTP sign-in (Basic, Digest or NTLM), answered from the shared sheet. Server-trust challenges keep
  /// WebKit's own certificate validation.
  public func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge,
               completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
    let space = challenge.protectionSpace
    let signInMethods = [NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest, NSURLAuthenticationMethodNTLM]
    guard signInMethods.contains(space.authenticationMethod) else {
      completionHandler(.performDefaultHandling, nil)
      return
    }
    let id = UUID().uuidString
    pendingAuthRequests[id] = { credential in
      if let credential {
        completionHandler(.useCredential, credential)
      } else {
        completionHandler(.cancelAuthenticationChallenge, nil)
      }
    }
    emitPageRequest(id: id, kind: .auth, message: "", defaultValue: nil, realm: space.realm)
  }

  public func answerPageRequest(id: String, accepted: Bool, value: String?, username: String?, password: String?) {
    if let pending = pendingAuthRequests.removeValue(forKey: id) {
      // Kept for the session so the page's other requests don't ask again, never saved to disk.
      let credential = accepted ? URLCredential(user: username ?? "", password: password ?? "", persistence: .forSession) : nil
      pending(credential)
      return
    }
    pendingPageRequests.removeValue(forKey: id)?(accepted, value)
  }

  /// Camera and microphone (B7): the shared sheet asks before WebKit grants the page access. Location is WebKit's own
  /// system prompt, which uses the app's `NSLocationWhenInUseUsageDescription`.
  public func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin,
               initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType,
               decisionHandler: @escaping (WKPermissionDecision) -> Void) {
    let permission: String

    switch type {
    case .camera: permission = "camera"
    case .microphone: permission = "microphone"
    case .cameraAndMicrophone: permission = "camera-microphone"
    @unknown default:
      decisionHandler(.deny)
      return
    }
    let id = UUID().uuidString
    pendingPageRequests[id] = { accepted, _ in decisionHandler(accepted ? .grant : .deny) }
    emitPageRequest(id: id, kind: .permission, message: "", defaultValue: nil, permission: permission)
  }

  func cancelPageRequests() {
    let pending = pendingPageRequests
    pendingPageRequests.removeAll()
    for (_, handler) in pending { handler(false, nil) }

    let pendingAuth = pendingAuthRequests
    pendingAuthRequests.removeAll()
    for (_, handler) in pendingAuth { handler(nil) }
  }
}
