import Foundation
import MediaPlayer

/// WebKit doesn't populate Now Playing for WKWebView media the way AVPlayer does. Bay fills it from the
/// page's media report and clears it when playback goes away. The browser excludes private tabs.
final class BayMedia: NSObject {
  static let shared = BayMedia()

  /// Engine.start forwards these commands to the browser.
  var emit: ((String) -> Void)?

  private var registered = false

  /// Mirrors BayMedia.update: only playing media posts info that keeps the system controls alive.
  func update(title: String, site: String, playing: Bool) {
    registerCommands()
    var info: [String: Any] = [
      MPMediaItemPropertyTitle: title,
      MPMediaItemPropertyArtist: site,
      MPMediaItemPropertyMediaType: MPMediaType.anyAudio.rawValue,
      MPNowPlayingInfoPropertyPlaybackRate: playing ? 1.0 : 0.0,
    ]
    // If WebKit is already driving playback (e.g. a fullscreen player), don't fight it with a stale position:
    // keep the previous elapsed time when we would otherwise reset the scrubber to zero.
    if let current = MPNowPlayingInfoCenter.default().nowPlayingInfo {
      if let elapsed = current[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double {
        info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = elapsed
        info[MPMediaItemPropertyPlaybackDuration] = (current[MPMediaItemPropertyPlaybackDuration] as? Double) ?? 0.0
      }
    }
    MPNowPlayingInfoCenter.default().nowPlayingInfo = info
  }

  func clear() {
    MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
  }

  /// The page handles play and pause through the same toggle.
  private func registerCommands() {
    guard !registered else { return }
    registered = true
    let center = MPRemoteCommandCenter.shared()
    let emit = { [weak self] (action: String) in self?.emit?(action) }
    let commands: [(MPRemoteCommand, String)] = [
      (center.playCommand, "toggle"), (center.pauseCommand, "toggle"), (center.togglePlayPauseCommand, "toggle"),
      (center.stopCommand, "stop"), (center.skipForwardCommand, "skip-forward"), (center.skipBackwardCommand, "skip-backward"),
    ]
    for (command, action) in commands {
      command.isEnabled = true
      command.addTarget { _ in
        DispatchQueue.main.async { emit(action) }
        return .success
      }
    }
    center.skipForwardCommand.preferredIntervals = [NSNumber(value: 10)]
    center.skipBackwardCommand.preferredIntervals = [NSNumber(value: 10)]
    center.changePlaybackPositionCommand.isEnabled = false
  }
}
