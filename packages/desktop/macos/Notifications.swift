import AppKit
import UserNotifications

final class NotificationHub: NSObject, UNUserNotificationCenterDelegate {
  static let shared = NotificationHub()

  var onResponse: ((String, String, [String: Any]) -> Void)?
  private var pending: [(String, String, [String: Any])] = []
  private var deliveries: [String: UUID] = [:]
  private var iconTasks: [String: URLSessionDataTask] = [:]
  private static let dismissibleCategory = "bay.dismissible"

  private var center: UNUserNotificationCenter { .current() }

  func install() {
    center.delegate = self
    center.setNotificationCategories([
      UNNotificationCategory(identifier: Self.dismissibleCategory, actions: [], intentIdentifiers: [], options: [.customDismissAction]),
    ])
  }

  func flushPending() {
    guard let onResponse else { return }
    pending.forEach(onResponse)
    pending = []
  }

  func permission(_ completion: @escaping (String) -> Void) {
    center.getNotificationSettings { settings in
      let status: String
      switch settings.authorizationStatus {
      case .authorized: status = "granted"
      case .denied: status = "denied"
      case .provisional, .ephemeral: status = "provisional"
      default: status = "notDetermined"
      }
      DispatchQueue.main.async { completion(status) }
    }
  }

  func requestPermission(_ completion: @escaping (Bool) -> Void) {
    center.requestAuthorization(options: [.alert, .sound, .badge]) { granted, _ in
      DispatchQueue.main.async { completion(granted) }
    }
  }

  func post(_ options: [String: Any], completion: @escaping (String?) -> Void) {
    let id = options["id"] as? String ?? UUID().uuidString
    iconTasks.removeValue(forKey: id)?.cancel()
    let generation = UUID()
    deliveries[id] = generation
    let content = UNMutableNotificationContent()
    content.title = options["title"] as? String ?? ""
    content.body = options["body"] as? String ?? ""
    if let subtitle = options["subtitle"] as? String { content.subtitle = subtitle }
    if options["silent"] as? Bool != true { content.sound = .default }
    if let origin = options["origin"] as? String { content.threadIdentifier = origin }
    if options["dismissible"] as? Bool == true { content.categoryIdentifier = Self.dismissibleCategory }
    var info: [String: Any] = [:]
    for key in ["tabId", "windowId", "origin", "data"] { if let v = options[key] { info[key] = v } }
    content.userInfo = info

    let deliver = { [self] in
      guard deliveries[id] == generation else { return completion(nil) }
      iconTasks.removeValue(forKey: id)
      center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { [self] error in
        DispatchQueue.main.async {
          guard self.deliveries[id] == generation else { return completion(nil) }
          self.deliveries.removeValue(forKey: id)
          completion(error == nil ? id : nil)
        }
      }
    }
    guard let icon = (options["icon"] as? String).flatMap(URL.init(string:)) else { return deliver() }
    let task = attachment(from: icon) { attachment in
      if let attachment { content.attachments = [attachment] }
      deliver()
    }
    iconTasks[id] = task
  }

  func remove(_ ids: [String]) {
    for id in ids {
      deliveries.removeValue(forKey: id)
      iconTasks.removeValue(forKey: id)?.cancel()
    }
    center.removeDeliveredNotifications(withIdentifiers: ids)
    center.removePendingNotificationRequests(withIdentifiers: ids)
  }

  private func attachment(from url: URL, completion: @escaping (UNNotificationAttachment?) -> Void) -> URLSessionDataTask? {
    if url.isFileURL {
      completion(try? UNNotificationAttachment(identifier: "icon", url: url))
      return nil
    }
    let task = URLSession.shared.dataTask(with: url) { data, response, _ in
      guard let data, !data.isEmpty else { return DispatchQueue.main.async { completion(nil) } }
      let ext = (response?.mimeType == "image/png" || url.absoluteString.hasPrefix("data:image/png")) ? "png"
        : (response?.suggestedFilename as NSString?)?.pathExtension.nonEmpty ?? "png"
      let file = FileManager.default.temporaryDirectory.appendingPathComponent("nn-notification-\(UUID().uuidString).\(ext)")
      do {
        try data.write(to: file)
        DispatchQueue.main.async {
          let icon = try? UNNotificationAttachment(identifier: "icon", url: file)
          if icon == nil { try? FileManager.default.removeItem(at: file) }
          completion(icon)
        }
      } catch {
        DispatchQueue.main.async { completion(nil) }
      }
    }
    task.resume()
    return task
  }

  // MARK: UNUserNotificationCenterDelegate

  func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
    completionHandler([.banner, .list, .sound])
  }

  func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping () -> Void) {
    let id = response.notification.request.identifier
    let info = response.notification.request.content.userInfo as? [String: Any] ?? [:]
    let action: String? = switch response.actionIdentifier {
    case UNNotificationDefaultActionIdentifier: "click"
    case UNNotificationDismissActionIdentifier: "close"
    default: nil
    }
    DispatchQueue.main.async { [self] in
      if let action {
        if action == "click" { NSApp.activate() }
        if let onResponse { onResponse(id, action, info) } else { pending.append((id, action, info)) }
      }
      completionHandler()
    }
  }
}

private extension String {
  var nonEmpty: String? { isEmpty ? nil : self }
}
