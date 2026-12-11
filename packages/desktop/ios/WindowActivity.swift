import AppKit

/// The web page a regular browser window offers to another device.
enum WindowActivity {
  static func set(_ window: NSWindow, url: String?, title: String?) {
    guard let url = url.flatMap(URL.init(string:)), ["http", "https"].contains(url.scheme?.lowercased() ?? "") else {
      window.userActivity?.invalidate()
      window.userActivity = nil
      return
    }
    if let activity = window.userActivity, activity.webpageURL == url {
      activity.title = title
      return
    }
    window.userActivity?.invalidate()
    let activity = NSUserActivity(activityType: NSUserActivityTypeBrowsingWeb)
    activity.webpageURL = url
    activity.title = title
    activity.isEligibleForHandoff = true
    window.userActivity = activity
    if window.isKeyWindow { activity.becomeCurrent() }
  }
}
