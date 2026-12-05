import AppKit
import ImageIO

/// Settings follows blocker changes made from any window.
func registerSettingsServices() {
  MacServices.on("settings.icon") { args, reply in
    guard let encoded = args["data"] as? String, let data = Data(base64Encoded: encoded), data.count <= 1_048_576,
          let source = CGImageSourceCreateWithData(data as CFData, nil),
          let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
          let width = properties[kCGImagePropertyPixelWidth] as? Int, let height = properties[kCGImagePropertyPixelHeight] as? Int,
          width > 0, height > 0, width <= 4096, height <= 4096 else { return reply(nil) }
    let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 32,
                                  kCGImageSourceCreateThumbnailWithTransform: true]
    guard let thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
          let png = NSBitmapImageRep(cgImage: thumbnail).representation(using: .png, properties: [:]) else { return reply(nil) }
    reply(png.base64EncodedString())
  }
  MacServices.on("settings.watch") { _, reply in
    SettingsChanges.watch()
    reply(true)
  }
}

private enum SettingsChanges {
  static var observer: NSObjectProtocol?

  static func watch() {
    guard observer == nil else { return }
    observer = NotificationCenter.default.addObserver(forName: .NNCoreContentBlockerChanged, object: nil, queue: .main) { _ in
      MacServices.emit("settings.blockerChanged")
    }
  }
}
