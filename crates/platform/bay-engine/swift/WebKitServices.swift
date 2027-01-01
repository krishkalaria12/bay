import AppKit
import WebKit

/// WebKit's side outside a page, from WebKitModule.swift: downloads, permissions, links to
/// other apps, cookies, private sessions, zoom and passkeys. The events go out as "webkit.onDownload", "webkit.onPermission" and
/// "webkit.onPermissionDismissed".
func registerWebKitServices() {
  let hub = WebKitHub.shared
  let text = { (args: [String: Any], key: String) in args[key] as? String ?? "" }

  MacServices.on(.webkitStart) { _, reply in
    hub.events = { MacServices.emit($0, $1) }
    hub.downloads.removeLeftoverStaging()
    reply(nil)
  }
  MacServices.on(.webkitResolvePermission) { args, reply in
    hub.resolvePermission(text(args, "id"), result: text(args, "result"), remember: args["remember"] as? Bool ?? false)
    reply(nil)
  }
  MacServices.on(.webkitDownloadCommand) { args, reply in
    hub.downloads.command(text(args, "action"), id: text(args, "id"))
    reply(nil)
  }
  MacServices.on(.webkitResolveExternalApp) { args, reply in
    hub.resolveExternalApp(text(args, "id"), open: args["open"] as? Bool ?? false, remember: args["remember"] as? Bool ?? false)
    reply(nil)
  }
  MacServices.on(.webkitExternalAppAllowances) { args, reply in reply(hub.externalAppAllowances(profile: text(args, "profile"))) }
  MacServices.on(.webkitRemoveExternalAppAllowance) { args, reply in
    hub.removeExternalAppAllowance(profile: text(args, "profile"), origin: text(args, "origin"), scheme: text(args, "scheme"))
    reply(nil)
  }
  MacServices.on(.webkitEndPrivateSession) { args, reply in
    hub.endPrivateSession(text(args, "session"))
    reply(nil)
  }
  MacServices.on(.webkitSitePermissions) { args, reply in
    reply(hub.sitePermissions(profile: text(args, "profile"), origin: text(args, "origin")))
  }
  MacServices.on(.webkitSetSitePermission) { args, reply in
    hub.setSitePermission(profile: text(args, "profile"), origin: text(args, "origin"), kind: text(args, "kind"), value: text(args, "value"))
    reply(nil)
  }
  MacServices.on(.webkitClearBrowsingData) { args, reply in
    hub.clearBrowsingData(profile: text(args, "profile"), types: args["types"] as? [String] ?? [], since: args["since"] as? Double ?? 0) {
      reply(nil)
    }
  }
  MacServices.on(.webkitSetFraudWarnings) { args, reply in
    hub.setFraudWarnings(args["on"] as? Bool ?? true)
    reply(nil)
  }
  MacServices.on(.webkitSetZoom) { args, reply in
    hub.setZoom(args["zoom"] as? Double ?? 1, profile: text(args, "profile"), host: text(args, "host"))
    reply(nil)
  }
  MacServices.on(.webkitPasskeyAccess) { _, reply in reply(WebKitPasskeys.access()) }
  MacServices.on(.webkitRequestPasskeyAccess) { _, reply in WebKitPasskeys.requestAccess { reply($0) } }
  registerSignInServices()
}

/// A site's cookies in either engine's store, for a page that switches engines (src/siteCookies.ts): read as a list of
/// cookies, or null when the engine couldn't; written with what to set and remove, answered with the counts. Chromium's
/// go to it as a secret it zeroes once parsed, as CefModule.swift sends them. Never a private window's.
private func registerSignInServices() {
  MacServices.on(.webkitSiteCookies) { args, reply in
    let profile = args["profile"] as? String ?? "", site = args["site"] as? String ?? ""
    guard !WebKitHub.isPrivate(profile) else { return reply(nil) }
    if args["engine"] as? String == "webkit" { return WebKitHub.shared.siteCookies(profile: profile, site: site) { reply($0) } }
    NNCoreEngineBridge.call("nn_cookies_site", profile: profile, args: json(["site": site])) { answer in
      reply((parsed(answer) as? [String: Any])?["cookies"])
    }
  }
  MacServices.on(.webkitApplySiteCookies) { args, reply in
    let profile = args["profile"] as? String ?? ""
    let set = args["set"] as? [[String: Any]] ?? [], remove = args["remove"] as? [[String: Any]] ?? []
    guard !WebKitHub.isPrivate(profile) else { return reply(nil) }
    if args["engine"] as? String == "webkit" {
      return WebKitHub.shared.applySiteCookies(profile: profile, set: set, remove: remove) { reply($0) }
    }
    var bytes = Data((json(["set": set, "remove": remove]) ?? "{}").utf8)
    bytes.append(0)
    NNCoreEngineBridge.callWithSecret("nn_cookies_apply", profile: profile, args: NSMutableData(data: bytes)) { reply(parsed($0)) }
  }
}

private func json(_ value: Any) -> String? {
  (try? JSONSerialization.data(withJSONObject: value)).map { String(decoding: $0, as: UTF8.self) }
}

private func parsed(_ answer: String?) -> Any? {
  answer.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) }
}
