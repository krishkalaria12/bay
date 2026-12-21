import AppKit

private let pinnedTileQueue = DispatchQueue(label: "bay.pinned-tile", qos: .userInitiated)

/// The same Core Animation tile renderer as DockSelection.swift, rasterized for GPUI's sidebar.
/// Image decoding, Core Image blur/glow shader work, and PNG encoding run off the main thread so
/// selecting a pinned tile or resizing the sidebar never stalls layout frames.
func registerPinnedTileServices() {
  MacServices.on("pinnedTile.render") { args, reply in
    guard let source = IconSource(uri: args["image"] as? String, emoji: args["emoji"] as? String)
    else { return reply(nil) }
    let width = max(1, min(400, args["width"] as? Double ?? 50))
    let height = max(1, min(100, args["height"] as? Double ?? 41))
    let dark = args["dark"] as? Bool ?? false
    let glass = args["glass"] as? Bool ?? false
    let scale = 2.0

    pinnedTileQueue.async {
      guard let theme = DockSelectionView.prepare(source: source, glass: glass) else {
        return reply(nil)
      }
      let template: Bool
      if case .template = theme { template = true } else { template = false }

      DispatchQueue.main.async {
        let view = DockSelectionView(frame: NSRect(x: 0, y: 0, width: width, height: height))
        view.configure(source: source, dark: dark, glass: glass, theme: theme)
        guard let context = CGContext(
          data: nil, width: Int(ceil(width * scale)), height: Int(ceil(height * scale)), bitsPerComponent: 8, bytesPerRow: 0,
          space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return reply(nil) }
        context.scaleBy(x: scale, y: scale)
        view.layoutSubtreeIfNeeded()
        view.layer?.render(in: context)
        guard let cgImage = context.makeImage() else { return reply(nil) }

        pinnedTileQueue.async {
          guard let png = NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:]) else {
            return reply(nil)
          }
          reply(["png": png.base64EncodedString(), "template": template])
        }
      }
    }
  }
}
