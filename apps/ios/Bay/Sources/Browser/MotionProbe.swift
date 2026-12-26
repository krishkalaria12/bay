#if BAY_LAB
import BayDesign
import SwiftUI

/// A marker inside the real card, so sampling sees presentation transforms,
/// ancestor alpha and scrolling instead of the animation's destination.
struct MotionProbe: UIViewRepresentable {
  static var firstResult: CGRect {
    get { MotionCapture.shared.firstResult }
    set { MotionCapture.shared.firstResult = newValue }
  }
  let name: String
  var interrupt: (() -> Void)?

  func makeUIView(context: Context) -> UIView {
    let view = UIView()
    view.isUserInteractionEnabled = false
    view.accessibilityElementsHidden = true
    return view
  }

  func updateUIView(_ view: UIView, context: Context) {
    guard UserDefaults.standard.bool(forKey: "bayMotion") else { return }
    let recorder = MotionCapture.shared
    recorder.views.setObject(view, forKey: name as NSString)
    if name == "card-14" { recorder.interrupt = interrupt }
  }
}

@MainActor
private final class MotionCapture {
  static let shared = MotionCapture()
  var firstResult: CGRect = .zero
  let views = NSMapTable<NSString, UIView>.strongToWeakObjects()
  var interrupt: (() -> Void)?
  private var link: CADisplayLink?
  private var scenario = ""
  private var frames: [[String: Any]] = []
  private var settle: [[String: Any]] = []
  private var beginning: CFTimeInterval = 0
  private var interrupted = false

  // A lab UI test lives in another process. Signals carry no arbitrary input.
  private init() {
    for action in ["close", "undo", "interrupt", "sheet", "finish"] {
      let signal = "in.krishkalaria.bay.lab.motion." + action
      CFNotificationCenterAddObserver(
        CFNotificationCenterGetDarwinNotifyCenter(), Unmanaged.passUnretained(self).toOpaque(),
        { _, _, name, _, _ in
          guard let signal = name?.rawValue as String? else { return }
          DispatchQueue.main.async { MotionCapture.shared.receive(signal) }
        }, signal as CFString, nil, .deliverImmediately)
    }
  }

  private func receive(_ signal: String) {
    guard let action = signal.split(separator: ".").last else { return }
    if action == "finish" {
      guard finish() else { return }
    } else {
      begin(String(action))
    }
    CFNotificationCenterPostNotification(
      CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName((signal + ".ready") as CFString), nil, nil, true)
  }

  private func begin(_ name: String) {
    link?.invalidate()
    scenario = name
    frames.removeAll(keepingCapacity: true)
    settle.removeAll(keepingCapacity: true)
    interrupted = false
    beginning = CACurrentMediaTime()
    let clock = CADisplayLink(target: self, selector: #selector(sample))
    let hz = Float(UIScreen.main.maximumFramesPerSecond)
    clock.preferredFrameRateRange = CAFrameRateRange(minimum: min(60, hz), maximum: hz, preferred: hz)
    clock.add(to: .main, forMode: .common)
    link = clock
  }

  private func position(_ name: String) -> (rect: CGRect, opacity: CGFloat, clipped: Bool)? {
    guard let view = views.object(forKey: name as NSString), let window = view.window,
          let layer = view.layer.presentation(), !layer.bounds.isEmpty,
          let root = window.layer.presentation() else { return nil }
    let rect = layer.convert(layer.bounds, to: root)
    var opacity: CGFloat = 1
    var clipped = false
    var ancestor: CALayer? = layer
    while let current = ancestor {
      opacity *= CGFloat(current.opacity)
      if current.masksToBounds {
        let viewport = current.convert(current.bounds, to: root)
        // Horizontal travel through the screen edge is the intended exit.
        clipped = clipped || rect.minY < viewport.minY - 1 || rect.maxY > viewport.maxY + 1
      }
      ancestor = current.superlayer
    }
    return (rect, opacity, clipped)
  }

  @objc private func sample(_ clock: CADisplayLink) {
    // Read the presentation layers at sampling time, including after missed callbacks.
    let elapsed = (CACurrentMediaTime() - beginning) * 1000
    guard elapsed >= 0, !interrupted else { return }
    guard elapsed < 10_000 else { clock.invalidate(); return }
    if scenario == "sheet" {
      let row = firstResult
      guard !row.isEmpty,
            let window = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first?.keyWindow,
            let root = window.rootViewController?.view else { return }
      // XCUI's keyboard element covers the keys alone. UIKit includes the
      // suggestion strip above them in the keyboard's actual occupied area.
      let keyboard = root.convert(root.keyboardLayoutGuide.layoutFrame, to: window)
      guard keyboard.height > window.safeAreaInsets.bottom else { return }
      // The field stands between the two, so this is how far the row is from its place over it.
      frames.append(["ms": elapsed, "gap": keyboard.minY - row.maxY - SearchSheet.gap * 2 - BarSize.button])
      return
    }
    guard let bar = position("bar"),
          let left = position("card-12"), let right = position("card-13") else { return }
    var record: [String: Any] = [
      "ms": elapsed, "barY": bar.rect.midY,
      "neighbors": [left.rect.midX, left.rect.midY, right.rect.midX, right.rect.midY],
    ]
    guard let card = position("card-14") else {
      if scenario == "close" && !frames.isEmpty { settle.append(record) }
      return
    }
    record["x"] = card.rect.midX
    record["y"] = card.rect.midY
    record["opacity"] = card.opacity
    // SwiftUI keeps transparent outgoing views mounted until the grid settles.
    record["clipped"] = card.opacity > 0 && card.clipped
    frames.append(record)
    // Leave the grid during the accepted close, before the tab is removed.
    // Waiting for XCUI to issue another tap would wait for the fade to finish.
    if scenario == "interrupt", card.opacity < 0.95 {
      interrupted = true
      interrupt?()
    }
  }

  private func finish() -> Bool {
    link?.invalidate()
    link = nil
    guard !frames.isEmpty, scenario != "interrupt" || interrupted else { return false }
    let report: [String: Any] = [
      "platform": "ios", "device": ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? UIDevice.current.model,
      "os": UIDevice.current.systemVersion, "build": Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "lab",
      "refreshHz": UIScreen.main.maximumFramesPerSecond,
      "scenario": scenario, "reducedMotion": UIAccessibility.isReduceMotionEnabled,
      "direction": scenario == "close" ? 1 : 0, "detached": interrupted,
      "frames": frames, "settle": settle, "removed": !settle.isEmpty,
    ]
    do {
      let directory = try FileManager.default.url(for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
      try JSONSerialization.data(withJSONObject: report).write(to: directory.appendingPathComponent("motion-\(scenario).json"), options: .atomic)
      return true
    } catch {
      return false
    }
  }
}
#endif
