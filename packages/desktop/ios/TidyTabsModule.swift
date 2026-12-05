import ExpoModulesCore

/// `TidyTabs` for the React Native app, and the divider's wave.
public class TidyTabsModule: Module {
  public func definition() -> ModuleDefinition {
    Name("BayTidyTabs")

    // A function, not a constant: Apple Intelligence can be turned on, or finish downloading, while Bay runs.
    Function("modelStatus") { () -> String in TidyTabs.status() }

    AsyncFunction("group") { (prompt: String) async -> [[String: Any]]? in await TidyTabs.group(prompt) }

    View(TidySquiggleView.self) {
      Prop("running") { (view: TidySquiggleView, running: Bool) in view.running = running }
      Prop("color") { (view: TidySquiggleView, hex: String) in view.color = NSColor(hex: hex) }
    }
  }
}

/// The sidebar's divider while the model works: the line becomes a sine wave travelling left, and flattens back when the
/// answer is in. Numbers measured on Arc 1.171 (SquiggleDivider): 12.75 pt period, 3 pt high, 5 periods a second, 0.4 s in
/// and out.
final class TidySquiggleView: ExpoView {
  private static let period: CGFloat = 12.75
  private static let amplitude: CGFloat = 3
  private static let cyclesPerSecond = 5.0
  private static let ramp = 0.4

  private let wave = CAShapeLayer()

  var running = false {
    didSet {
      if running != oldValue { update(animated: true) }
    }
  }
  var color: NSColor? {
    didSet { wave.strokeColor = color?.cgColor }
  }

  required init(appContext: AppContext? = nil) {
    super.init(appContext: appContext)
    wantsLayer = true
    layer?.masksToBounds = true
    wave.fillColor = nil
    wave.lineWidth = 1
    wave.lineCap = .round
    wave.actions = ["position": NSNull(), "bounds": NSNull(), "path": NSNull(), "strokeColor": NSNull()]
    layer?.addSublayer(wave)
  }

  override func hitTest(_ point: NSPoint) -> NSView? { nil }

  override func setFrameSize(_ newSize: NSSize) {
    let changed = newSize != frame.size
    super.setFrameSize(newSize)
    guard changed else { return }
    wave.frame = CGRect(x: 0, y: 0, width: newSize.width + 2 * Self.period, height: newSize.height)
    update(animated: false)
  }

  /// One point per 0.5 pt, the same count flat or waving, so the path can animate point by point.
  private func path(amplitude: CGFloat) -> CGPath {
    let path = CGMutablePath()
    let mid = wave.bounds.height / 2
    path.move(to: CGPoint(x: 0, y: mid))
    var x: CGFloat = 0
    while x <= wave.bounds.width {
      path.addLine(to: CGPoint(x: x, y: mid + amplitude * sin(2 * .pi * x / Self.period)))
      x += 0.5
    }
    return path
  }

  private func update(animated: Bool) {
    guard wave.bounds.width > 0 else { return }
    let flat = path(amplitude: 0)
    let full = path(amplitude: Self.amplitude)
    let target = running ? full : flat
    if animated {
      let change = CABasicAnimation(keyPath: "path")
      change.fromValue = wave.presentation()?.path ?? (running ? flat : full)
      change.toValue = target
      change.duration = Self.ramp
      wave.add(change, forKey: "amplitude")
    }
    wave.path = target
    guard running else { return }
    let travel = CABasicAnimation(keyPath: "transform.translation.x")
    travel.fromValue = 0
    travel.toValue = -Self.period
    travel.duration = 1 / Self.cyclesPerSecond
    travel.repeatCount = .infinity
    wave.add(travel, forKey: "travel")
  }
}
