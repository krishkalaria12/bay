import AppKit

// The icon picked in Settings › Appearance (bay-app settings/panes/app_icon.rs), saved under NNAppIcon: "default" is
// the bundle's own icon, which the Dock shows by itself; any other id names artwork the app bundle holds as
// AppIcon<Id>.png (scripts/gpui/build-app.sh copies it). An id with no artwork shows the bundle's icon too.
private let defaultsKey = "NNAppIcon"

@objc(NNDockTilePlugIn)
final class NNDockTilePlugIn: NSObject, NSDockTilePlugIn {
  private var dockTile: NSDockTile?
  private var observer: NSObjectProtocol?

  private lazy var app: Bundle? = {
    let url = Bundle(for: NNDockTilePlugIn.self).bundleURL
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    return Bundle(url: url)
  }()

  private var cacheKey: String { "\(app?.bundleIdentifier ?? "app").\(defaultsKey)" }

  func setDockTile(_ dockTile: NSDockTile?) {
    if let observer { DistributedNotificationCenter.default().removeObserver(observer) }
    observer = nil
    self.dockTile = dockTile
    guard dockTile != nil, let app, let bundleId = app.bundleIdentifier else { return }

    observer = DistributedNotificationCenter.default().addObserver(
      forName: .init("\(bundleId).AppIconChanged"), object: nil, queue: .main
    ) { [weak self] note in
      guard let self, let id = note.userInfo?["icon"] as? String else { return }
      UserDefaults.standard.set(id, forKey: self.cacheKey)
      self.show(id)
    }
    let saved = CFPreferencesCopyAppValue(defaultsKey as CFString, bundleId as CFString) as? String
    show(saved ?? UserDefaults.standard.string(forKey: cacheKey) ?? "default")
  }

  private func show(_ id: String) {
    guard let dockTile else { return }
    if id != "default", let image = app?.image(forResource: "AppIcon\(id.capitalized)") {
      let view = NSImageView(frame: NSRect(origin: .zero, size: dockTile.size))
      view.image = image
      view.imageScaling = .scaleProportionallyUpOrDown
      dockTile.contentView = view
    } else {
      dockTile.contentView = nil
    }
    dockTile.display()
  }

  deinit {
    if let observer { DistributedNotificationCenter.default().removeObserver(observer) }
  }
}
