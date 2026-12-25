import BayCore
import UIKit
import WebKit

/// Bringing back a page whose web process died.
extension EngineView {
  var uptime: Int64 { Int64(CACurrentMediaTime() * 1000) }

  func cancelRecovery() {
    recovery.navigate()
    recoveryTimer?.cancel()
    drawCheck?.cancel()
    recoveryNavigation = nil
    if recoveryToken != nil || deferredLoss || needsReload {
      recoveryToken = nil
      deferredLoss = false
      needsReload = false
      emit(.renderer(.cancelled))
    }
  }

  func rendererLost() {
    // WebKit may reclaim several hidden pages together. Do not reload them all
    // behind the foreground page or run a draw watchdog on an invisible view.
    if !isActive && !needsReload {
      recoveryTimer?.cancel()
      drawCheck?.cancel()
      recoveryNavigation = nil
      deferredLoss = true
      emit(.renderer(.recovering))
      return
    }
    deferredLoss = false
    let safe = safeToRetry && !hasDraft && !hasTransfer && webView.url.map(isWebURL) == true
    applyRecovery(recovery.lost(safe: safe, now: uptime))
  }

  func applyRecovery(_ step: RendererStep) {
    guard step.action != .ignore else { return }
    recoveryTimer?.cancel()
    switch step.action {
    case .retry, .wait:
      if step.action == .retry {
        drawCheck?.cancel()
        // A new GET cannot replay a POST, including one buried in restored history.
        guard safeToRetry, !hasDraft, !hasTransfer, let url = webView.url, isWebURL(url) else {
          applyRecovery(recovery.lost(safe: false, now: uptime))
          return
        }
        recoveryToken = step.token
        emit(.renderer(.recovering))
        recoveryNavigation = webView.load(URLRequest(url: url))
      }
      recoveryTimer = Task { [weak self] in
        do { try await Task.sleep(nanoseconds: UInt64(step.delayMs) * 1_000_000) } catch { return }
        guard let self, self.recoveryToken == step.token else { return }
        if !self.isActive {
          self.deferredLoss = true
          self.drawCheck?.cancel()
          return
        }
        self.applyRecovery(self.recovery.check(token: step.token, drew: false, now: self.uptime))
      }
    case .recovered:
      recoveryToken = nil
      recoveryNavigation = nil
      emit(.renderer(.recovered))
    case .reload:
      drawCheck?.cancel()
      recoveryToken = nil
      recoveryNavigation = nil
      webView.stopLoading()
      guard !needsReload else { return }
      needsReload = true
      emit(.renderer(.stopped))
    case .ignore: break
    }
  }

  /// didFinish and estimatedProgress can both succeed for a white, stalled page.
  /// Require a composited thumbnail with visible contrast from the replacement
  /// document. The watchdog runs independently if the snapshot itself stalls.
  func verifyDraw(_ navigation: WKNavigation) {
    guard navigation === recoveryNavigation, let token = recoveryToken else { return }
    drawCheck?.cancel()
    drawCheck = Task { [weak self, weak navigation] in
      while !Task.isCancelled {
        do { try await Task.sleep(nanoseconds: 300_000_000) } catch { return }
        guard let self, self.recoveryToken == token, self.recoveryNavigation === navigation else { return }
        guard self.isActive, !self.webView.bounds.isEmpty else { continue }
        let config = WKSnapshotConfiguration()
        config.snapshotWidth = 96
        config.afterScreenUpdates = true
        guard let image = try? await self.webView.takeSnapshot(configuration: config).cgImage,
              !Task.isCancelled, self.recoveryToken == token, self.recoveryNavigation === navigation,
              Self.hasVisibleContent(image) else { continue }
        self.applyRecovery(self.recovery.check(token: token, drew: true, now: self.uptime))
        return
      }
    }
  }

  static func hasVisibleContent(_ image: CGImage) -> Bool {
    let side = 64
    var bytes = [UInt8](repeating: 0, count: side * side)
    return bytes.withUnsafeMutableBytes { buffer in
      guard let context = CGContext(data: buffer.baseAddress, width: side, height: side, bitsPerComponent: 8,
        bytesPerRow: side, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
      context.draw(image, in: CGRect(x: 0, y: 0, width: side, height: side))
      guard let min = buffer.min(), let max = buffer.max() else { return false }
      return max - min >= 8
    }
  }

  public func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    guard webView === self.webView else { return }
    endRefresh()
    rendererLost()
  }
}
