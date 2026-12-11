import Foundation

/// Telemetry's fixed app metadata and random identifiers. Sending uses the shared native request transport.
func registerTelemetryServices() {
  MacServices.on("telemetry.info") { _, reply in
    #if arch(arm64)
      let architecture = "arm64"
    #else
      let architecture = "x64"
    #endif
    reply([
      "$lib": "bay-telemetry", "$lib_version": "1", "$app_name": "Bay",
      "$app_version": Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0",
      "$app_build": Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "0",
      "$os": "macOS", "$os_version": ProcessInfo.processInfo.operatingSystemVersionString, "arch": architecture,
      "$process_person_profile": false, "$geoip_disable": true,
    ])
  }
  MacServices.on("telemetry.id") { _, reply in reply(UUID().uuidString.lowercased()) }
}
