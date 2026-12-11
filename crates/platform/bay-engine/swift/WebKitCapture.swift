import AppKit
import WebKit

/// Capture's picture of a WebKit page (BayPage captureImage, as NNCoreWebView takes Chromium's over CDP): `clip` (x, y,
/// width, height in CSS px from the document's top-left; past the viewport with `beyond`), else the whole page with
/// `fullPage`, else the viewport. What the viewport shows is a snapshot; past it, the page is drawn from WebKit's PDF.
/// A PNG at `pixelRatio` pixels per CSS px, scaled down past a GPU texture's side: `{path, width, height}`, or nil.
enum WebKitCapture {
  static func capture(_ view: WKWebView?, options: [String: Any], completion: @escaping ([String: Any]?) -> Void) {
    guard let view, view.window != nil, !view.isHidden else { return completion(nil) }
    let ratio = max(1, (options["pixelRatio"] as? NSNumber)?.doubleValue ?? 2)
    var clip: CGRect?
    if let raw = options["clip"] {
      guard let values = raw as? [NSNumber], values.count == 4 else { return completion(nil) }
      clip = CGRect(x: values[0].doubleValue, y: values[1].doubleValue, width: values[2].doubleValue, height: values[3].doubleValue)
      guard let rect = clip, rect.width >= 1, rect.height >= 1, rect.minX.isFinite, rect.minY.isFinite else { return completion(nil) }
    }
    let whole = options["fullPage"] as? Bool == true && clip == nil
    // The page's scroll, its viewport's width in CSS px and its document's size: how CSS px map to the view's points.
    let measure = "[scrollX, scrollY, innerWidth, document.documentElement.scrollWidth, document.documentElement.scrollHeight]"
    view.evaluateJavaScript(measure) { value, _ in
      let numbers = (value as? [NSNumber])?.map(\.doubleValue) ?? []
      guard numbers.count == 5, numbers[2] > 0 else { return completion(nil) }
      let (scrollX, scrollY, points) = (numbers[0], numbers[1], view.bounds.width / numbers[2])
      let page = clip ?? (whole ? CGRect(x: 0, y: 0, width: numbers[3], height: numbers[4])
        : CGRect(x: scrollX, y: scrollY, width: numbers[2], height: view.bounds.height / points))
      let shown = CGRect(x: (page.minX - scrollX) * points, y: (page.minY - scrollY) * points, width: page.width * points, height: page.height * points)
      guard let context = canvas(page.size, ratio: ratio) else { return completion(nil) }
      if view.bounds.insetBy(dx: -0.5, dy: -0.5).contains(shown) {
        snapshot(view, rect: shown, into: context, completion: completion)
      } else {
        let inDocument = CGRect(x: page.minX * points, y: page.minY * points, width: shown.width, height: shown.height)
        pdf(view, rect: inDocument, into: context, completion: completion)
      }
    }
  }

  /// What the view shows in `rect` (its points), drawn over the canvas.
  private static func snapshot(_ view: WKWebView, rect: CGRect, into context: CGContext, completion: @escaping ([String: Any]?) -> Void) {
    let configuration = WKSnapshotConfiguration()
    configuration.rect = rect.intersection(view.bounds)
    guard !configuration.rect.isNull, configuration.rect.width >= 1, configuration.rect.height >= 1 else { return completion(nil) }
    configuration.snapshotWidth = NSNumber(value: Double(context.width) / (view.window?.backingScaleFactor ?? 2))
    view.takeSnapshot(with: configuration) { image, _ in
      guard let source = image?.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return completion(nil) }
      context.draw(source, in: CGRect(x: 0, y: 0, width: context.width, height: context.height))
      save(context.makeImage(), completion: completion)
    }
  }

  /// The document in `rect` (the view's points from the document's top-left), drawn from WebKit's PDF of it.
  private static func pdf(_ view: WKWebView, rect: CGRect, into context: CGContext, completion: @escaping ([String: Any]?) -> Void) {
    let configuration = WKPDFConfiguration()
    configuration.rect = rect
    view.createPDF(configuration: configuration) { result in
      guard case .success(let data) = result, let provider = CGDataProvider(data: data as CFData), let document = CGPDFDocument(provider),
        let first = document.page(at: 1)
      else { return completion(nil) }
      let box = first.getBoxRect(.mediaBox)
      guard box.width >= 1, box.height >= 1 else { return completion(nil) }
      context.setFillColor(CGColor(gray: 1, alpha: 1))
      context.fill(CGRect(x: 0, y: 0, width: context.width, height: context.height))
      context.scaleBy(x: CGFloat(context.width) / box.width, y: CGFloat(context.height) / box.height)
      context.translateBy(x: -box.minX, y: -box.minY)
      context.drawPDFPage(first)
      save(context.makeImage(), completion: completion)
    }
  }

  /// A canvas for `size` CSS px at `ratio`, scaled down to at most 16,000 px a side and 64 megapixels, as Chrome's is.
  static func canvas(_ size: CGSize, ratio: Double) -> CGContext? {
    guard size.width.isFinite, size.height.isFinite, size.width >= 1, size.height >= 1 else { return nil }
    let scale = min(ratio, 16000 / max(size.width, size.height), (64_000_000 / (size.width * size.height)).squareRoot())
    let width = max(1, Int((size.width * scale).rounded(.down)))
    let height = max(1, Int((size.height * scale).rounded(.down)))
    return CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                     space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
  }

  /// The PNG, in the temporary folder's Bay Captures as Chromium's captures are (a day's worth kept): its path and size.
  private static func save(_ image: CGImage?, completion: @escaping ([String: Any]?) -> Void) {
    guard let image else { return completion(nil) }
    DispatchQueue.global(qos: .userInitiated).async {
      let files = FileManager.default
      let folder = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true).appendingPathComponent("Bay Captures", isDirectory: true)
      try? files.createDirectory(at: folder, withIntermediateDirectories: true)
      let dayAgo = Date(timeIntervalSinceNow: -86400)
      for old in (try? files.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [] {
        if let modified = try? old.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate, modified < dayAgo {
          try? files.removeItem(at: old)
        }
      }
      let file = folder.appendingPathComponent(UUID().uuidString).appendingPathExtension("png")
      let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
      let saved = png.map { (try? $0.write(to: file, options: .atomic)) != nil } ?? false
      DispatchQueue.main.async { completion(saved ? ["path": file.path, "width": image.width, "height": image.height] : nil) }
    }
  }
}
