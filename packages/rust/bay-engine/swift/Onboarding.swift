import AppKit

private final class IntroBackdrop: NSView {
  let shader = PowerUpView()

  override init(frame: NSRect) {
    super.init(frame: frame)
    wantsLayer = true
    shader.autoresizingMask = [.width, .height]
    addSubview(shader)
  }

  required init?(coder: NSCoder) { return nil }

  func appearance(dark: Bool) {
    layer?.backgroundColor = (dark ? NSColor.black : NSColor(srgbRed: 254 / 255, green: 1, blue: 1, alpha: 1)).cgColor
    shader.alphaValue = dark ? 0.9 : 0.6
  }
}

/// Onboarding's shader, music and Dock adapters. System changes and audio are disabled in background checks.
private enum OnboardingServices {
  static var intros: [String: IntroBackdrop] = [:]
  static let testing = ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1"
}

func registerOnboardingServices() {
  MacServices.on("onboarding.reduceMotion") { _, reply in reply(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) }
  MacServices.on("onboarding.intro") { args, reply in
    let id = args["id"] as? String ?? ""
    let view = IntroBackdrop(frame: .zero)
    view.appearance(dark: args["dark"] as? Bool ?? false)
    view.shader.speed = 0.8
    view.shader.origin = 0.5
    view.shader.cornerRadius = 0
    view.shader.setPalette(["#0358F7", "#5092C7", "#E1E1FE", "#FFD400", "#FA3D1D", "#FD02F5"])
    OnboardingServices.intros[id] = view
    if !OnboardingServices.testing {
      IntroMusic.shared.play(cues: ["icon": 0.25, "letters": 1.15, "letterStep": 0.055, "letterCount": 3,
                                    "tagline": 1.93, "exit": 3.63, "end": 4.28], muted: args["muted"] as? Bool ?? false)
    }
    reply(["pointer": UInt(bitPattern: Unmanaged.passUnretained(view).toOpaque())])
  }
  MacServices.on("onboarding.mute") { args, reply in
    IntroMusic.shared.setMuted(args["muted"] as? Bool ?? false)
    reply(true)
  }
  MacServices.on("onboarding.introFrame") { args, reply in
    if let view = OnboardingServices.intros[args["id"] as? String ?? ""] {
      view.appearance(dark: args["dark"] as? Bool ?? false)
      view.alphaValue = args["opacity"] as? Double ?? 1
    }
    reply(true)
  }
  MacServices.on("onboarding.introSkip") { _, reply in
    IntroMusic.shared.stop(fade: 0.35)
    reply(true)
  }
  MacServices.on("onboarding.introStop") { args, reply in
    OnboardingServices.intros.removeValue(forKey: args["id"] as? String ?? "")
    IntroMusic.shared.stop(fade: 0.35)
    reply(true)
  }
  MacServices.on("onboarding.system") { args, reply in
    guard !OnboardingServices.testing else { return reply(["inDock": false]) }
    if args["addDock"] as? Bool == true { _ = DockTile.add() }
    reply(["inDock": DockTile.isInDock])
  }
}
