import AppKit

/// Onboarding's music and Dock adapters; the intro's sweep is drawn in Rust. System changes and audio are disabled in
/// background checks.
private enum OnboardingServices {
  static let testing = ProcessInfo.processInfo.environment["BAY_BACKGROUND"] == "1"
}

func registerOnboardingServices() {
  MacServices.on("onboarding.reduceMotion") { _, reply in reply(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) }
  MacServices.on("onboarding.intro") { args, reply in
    if !OnboardingServices.testing {
      IntroMusic.shared.play(cues: ["icon": 0.25, "letters": 1.15, "letterStep": 0.055, "letterCount": 3,
                                    "tagline": 1.93, "exit": 3.63, "end": 4.28], muted: args["muted"] as? Bool ?? false)
    }
    reply(true)
  }
  MacServices.on("onboarding.mute") { args, reply in
    IntroMusic.shared.setMuted(args["muted"] as? Bool ?? false)
    reply(true)
  }
  MacServices.on("onboarding.introSkip") { _, reply in
    IntroMusic.shared.stop(fade: 0.35)
    reply(true)
  }
  MacServices.on("onboarding.introStop") { _, reply in
    IntroMusic.shared.stop(fade: 0.35)
    reply(true)
  }
  MacServices.on("onboarding.system") { args, reply in
    guard !OnboardingServices.testing else { return reply(["inDock": false]) }
    if args["addDock"] as? Bool == true { _ = DockTile.update(add: true) }
    reply(["inDock": DockTile.isInDock])
  }
}
