import AppKit

/// The Mac services only Swift can reach (Apple's Swift-only frameworks, WebKit's tabs), asked from Rust by name with
/// JSON in and out (src/macos/swift.rs). Each area registers its own in `register…Services` (Registry.swift).
enum MacServices {
  typealias Reply = (Any?) -> Void
  typealias Handler = (_ args: [String: Any], _ reply: @escaping Reply) -> Void
  typealias CReply = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void
  typealias CEvent = @convention(c) (UnsafePointer<CChar>?, UnsafePointer<CChar>?) -> Void

  private static var handlers: [String: Handler] = [:]
  fileprivate static var events: CEvent?

  /// A service: called on the main thread; `reply` once, from any thread, with a JSON value or nil.
  static func on(_ name: String, _ handler: @escaping Handler) {
    handlers[name] = handler
  }

  /// A service that answers once its async work is done.
  static func onAsync(_ name: String, _ handler: @escaping (_ args: [String: Any]) async -> Any?) {
    on(name) { args, reply in Task { reply(await handler(args)) } }
  }

  /// Tells Rust something happened: `area.event`, heard by the area's subscriber (swift.rs subscribe).
  static func emit(_ name: String, _ payload: Any? = nil) {
    onMain { events?(name, json(payload)) }
  }

  fileprivate static func call(_ name: String, _ args: [String: Any], _ reply: @escaping Reply) {
    if handlers.isEmpty { registerMacServices() }
    guard let handler = handlers[name] else {
      NSLog("[Bay] no Swift service named %@", name)
      return reply(nil)
    }
    handler(args, reply)
  }

  fileprivate static func onMain(_ work: @escaping () -> Void) {
    if Thread.isMainThread { work() } else { DispatchQueue.main.async(execute: work) }
  }

  fileprivate static func json(_ value: Any?) -> String {
    guard let value, let data = try? JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed]) else { return "null" }
    return String(decoding: data, as: UTF8.self)
  }
}

@_cdecl("bay_swift_call")
func baySwiftCall(
  _ name: UnsafePointer<CChar>, _ args: UnsafePointer<CChar>, _ reply: MacServices.CReply, _ context: UnsafeMutableRawPointer?
) {
  let parsed = try? JSONSerialization.jsonObject(with: Data(String(cString: args).utf8))
  var answered = false
  MacServices.call(String(cString: name), parsed as? [String: Any] ?? [:]) { value in
    MacServices.onMain {
      guard !answered else { return }
      answered = true
      reply(context, MacServices.json(value))
    }
  }
}

@_cdecl("bay_swift_set_event_handler")
func baySwiftSetEventHandler(_ handler: MacServices.CEvent?) {
  MacServices.events = handler
}
