import AppKit

/// Settings › Sync's Recovery Kit (packages/sync/ios/Core/RecoveryKit.swift): the page as a PDF and its preview, drawn
/// from the words and the QR code's modules Rust gives (bay-sync's, the ones every Bay draws).
enum SyncKit {
  /// The QR code, `scale` points a module, with a one-module margin. `modules` is "0" and "1", row by row.
  static func qrCode(side: Int, modules: [UInt8], scale: CGFloat) -> CGImage? {
    guard side > 0, modules.count == side * side else { return nil }
    let unit = max(1, Int(scale)), width = (side + 2) * unit
    guard let context = CGContext(data: nil, width: width, height: width, bitsPerComponent: 8, bytesPerRow: width,
                                  space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
    else { return nil }
    context.setFillColor(gray: 1, alpha: 1)
    context.fill(CGRect(x: 0, y: 0, width: width, height: width))
    context.setFillColor(gray: 0, alpha: 1)
    for y in 0..<side {
      for x in 0..<side where modules[y * side + x] == UInt8(ascii: "1") {
        // Core Graphics counts rows from the bottom.
        context.fill(CGRect(x: (x + 1) * unit, y: (side - y) * unit, width: unit, height: unit))
      }
    }
    return context.makeImage()
  }

  static func pdf(words: [String], device: String, side: Int, modules: [UInt8]) -> Data {
    RecoveryKitPage.pdf(words: words, created: Date(), device: device, qr: qrCode(side: side, modules: modules, scale: 4))
  }

  /// The PDF's page as a PNG `width` points wide, at `scale` pixels a point.
  static func preview(_ pdf: Data, width: CGFloat, scale: CGFloat) -> Data? {
    guard let page = NSImage(data: pdf) else { return nil }
    let size = NSSize(width: width, height: width * page.size.height / page.size.width)
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width * scale), pixelsHigh: Int(size.height * scale),
                                     bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                     colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
    rep.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSColor.white.setFill()
    NSRect(origin: .zero, size: size).fill()
    page.draw(in: NSRect(origin: .zero, size: size))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])
  }

}

/// `syncKit.pdf` {words, device, side, modules} → the kit's PDF, base64; `syncKit.preview` {…, width, scale} → its page
/// as a PNG, base64.
func registerSyncServices() {
  func kit(_ args: [String: Any]) -> Data {
    SyncKit.pdf(words: args["words"] as? [String] ?? [], device: args["device"] as? String ?? "this Mac",
                side: args["side"] as? Int ?? 0, modules: Array((args["modules"] as? String ?? "").utf8))
  }
  MacServices.on("syncKit.pdf") { args, reply in reply(kit(args).base64EncodedString()) }
  MacServices.on("syncKit.preview") { args, reply in
    let preview = SyncKit.preview(kit(args), width: args["width"] as? CGFloat ?? 168, scale: args["scale"] as? CGFloat ?? 2)
    reply(preview?.base64EncodedString())
  }
}
