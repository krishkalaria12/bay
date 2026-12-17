#if BAY_LAB
import BayEngine
import SwiftUI

/// Only the lab app has these arguments or access to its disposable browser store.
@MainActor
enum ForegroundLab {
  static let options = UserDefaults.standard
  static var mode: String? {
    guard let mode = options.string(forKey: "bayMode"), ["minimal", "full"].contains(mode) else { return nil }
    return mode
  }
  static var seeded: Bool { mode != nil || options.bool(forKey: "bayMotion") }
  static var origin: String { options.string(forKey: "bayOrigin") ?? "http://127.0.0.1:1" }
  static var documents: URL { FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0] }

  static func seed() {
    guard seeded else { return }
    precondition(Bundle.main.bundleIdentifier == "in.krishkalaria.bay.mobile.native.lab")
    precondition(URL(string: origin)?.host == "127.0.0.1")
    let count = mode == nil ? 15 : options.string(forKey: "bayCapture") != nil ? 6 : 2
    for i in 1...(count + 1) { Engine.discardTabState("bay-\(i)") }
    let tabs: [[String: Any]] = (1...(count + 1)).map { i in
      ["id": "bay-\(i)", "spaceId": i <= count ? "personal" : "work", "title": "Entry \(i)",
       "url": "\(origin)/\(i)", "createdAt": i, "lastVisit": i]
    }
    let store: [String: Any] = [
      "version": 2, "tabs": tabs, "activeSpaceId": "personal", "activeTabId": "bay-\(count)",
      "activeTabIds": ["personal": "bay-\(count)", "work": "bay-\(count + 1)"],
      "spaces": [["id": "personal", "name": "Personal"], ["id": "work", "name": "Work"]],
      "preferences": ["welcomed": true, "openSearchOnLaunch": false],
    ]
    do {
      try JSONSerialization.data(withJSONObject: store).write(to: documents.appendingPathComponent("browser.json"), options: .atomic)
    } catch {
      preconditionFailure("Cannot seed lab session: \(error)")
    }
  }
}

@MainActor
final class FrameClock: NSObject {
  private var last = 0.0
  private(set) var intervals: [Double] = []

  @objc func tick(_ link: CADisplayLink) {
    if last != 0 { intervals.append((link.timestamp - last) * 1000) }
    last = link.timestamp
  }

  static func residentBytes() throws -> UInt64 {
    var info = mach_task_basic_info()
    var size = mach_msg_type_number_t(MemoryLayout.size(ofValue: info) / MemoryLayout<integer_t>.size)
    let result = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(size)) {
        task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &size)
      }
    }
    guard result == KERN_SUCCESS else { throw LabError.memory }
    return info.resident_size
  }
}

private enum LabError: Error {
  case seed, memory, frames, timeout(String)
}

struct ForegroundRun: View {
  @ObservedObject var browser: BrowserModel
  let mode: String
  let onSettings: () -> Void
  @State private var result = ""

  var body: some View {
    ZStack {
      if mode == "minimal" {
        PagesHost(browser: browser).ignoresSafeArea(edges: .bottom)
      } else {
        BrowserScreen(browser: browser, onSettings: onSettings)
      }
      if !result.isEmpty {
        Text(verbatim: result).accessibilityIdentifier("lab-result")
      }
    }
    .task {
      do {
        if let capture = ForegroundLab.options.string(forKey: "bayCapture") {
          result = try await browser.measureRetirement(burst: capture == "burst")
        } else {
          try await run()
          result = "complete"
        }
      } catch {
        result = String(describing: error)
      }
    }
  }

  private func waitForPage(_ path: String, scrolled: Bool = false) async throws {
    for _ in 0..<300 {
      if let tab = browser.activeTab, browser.mounted.first == tab.id {
        let script = "return location.pathname === '/\(path)' && !!document.getElementById('entry-250') && scrollY >= \(scrolled ? 1536 : 0)"
        if (try? await browser.view(for: tab).evaluate(script)) == "true" { return }
      }
      try await Task.sleep(nanoseconds: 50_000_000)
    }
    throw LabError.timeout(path)
  }

  private func run() async throws {
    let run = ForegroundLab.options.integer(forKey: "bayRun")
    let app = browser.app
    guard app.tabs.map(\.id) == ["bay-1", "bay-2"], app.activeTabId == "bay-2" else { throw LabError.seed }
    browser.refreshMounted()
    try await waitForPage("2")
    var rows: [[String: Any]] = []
    for phase in ["cold", "warm"] {
      for scenario in ["load", "scroll", "tabs", "spaces"] {
        let clock = FrameClock()
        let link = CADisplayLink(target: clock, selector: #selector(FrameClock.tick))
        link.preferredFramesPerSecond = UIScreen.main.maximumFramesPerSecond
        link.add(to: .main, forMode: .common)
        defer { link.invalidate() }
        try await Task.sleep(nanoseconds: 50_000_000)
        let path: String
        switch scenario {
        case "load":
          path = phase
          browser.navigate("bay-2", "\(ForegroundLab.origin)/\(path)")
        case "scroll":
          path = phase
          guard let tab = browser.activeTab else { throw LabError.seed }
          _ = try await browser.view(for: tab).evaluate("""
            let n=0; function frame(){ scrollTo(0, n++ * 32); if(n<=48) requestAnimationFrame(frame) }
            requestAnimationFrame(frame)
            """)
        case "tabs":
          path = "1"
          browser.activate("bay-1")
        default:
          path = "3"
          browser.switchSpace("work")
        }
        try await Task.sleep(nanoseconds: 1_050_000_000)
        try await waitForPage(path, scrolled: scenario == "scroll")
        link.invalidate()
        guard clock.intervals.count >= 10 else { throw LabError.frames }
        rows.append([
          "platform": "ios", "device": ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? UIDevice.current.model,
          "os": UIDevice.current.systemVersion, "refreshHz": UIScreen.main.maximumFramesPerSecond,
          "build": Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "debug",
          "scenario": scenario, "mode": mode, "phase": phase, "run": run,
          "framesMs": clock.intervals, "memoryKind": "RSS", "memoryBytes": try FrameClock.residentBytes(),
        ])
      }
      browser.switchSpace("personal")
      browser.activate("bay-2")
      try await waitForPage(phase)
    }
    let file = ForegroundLab.documents.appendingPathComponent("frames-\(mode)-\(run).json")
    try JSONSerialization.data(withJSONObject: rows).write(to: file, options: .atomic)
  }
}
#endif
