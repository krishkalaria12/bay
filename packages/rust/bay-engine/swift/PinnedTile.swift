import AppKit

/// The same Core Animation tile renderer as DockSelection.swift, rasterized for GPUI's sidebar.
func registerPinnedTileServices() {
  MacServices.on("pinnedTile.render") { args, reply in
    guard let source = IconSource(uri: args["image"] as? String, emoji: args["emoji"] as? String),
      let image = source.load(), let theme = IconTheme.generate(image)
    else { return reply(nil) }
    let width = max(1, min(400, args["width"] as? Double ?? 50))
    let height = max(1, min(100, args["height"] as? Double ?? 41))
    let scale = 2.0
    let view = DockSelectionView(frame: NSRect(x: 0, y: 0, width: width, height: height))
    view.source = source
    view.dark = args["dark"] as? Bool ?? false
    view.glass = args["glass"] as? Bool ?? false
    view.strokeWidth = view.glass ? 1 : 3
    let template: Bool
    switch theme {
    case .blur:
      view.kind = "blur"
      template = false
    case let .template(fill, stroke):
      view.kind = "template"
      view.fill = NSColor(cgColor: fill)
      view.stroke = stroke.flatMap(NSColor.init(cgColor:))
      template = true
    }
    guard let context = CGContext(
      data: nil, width: Int(ceil(width * scale)), height: Int(ceil(height * scale)), bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return reply(nil) }
    context.scaleBy(x: scale, y: scale)
    view.layoutSubtreeIfNeeded()
    view.layer?.render(in: context)
    guard let image = context.makeImage(), let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    else { return reply(nil) }
    reply(["png": png.base64EncodedString(), "template": template])
  }
}
