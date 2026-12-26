import UIKit
import WebKit

/// Swipes through a page's history, Handoff, and the count of what the blocker stopped.
extension EngineView {
  /// Whether `url` is on another site than the page at `current`: hosts without "www." that neither equal nor nest.
  static func isAnotherSite(_ url: URL, from current: URL?) -> Bool {
    guard let target = url.host?.lowercased(), !target.isEmpty else { return false }
    guard let page = current?.host?.lowercased(), !page.isEmpty else { return true }
    let strip: (String) -> String = { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 }
    let (a, b) = (strip(target), strip(page))
    return !(a == b || a.hasSuffix(".\(b)") || b.hasSuffix(".\(a)"))
  }

  /// Offers the page on screen to the user's other Apple devices (C14); a private page, a hidden tab or no page
  /// offers nothing.
  func updateHandoff() {
    guard isActive, handoffFocused, !isPrivate, let url = webView.url, ["http", "https"].contains(url.scheme?.lowercased() ?? "") else {
      handoff?.invalidate()
      handoff = nil
      return
    }
    if handoff == nil { handoff = NSUserActivity(activityType: NSUserActivityTypeBrowsingWeb) }
    guard let handoff else { return }
    if handoff.webpageURL != url {
      handoff.webpageURL = url
      handoff.title = webView.title
    }
    handoff.becomeCurrent()
  }

  /// Reports every element whose load failed (an image, a script, a frame, a stylesheet), from every frame, in Bay's
  /// isolated world: DOM events reach every world, the page's own scripts can't see this one.
  static let failedLoadScript = """
    (() => {
      const kinds = { IMG: "image", SCRIPT: "script", IFRAME: "subdocument", LINK: "stylesheet", VIDEO: "media", AUDIO: "media", SOURCE: "media" };
      window.addEventListener("error", (event) => {
        const node = event.target;
        if (!node || node === window || !node.tagName) return;
        const url = node.currentSrc || node.src || node.href;
        if (!url) return;
        try { window.webkit.messageHandlers.bayBlocked.postMessage(JSON.stringify({ url: String(url), type: kinds[node.tagName] || "other" })); } catch (e) {}
      }, true);
    })();
    """

  /// A failed load the filter lists account for is one the blocker stopped (C2); each is counted once per page.
  func receiveBlocked(_ message: WKScriptMessage) {
    guard
      let text = message.body as? String,
      let object = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any],
      let address = object["url"] as? String,
      let page = webView.url,
      BayContentBlocker.shared.isBlocking(page),
      !blockedRequests.contains(address),
      BayContentBlocker.shared.blocks(address, source: page.absoluteString, type: object["type"] as? String ?? "other")
    else { return }
    blockedRequests.insert(address)
    emit(.blockedCount(blockedRequests.count))
  }

  // Bay's swipe: anywhere on the page, and past the first and last page of the tab's history at the edges. WebKit's
  // own edge swipe still moves through the history where there is one.

  override public func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
    guard recognizer === swipePan, let pan = recognizer as? UIPanGestureRecognizer else {
      return super.gestureRecognizerShouldBegin(recognizer)
    }
    let velocity = pan.velocity(in: webView)
    guard swipeMode != .off, abs(velocity.x) > abs(velocity.y) * 2 else { return false }
    let start = pan.location(in: webView).x
    let width = webView.bounds.width
    let rightwards = velocity.x > 0
    let fromEdge = rightwards ? start < 24 : start > width - 24
    // At the edges, WebKit's own swipe takes over wherever there is a page to go to.
    if fromEdge { return rightwards ? !webView.canGoBack : !webView.canGoForward }
    return swipeMode == .anywhere
  }

  public func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
    recognizer === swipePan && other === webView.scrollView.panGestureRecognizer
  }

  @objc func swipe(_ pan: UIPanGestureRecognizer) {
    let width = max(webView.bounds.width, 1)
    let translation = pan.translation(in: self).x
    let back = translation > 0
    let possible = back ? webView.canGoBack : webView.canGoForward
    switch pan.state {
    case .changed:
      // The page follows the finger, holding back where the swipe would leave the tab (or do nothing) rather than
      // move through its history.
      webView.transform = CGAffineTransform(translationX: possible ? translation : translation * 0.3, y: 0)
    case .ended, .cancelled, .failed:
      let velocity = pan.velocity(in: self).x
      let far = abs(translation) > width * 0.35
      let flicked = abs(translation) > 30 && abs(velocity) > 500 && translation * velocity > 0
      let committed = pan.state == .ended && (far || flicked)
      guard committed else {
        UIView.animate(withDuration: 0.25, delay: 0, usingSpringWithDamping: 1, initialSpringVelocity: 0) { self.webView.transform = .identity }
        return
      }
      UIImpactFeedbackGenerator(style: .medium).impactOccurred()
      if possible {
        UIView.animate(withDuration: 0.18, animations: {
          self.webView.transform = CGAffineTransform(translationX: back ? width : -width, y: 0)
          self.webView.alpha = 0
        }, completion: { _ in
          _ = back ? self.webView.goBack() : self.webView.goForward()
          self.webView.transform = .identity
          UIView.animate(withDuration: 0.2) { self.webView.alpha = 1 }
        })
      } else {
        UIView.animate(withDuration: 0.25, delay: 0, usingSpringWithDamping: 1, initialSpringVelocity: 0) { self.webView.transform = .identity }
        emit(.swipedPast(back ? .firstPage : .lastPage))
      }
    default:
      break
    }
  }
}

final class BayBlockedMessageProxy: NSObject, WKScriptMessageHandler {
  weak var view: EngineView?

  init(view: EngineView) {
    self.view = view
  }

  func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
    view?.receiveBlocked(message)
  }
}
