import AppKit
import ImageIO

/// Settings follows blocker changes made from any window.
func registerSettingsServices() {
  MacServices.on("settings.focusRing") { args, reply in
    let width = args["width"] as? Double ?? 0, height = args["height"] as? Double ?? 0
    let scale = args["scale"] as? Double ?? 2
    guard width.isFinite, height.isFinite, scale.isFinite, width > 0, height > 0,
          width <= 2048, height <= 2048, scale > 0, scale <= 4,
          let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(ceil((width + 12) * scale)),
                                        pixelsHigh: Int(ceil((height + 12) * scale)), bitsPerSample: 8, samplesPerPixel: 4,
                                        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return reply(nil) }
    bitmap.size = NSSize(width: width + 12, height: height + 12)
    guard let context = NSGraphicsContext(bitmapImageRep: bitmap) else { return reply(nil) }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    NSAppearance(named: args["dark"] as? Bool == true ? .darkAqua : .aqua)?.performAsCurrentDrawingAppearance {
      NSFocusRingPlacement.only.set()
      NSBezierPath(rect: NSRect(x: 6, y: 6, width: width, height: height)).fill()
    }
    NSGraphicsContext.restoreGraphicsState()
    reply(bitmap.representation(using: .png, properties: [:])?.base64EncodedString())
  }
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
  MacServices.on("settings.grouped") { args, reply in
    guard let number = args["n"] as? Double, number.isFinite else { return reply(nil) }
    reply(SettingsNumbers.formatter.string(from: NSNumber(value: number)))
  }
  MacServices.on("settings.watch") { _, reply in
    SettingsChanges.watch()
    reply(true)
  }
}

private enum SettingsChanges {
  static var observers: [NSObjectProtocol] = []

  static func watch() {
    guard observers.isEmpty else { return }
    observers.append(NotificationCenter.default.addObserver(forName: .NNCoreContentBlockerChanged, object: nil, queue: .main) { _ in
      MacServices.emit("settings.blockerChanged")
    })
    observers.append(NotificationCenter.default.addObserver(forName: NSColor.systemColorsDidChangeNotification, object: nil, queue: .main) { _ in
      MacServices.emit("settings.colorsChanged")
    })
    observers.append(NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main) { _ in
      MacServices.emit("settings.colorsChanged")
    })
  }
}

/// Hermes's `toLocaleString()`: the Mac's region, decimal style, at most three fraction digits.
private enum SettingsNumbers {
  static let formatter: NumberFormatter = {
    let formatter = NumberFormatter()
    formatter.locale = .autoupdatingCurrent
    formatter.numberStyle = .decimal
    formatter.maximumFractionDigits = 3
    return formatter
  }()
}
