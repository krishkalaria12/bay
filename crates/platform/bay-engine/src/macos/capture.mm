// Capture's pictures (src/macos/capture.rs): the page's (NNCoreWebView captureImage, over CDP Page.captureScreenshot),
// and what packages/desktop/macos/Capture.swift and QuoteCard.swift do with them: the clipboard, Portrait's frame, Mark Up's
// marks drawn on, and quote cards. Pictures the app makes go to the temporary folder's Bay Captures, as the engine's do.
// Main thread only.
#import <AppKit/AppKit.h>
#include <algorithm>
#include <cmath>
#include <vector>

#import "NNCoreWebView.h"

#import "bay_page.h"

namespace {

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

id JsonValue(const char *json) {
  NSData *data = [Text(json) dataUsingEncoding:NSUTF8StringEncoding];
  return data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
}

char *JsonCopy(NSDictionary *value) {
  if (!value || ![NSJSONSerialization isValidJSONObject:value]) return nullptr;
  NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  NSString *json = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
  return json ? strdup(json.UTF8String) : nullptr;
}

// "#RRGGBB" or "#RRGGBBAA" (Capture.swift's NSColor(hex:)).
NSColor *HexColor(id value) {
  if (![value isKindOfClass:NSString.class]) return nil;
  NSString *s = [value stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
  if ([s hasPrefix:@"#"]) s = [s substringFromIndex:1];
  if (s.length != 6 && s.length != 8) return nil;
  unsigned long long v = 0;
  NSScanner *scanner = [NSScanner scannerWithString:s];
  if (![scanner scanHexLongLong:&v] || !scanner.isAtEnd) return nil;
  const unsigned long long rgba = s.length == 6 ? (v << 8) | 0xFF : v;
  return [NSColor colorWithSRGBRed:((rgba >> 24) & 0xFF) / 255.0
                             green:((rgba >> 16) & 0xFF) / 255.0
                              blue:((rgba >> 8) & 0xFF) / 255.0
                             alpha:(rgba & 0xFF) / 255.0];
}

NSArray<NSColor *> *HexColors(const char *json) {
  NSMutableArray<NSColor *> *colors = [NSMutableArray array];
  id list = JsonValue(json);
  if (![list isKindOfClass:NSArray.class]) return colors;
  for (id hex in list) {
    NSColor *color = HexColor(hex);
    if (color && colors.count < 8) [colors addObject:color];
  }
  return colors;
}

// A new file in the temporary folder's Bay Captures, where the engine's captures are.
NSURL *TemporaryPNG() {
  NSURL *dir = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:@"Bay Captures"] isDirectory:YES];
  [NSFileManager.defaultManager createDirectoryAtURL:dir withIntermediateDirectories:YES attributes:nil error:nil];
  return [dir URLByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:@"png"]];
}

// The image written as a PNG: its path and size in pixels, as JSON.
char *WritePNG(CGImageRef image) {
  if (!image) return nullptr;
  NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
  NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
  NSURL *file = TemporaryPNG();
  if (!png || ![png writeToURL:file atomically:YES]) return nullptr;
  return JsonCopy(@{@"path" : file.path, @"width" : @(CGImageGetWidth(image)), @"height" : @(CGImageGetHeight(image))});
}

CGImageRef LoadImage(const char *path) {
  NSData *data = [NSData dataWithContentsOfFile:Text(path)];
  NSBitmapImageRep *rep = data ? [NSBitmapImageRep imageRepWithData:data] : nil;
  return rep.CGImage;
}

CGContextRef Bitmap(size_t width, size_t height, CGColorSpaceRef preferred) {
  const uint32_t info = kCGImageAlphaPremultipliedLast;
  CGContextRef cg = preferred ? CGBitmapContextCreate(nullptr, width, height, 8, 0, preferred, info) : nullptr;
  if (cg) return cg;
  CGColorSpaceRef srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  cg = CGBitmapContextCreate(nullptr, width, height, 8, 0, srgb, info);
  CGColorSpaceRelease(srgb);
  return cg;
}

CGFloat Number(id value, CGFloat fallback) {
  return [value isKindOfClass:NSNumber.class] ? [value doubleValue] : fallback;
}

CGPoint PointOf(id value) {
  if (![value isKindOfClass:NSArray.class] || [value count] != 2) return CGPointZero;
  return CGPointMake(Number(value[0], 0), Number(value[1], 0));
}

}  // namespace

// The page's picture (captureImage): options {clip, beyond, fullPage, pixelRatio}; `done` gets {path, width, height} as
// JSON, or NULL when the page didn't paint in time.
extern "C" void bay_capture_page_image(void *page, const char *options, void *context, void (*done)(void *, const char *)) {
  NSDictionary *parsed = JsonValue(options);
  if (![parsed isKindOfClass:NSDictionary.class]) parsed = @{};
  [(__bridge NSView<BayPage> *)page captureImage:parsed
                                    completion:^(NSDictionary *image) {
                                      char *json = JsonCopy(image);
                                      done(context, json);
                                      free(json);
                                    }];
}

// The page as it's shown, a PNG at the screen's scale (captureScreenshot): base64, or NULL.
extern "C" void bay_capture_page_screenshot(void *page, void *context, void (*done)(void *, const char *)) {
  [(__bridge NSView<BayPage> *)page captureScreenshot:^(NSString *png) {
    done(context, png.UTF8String);
  }];
}

// The page's pixels per point: its window's screen's scale.
extern "C" double bay_capture_backing_scale(void *page) {
  NSWindow *window = ((__bridge NSView *)page).window;
  return window ? window.backingScaleFactor : (NSScreen.mainScreen.backingScaleFactor ?: 2);
}

// The picture on the clipboard, as a copied image is: PNG and TIFF, for apps that read either (copyImage).
static bool CopyPng(NSData *data) {
  NSImage *image = data ? [[NSImage alloc] initWithData:data] : nil;
  if (!image) return false;
  NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
  [pasteboard clearContents];
  if (![pasteboard writeObjects:@[ image ]]) return false;
  [pasteboard setData:data forType:NSPasteboardTypePNG];
  return true;
}

// A picture file on the clipboard.
extern "C" bool bay_capture_copy_image(const char *path) {
  return CopyPng([NSData dataWithContentsOfFile:Text(path)]);
}

// A PNG given as base64 on the clipboard (the developer's screenshot).
extern "C" bool bay_capture_copy_png(const char *base64) {
  return CopyPng([[NSData alloc] initWithBase64EncodedString:Text(base64) options:0]);
}

// Capture in Portrait (CapturePortrait.render): the picture in a rounded frame with a soft shadow on a gradient of
// `colors` (JSON hex list), as a new PNG; its {path, width, height} as JSON (malloc'd), or NULL.
extern "C" char *bay_capture_portrait(const char *path, const char *colors, bool dark) {
  CGImageRef image = LoadImage(path);
  if (!image) return nullptr;
  const CGFloat w = CGImageGetWidth(image), h = CGImageGetHeight(image);
  // In the picture's pixels: a margin of a tenth of its shorter side, corners and shadow to match.
  const CGFloat pad = round(MIN(w, h) * 0.1);
  const CGFloat radius = round(MIN(w, h) * 0.025);
  const size_t width = (size_t)(w + pad * 2), height = (size_t)(h + pad * 2);
  CGContextRef cg = Bitmap(width, height, CGImageGetColorSpace(image));
  if (!cg) return nullptr;
  const CGRect canvas = CGRectMake(0, 0, width, height);

  // The backdrop: the space's colours top-left to bottom-right; one colour runs from lighter to darker.
  NSMutableArray<NSColor *> *stops = [HexColors(colors) mutableCopy];
  if (!stops.count) [stops addObject:dark ? [NSColor colorWithWhite:0.18 alpha:1] : [NSColor colorWithWhite:0.92 alpha:1]];
  if (stops.count == 1) {
    NSColor *only = [stops.firstObject colorUsingColorSpace:NSColorSpace.sRGBColorSpace] ?: stops.firstObject;
    stops = [@[ [only blendedColorWithFraction:0.35 ofColor:NSColor.whiteColor] ?: only, [only blendedColorWithFraction:0.2 ofColor:NSColor.blackColor] ?: only ]
        mutableCopy];
  }
  NSMutableArray *cgColors = [NSMutableArray array];
  CGFloat *locations = (CGFloat *)calloc(stops.count, sizeof(CGFloat));
  for (NSUInteger i = 0; i < stops.count; i++) {
    [cgColors addObject:(__bridge id)([stops[i] colorUsingColorSpace:NSColorSpace.sRGBColorSpace] ?: stops[i]).CGColor];
    locations[i] = (CGFloat)i / (CGFloat)(stops.count - 1);
  }
  CGColorSpaceRef srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGGradientRef gradient = CGGradientCreateWithColors(srgb, (__bridge CFArrayRef)cgColors, locations);
  free(locations);
  if (gradient) {
    CGContextDrawLinearGradient(cg, gradient, CGPointMake(0, canvas.size.height), CGPointMake(canvas.size.width, 0), 0);
    CGGradientRelease(gradient);
  }
  CGColorSpaceRelease(srgb);

  const CGRect frame = CGRectMake(pad, pad, w, h);
  CGPathRef shape = CGPathCreateWithRoundedRect(frame, radius, radius, nullptr);
  // Its shadow, then the page clipped to the rounded frame, then a hairline rim.
  CGContextSaveGState(cg);
  CGContextSetShadowWithColor(cg, CGSizeMake(0, -pad * 0.12), pad * 0.5, [NSColor.blackColor colorWithAlphaComponent:dark ? 0.55 : 0.3].CGColor);
  CGContextAddPath(cg, shape);
  CGContextSetFillColorWithColor(cg, NSColor.whiteColor.CGColor);
  CGContextFillPath(cg);
  CGContextRestoreGState(cg);
  CGContextSaveGState(cg);
  CGContextAddPath(cg, shape);
  CGContextClip(cg);
  CGContextDrawImage(cg, frame, image);
  CGContextRestoreGState(cg);
  CGContextAddPath(cg, shape);
  CGContextSetStrokeColorWithColor(cg, [NSColor.whiteColor colorWithAlphaComponent:dark ? 0.18 : 0.45].CGColor);
  CGContextSetLineWidth(cg, MAX(1, radius * 0.08));
  CGContextStrokePath(cg);
  CGPathRelease(shape);

  CGImageRef out = CGBitmapContextCreateImage(cg);
  CGContextRelease(cg);
  char *json = WritePNG(out);
  if (out) CGImageRelease(out);
  return json;
}

// MARK: - Mark Up

namespace {

NSDictionary *TextAttributes(CGFloat size, NSColor *color) {
  NSShadow *shadow = [[NSShadow alloc] init];
  CGFloat brightness = [color colorUsingColorSpace:NSColorSpace.deviceRGBColorSpace].brightnessComponent;
  shadow.shadowColor = [(brightness > 0.6 ? NSColor.blackColor : NSColor.whiteColor) colorWithAlphaComponent:0.55];
  shadow.shadowBlurRadius = size / 8;
  return @{
    NSFontAttributeName : [NSFont systemFontOfSize:size weight:NSFontWeightSemibold],
    NSForegroundColorAttributeName : color,
    NSShadowAttributeName : shadow,
  };
}

// One mark, in image pixels from the top-left of a flipped context (CaptureCanvasView.draw).
void DrawMark(NSDictionary *mark, CGContextRef context, CGFloat pixelsPerPoint) {
  NSDictionary *shape = [mark[@"shape"] isKindOfClass:NSDictionary.class] ? mark[@"shape"] : nil;
  NSColor *base = HexColor(mark[@"color"]) ?: NSColor.systemRedColor;
  const BOOL highlighter = [mark[@"highlighter"] boolValue];
  const CGFloat width = Number(mark[@"width"], 4);
  NSString *kind = shape[@"kind"];
  if (!shape || ![kind isKindOfClass:NSString.class]) return;
  NSColor *color = highlighter ? [base colorWithAlphaComponent:0.38] : base;
  CGContextSaveGState(context);
  CGContextSetStrokeColorWithColor(context, color.CGColor);
  CGContextSetFillColorWithColor(context, color.CGColor);
  CGContextSetLineWidth(context, width);
  CGContextSetLineCap(context, highlighter ? kCGLineCapSquare : kCGLineCapRound);
  CGContextSetLineJoin(context, kCGLineJoinRound);
  if (highlighter) CGContextSetBlendMode(context, kCGBlendModeMultiply);
  if ([kind isEqualToString:@"stroke"]) {
    NSArray *list = [shape[@"points"] isKindOfClass:NSArray.class] ? shape[@"points"] : @[];
    if (list.count == 1) {
      CGPoint p = PointOf(list[0]);
      CGContextFillEllipseInRect(context, CGRectMake(p.x - width / 2, p.y - width / 2, width, width));
    } else if (list.count > 1) {
      // Smoothed through the midpoints, as a pen's line looks.
      CGContextMoveToPoint(context, PointOf(list[0]).x, PointOf(list[0]).y);
      for (NSUInteger i = 1; i < list.count; i++) {
        CGPoint a = PointOf(list[i - 1]), b = PointOf(list[i]);
        CGContextAddQuadCurveToPoint(context, a.x, a.y, (a.x + b.x) / 2, (a.y + b.y) / 2);
      }
      CGPoint last = PointOf(list.lastObject);
      CGContextAddLineToPoint(context, last.x, last.y);
      CGContextStrokePath(context);
    }
  } else if ([kind isEqualToString:@"arrow"]) {
    CGPoint from = PointOf(shape[@"from"]), to = PointOf(shape[@"to"]);
    const CGFloat angle = atan2(to.y - from.y, to.x - from.x);
    const CGFloat head = MAX(width * 3.6, 14 * pixelsPerPoint);
    const CGFloat spread = M_PI / 7;
    CGContextMoveToPoint(context, from.x, from.y);
    CGContextAddLineToPoint(context, to.x - cos(angle) * head * 0.8, to.y - sin(angle) * head * 0.8);
    CGContextStrokePath(context);
    CGContextMoveToPoint(context, to.x, to.y);
    CGContextAddLineToPoint(context, to.x - cos(angle - spread) * head, to.y - sin(angle - spread) * head);
    CGContextAddLineToPoint(context, to.x - cos(angle + spread) * head, to.y - sin(angle + spread) * head);
    CGContextClosePath(context);
    CGContextFillPath(context);
  } else if ([kind isEqualToString:@"rect"] || [kind isEqualToString:@"oval"]) {
    CGPoint a = PointOf(shape[@"from"]), b = PointOf(shape[@"to"]);
    CGRect r = CGRectMake(MIN(a.x, b.x), MIN(a.y, b.y), fabs(a.x - b.x), fabs(a.y - b.y));
    if ([kind isEqualToString:@"oval"]) {
      CGContextStrokeEllipseInRect(context, r);
    } else {
      CGPathRef path = CGPathCreateWithRoundedRect(r, MIN(width, r.size.width / 2), MIN(width, r.size.height / 2), nullptr);
      CGContextAddPath(context, path);
      CGContextStrokePath(context);
      CGPathRelease(path);
    }
  } else if ([kind isEqualToString:@"text"] && [shape[@"text"] isKindOfClass:NSString.class]) {
    CGPoint at = PointOf(shape[@"at"]);
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:context flipped:YES];
    [shape[@"text"] drawAtPoint:at withAttributes:TextAttributes(Number(shape[@"size"], 28), base)];
    [NSGraphicsContext restoreGraphicsState];
  }
  CGContextRestoreGState(context);
}

}  // namespace

// Mark Up's Done (CaptureCanvasView.export): the picture with `marks` (JSON, markup.rs) drawn at full size, as a new PNG
// in the capture's colour space; its {path, width, height} as JSON (malloc'd), or NULL. `pixels_per_point` sizes the
// arrow heads as the view drew them.
extern "C" char *bay_capture_markup(const char *path, const char *marks, double pixels_per_point) {
  CGImageRef image = LoadImage(path);
  NSArray *list = JsonValue(marks);
  if (!image || ![list isKindOfClass:NSArray.class]) return nullptr;
  const size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
  CGContextRef cg = Bitmap(width, height, CGImageGetColorSpace(image));
  if (!cg) return nullptr;
  CGContextDrawImage(cg, CGRectMake(0, 0, width, height), image);
  // Marks are kept from the top-left.
  CGContextTranslateCTM(cg, 0, height);
  CGContextScaleCTM(cg, 1, -1);
  [NSGraphicsContext saveGraphicsState];
  NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:YES];
  for (id mark in list)
    if ([mark isKindOfClass:NSDictionary.class]) DrawMark(mark, cg, pixels_per_point);
  [NSGraphicsContext restoreGraphicsState];
  CGImageRef out = CGBitmapContextCreateImage(cg);
  CGContextRelease(cg);
  char *json = WritePNG(out);
  if (out) CGImageRelease(out);
  return json;
}

namespace {
// Display-sized baseline and work bitmap, made once from GPUI's already-decoded source pixels.
struct MarkupPreview {
  CGContextRef context;
  std::vector<uint8_t> baseline;
  size_t width, height;
  double scale_x, scale_y;
  bool opaque;
  ~MarkupPreview() { CGContextRelease(context); }
};

void *PreviewWithBitmap(CGContextRef cg, uint32_t source_width, uint32_t source_height, uint32_t width, uint32_t height) {
  auto *data = static_cast<uint8_t *>(CGBitmapContextGetData(cg));
  bool opaque = true;
  for (size_t i = 3; i < size_t(width) * height * 4; i += 4)
    if (data[i] != 255) { opaque = false; break; }
  return new MarkupPreview{cg, std::vector<uint8_t>(data, data + width * height * 4), width, height,
                           double(width) / source_width, double(height) / source_height, opaque};
}

CGContextRef PreviewBitmap(uint32_t width, uint32_t height, CGColorSpaceRef space = nullptr) {
  if (!width || !height || width > 2048 || height > 2048 || uint64_t(width) * height > 2097152) return nullptr;
  const uint32_t format = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
  if (space && CGColorSpaceGetModel(space) == kCGColorSpaceModelRGB) {
    if (auto cg = CGBitmapContextCreate(nullptr, width, height, 8, width * 4, space, format)) return cg;
  }
  CGColorSpaceRef srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGContextRef cg = CGBitmapContextCreate(nullptr, width, height, 8, width * 4, srgb, format);
  CGColorSpaceRelease(srgb);
  return cg;
}
}  // namespace

extern "C" void *bay_capture_preview_new(const uint8_t *source, size_t length, uint32_t source_width, uint32_t source_height,
                                          uint32_t width, uint32_t height) {
  if (!source || !source_width || !source_height || uint64_t(source_width) * source_height > SIZE_MAX / 4 ||
      uint64_t(source_width) * source_height * 4 != length ||
      !width || !height || width > 2048 || height > 2048 || uint64_t(width) * height > 2097152) return nullptr;
  CGColorSpaceRef srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  CGDataProviderRef provider = CGDataProviderCreateWithData(nullptr, source, length, nullptr);
  CGImageRef image = provider ? CGImageCreate(source_width, source_height, 8, 32, size_t(source_width) * 4, srgb,
                                             kCGBitmapByteOrder32Little | kCGImageAlphaFirst, provider, nullptr, false, kCGRenderingIntentDefault) : nullptr;
  if (provider) CGDataProviderRelease(provider);
  CGContextRef cg = image ? PreviewBitmap(width, height) : nullptr;
  CGColorSpaceRelease(srgb);
  if (!cg) { if (image) CGImageRelease(image); return nullptr; }
  CGContextSetInterpolationQuality(cg, kCGInterpolationHigh);
  CGContextDrawImage(cg, CGRectMake(0, 0, width, height), image);
  CGImageRelease(image);
  return PreviewWithBitmap(cg, source_width, source_height, width, height);
}

// Core Graphics only: may run on a worker while Rust owns the source bytes. No object or pointer crosses back.
extern "C" bool bay_capture_preview_prepare(const uint8_t *source, size_t length, uint32_t source_width, uint32_t source_height,
                                            uint32_t width, uint32_t height, uint8_t *out, size_t out_length) {
  if (!out || uint64_t(width) * height * 4 != out_length) return false;
  auto *preview = static_cast<MarkupPreview *>(bay_capture_preview_new(source, length, source_width, source_height, width, height));
  if (!preview) return false;
  memcpy(out, preview->baseline.data(), out_length);
  delete preview;
  return true;
}

extern "C" void *bay_capture_preview_from_baseline(const uint8_t *bytes, size_t length, uint32_t source_width, uint32_t source_height,
                                                    uint32_t width, uint32_t height,
                                                    const uint8_t *profile, size_t profile_length) {
  if (!bytes || !source_width || !source_height || uint64_t(width) * height * 4 != length) return nullptr;
  // The baseline and GPUI both carry the PNG's channel values unchanged. Match
  // export's working space when converting mark colors and blending highlights.
  CFDataRef data = profile && profile_length ? CFDataCreate(nullptr, profile, profile_length) : nullptr;
  CGColorSpaceRef space = data ? CGColorSpaceCreateWithICCData(data) : nullptr;
  if (data) CFRelease(data);
  CGContextRef cg = PreviewBitmap(width, height, space);
  if (space) CGColorSpaceRelease(space);
  if (!cg) return nullptr;
  memcpy(CGBitmapContextGetData(cg), bytes, length);
  return PreviewWithBitmap(cg, source_width, source_height, width, height);
}

extern "C" bool bay_capture_preview_draw(void *raw, const char *marks, double pixels_per_point, uint8_t *out, size_t length) {
  auto *preview = static_cast<MarkupPreview *>(raw);
  if (!preview || !out || length != preview->baseline.size() || !std::isfinite(pixels_per_point) || pixels_per_point <= 0) return false;
  NSArray *list = JsonValue(marks);
  if (![list isKindOfClass:NSArray.class]) return false;
  CGContextRef cg = preview->context;
  auto *data = static_cast<uint8_t *>(CGBitmapContextGetData(cg));
  memcpy(data, preview->baseline.data(), length);
  CGContextSaveGState(cg);
  CGContextTranslateCTM(cg, 0, preview->height);
  CGContextScaleCTM(cg, preview->scale_x, -preview->scale_y);
  [NSGraphicsContext saveGraphicsState];
  NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:YES];
  for (id mark in list)
    if ([mark isKindOfClass:NSDictionary.class]) DrawMark(mark, cg, pixels_per_point);
  [NSGraphicsContext restoreGraphicsState];
  CGContextRestoreGState(cg);
  if (preview->opaque) { memcpy(out, data, length); return true; }
  // GPUI sprites take straight-alpha BGRA; Core Graphics' bitmap is premultiplied BGRA.
  // Precompute 16.16 fixed-point reciprocals so each pixel uses multiply+shift instead of 3 divisions.
  static uint32_t kUnpremulScale[256];
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    kUnpremulScale[0] = 0;
    for (uint32_t a = 1; a < 256; ++a)
      kUnpremulScale[a] = ((255u << 16) + a / 2) / a;
  });
  for (size_t i = 0; i < length; i += 4) {
    const uint32_t alpha = data[i + 3];
    if (alpha == 255) {
      out[i] = data[i];
      out[i + 1] = data[i + 1];
      out[i + 2] = data[i + 2];
    } else if (alpha == 0) {
      out[i] = 0;
      out[i + 1] = 0;
      out[i + 2] = 0;
    } else {
      const uint32_t scale = kUnpremulScale[alpha];
      out[i] = static_cast<uint8_t>(std::min(255u, (uint32_t(data[i]) * scale + 0x8000u) >> 16));
      out[i + 1] = static_cast<uint8_t>(std::min(255u, (uint32_t(data[i + 1]) * scale + 0x8000u) >> 16));
      out[i + 2] = static_cast<uint8_t>(std::min(255u, (uint32_t(data[i + 2]) * scale + 0x8000u) >> 16));
    }
    out[i + 3] = static_cast<uint8_t>(alpha);
  }
  return true;
}

extern "C" void bay_capture_preview_drop(void *preview) { delete static_cast<MarkupPreview *>(preview); }

// MARK: - Quote cards

// A quote card (QuoteCard.render): the passage on a card in `colors` (JSON hex list) with the page's title and host,
// rendered at 2× by TextKit (RTL, emoji and unbroken words included), as a new PNG; {path, width, height} as JSON
// (malloc'd), or NULL when it can't be one (no text, too long or too tall, not a web page).
extern "C" char *bay_capture_quote_card(const char *text, const char *title, const char *url, const char *colors, bool dark) {
  NSString *quote = [Text(text) stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
  NSURL *source = [NSURL URLWithString:Text(url)];
  NSString *scheme = source.scheme.lowercaseString ?: @"";
  NSString *host = source.host ?: @"";
  __block NSUInteger characters = 0;
  [quote enumerateSubstringsInRange:NSMakeRange(0, quote.length)
                            options:NSStringEnumerationByComposedCharacterSequences
                         usingBlock:^(NSString *, NSRange, NSRange, BOOL *) {
                           characters++;
                         }];
  if (!characters || characters > 4000 || !([scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"]) || !host.length)
    return nullptr;
  NSString *trimmedTitle = [Text(title) stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
  NSString *name = trimmedTitle.length ? trimmedTitle : host;
  NSColor *ink = dark ? NSColor.whiteColor : [NSColor colorWithWhite:0.08 alpha:1];
  NSColor *secondary = [ink colorWithAlphaComponent:0.6];
  const CGFloat width = 720, margin = 64, textWidth = width - margin * 2;
  const CGFloat fontSize = characters <= 220 ? 34 : characters <= 700 ? 28 : 24;
  NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
  paragraph.lineSpacing = 6;
  paragraph.paragraphSpacing = 12;
  paragraph.lineBreakMode = NSLineBreakByWordWrapping;
  NSAttributedString *body = [[NSAttributedString alloc] initWithString:quote
                                                             attributes:@{
                                                               NSFontAttributeName : [NSFont systemFontOfSize:fontSize weight:NSFontWeightMedium],
                                                               NSForegroundColorAttributeName : ink,
                                                               NSParagraphStyleAttributeName : paragraph,
                                                             }];
  NSTextStorage *storage = [[NSTextStorage alloc] initWithAttributedString:body];
  NSLayoutManager *layout = [[NSLayoutManager alloc] init];
  NSTextContainer *container = [[NSTextContainer alloc] initWithContainerSize:NSMakeSize(textWidth, CGFLOAT_MAX)];
  container.lineFragmentPadding = 0;
  [storage addLayoutManager:layout];
  [layout addTextContainer:container];
  const NSRange glyphs = [layout glyphRangeForTextContainer:container];
  const CGFloat quoteHeight = ceil([layout usedRectForTextContainer:container].size.height);
  // Thousands of line breaks can be short in characters but enormous as an image.
  if (quoteHeight <= 0 || quoteHeight > 6000) return nullptr;
  const CGFloat quoteTop = 100;
  const CGFloat footerTop = quoteTop + quoteHeight + 32;
  const NSSize size = NSMakeSize(width, footerTop + 102);
  // Always 2×, whatever display the window is on.
  NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:nullptr
                                                                     pixelsWide:(NSInteger)(size.width * 2)
                                                                     pixelsHigh:(NSInteger)(size.height * 2)
                                                                  bitsPerSample:8
                                                                samplesPerPixel:4
                                                                       hasAlpha:YES
                                                                       isPlanar:NO
                                                                 colorSpaceName:NSDeviceRGBColorSpace
                                                                    bytesPerRow:0
                                                                   bitsPerPixel:0];
  NSGraphicsContext *graphics = bitmap ? [NSGraphicsContext graphicsContextWithBitmapImageRep:bitmap] : nil;
  if (!graphics) return nullptr;
  bitmap.size = size;
  [NSGraphicsContext saveGraphicsState];
  NSGraphicsContext.currentContext = graphics;
  CGContextRef cg = graphics.CGContext;
  CGContextScaleCTM(cg, 2, 2);
  CGContextTranslateCTM(cg, 0, size.height);
  CGContextScaleCTM(cg, 1, -1);
  NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:YES];

  NSArray<NSColor *> *backdrop = HexColors(colors);
  NSArray<NSColor *> *stops = backdrop.count ? backdrop : @[ [NSColor colorWithWhite:dark ? 0.22 : 0.85 alpha:1] ];
  NSGradient *gradient = [[NSGradient alloc] initWithColors:stops.count == 1 ? @[ stops[0], stops[0] ] : stops];
  [gradient drawInRect:NSMakeRect(0, 0, size.width, size.height) angle:35];
  NSRect panel = NSMakeRect(24, 24, width - 48, size.height - 48);
  NSBezierPath *shape = [NSBezierPath bezierPathWithRoundedRect:panel xRadius:20 yRadius:20];
  [(dark ? [NSColor colorWithWhite:0.08 alpha:0.94] : [NSColor colorWithWhite:1 alpha:0.94]) setFill];
  [shape fill];
  [[ink colorWithAlphaComponent:0.1] setStroke];
  shape.lineWidth = 1;
  [shape stroke];

  [@"“" drawAtPoint:NSMakePoint(margin - 3, 39)
          withAttributes:@{NSFontAttributeName : [NSFont systemFontOfSize:58 weight:NSFontWeightSemibold], NSForegroundColorAttributeName : secondary}];
  [layout drawBackgroundForGlyphRange:glyphs atPoint:NSMakePoint(margin, quoteTop)];
  [layout drawGlyphsForGlyphRange:glyphs atPoint:NSMakePoint(margin, quoteTop)];
  NSMutableParagraphStyle *footer = [[NSMutableParagraphStyle alloc] init];
  footer.lineBreakMode = NSLineBreakByTruncatingTail;
  [[name stringByReplacingOccurrencesOfString:@"\n" withString:@" "]
         drawInRect:NSMakeRect(margin, footerTop, textWidth, 23)
      withAttributes:@{
        NSFontAttributeName : [NSFont systemFontOfSize:16 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName : ink,
        NSParagraphStyleAttributeName : footer
      }];
  [host drawInRect:NSMakeRect(margin, footerTop + 29, textWidth - 50, 20)
      withAttributes:@{NSFontAttributeName : [NSFont systemFontOfSize:14], NSForegroundColorAttributeName : secondary, NSParagraphStyleAttributeName : footer}];
  [@"Bay" drawInRect:NSMakeRect(width - margin - 32, footerTop + 29, 32, 20)
      withAttributes:@{NSFontAttributeName : [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold], NSForegroundColorAttributeName : secondary}];
  [NSGraphicsContext restoreGraphicsState];

  NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
  NSURL *file = TemporaryPNG();
  if (!png || ![png writeToURL:file atomically:YES]) return nullptr;
  return JsonCopy(@{@"path" : file.path, @"width" : @(bitmap.pixelsWide), @"height" : @(bitmap.pixelsHigh)});
}

// One clipboard item carrying a quote card's picture and its source link (QuoteCard.Card.copy).
extern "C" bool bay_capture_copy_quote(const char *path, const char *url) {
  NSData *png = [NSData dataWithContentsOfFile:Text(path)];
  NSImage *image = png ? [[NSImage alloc] initWithData:png] : nil;
  NSString *link = Text(url);
  NSData *tiff = image.TIFFRepresentation;
  if (!tiff || !link.length) return false;
  NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
  if (![item setData:png forType:NSPasteboardTypePNG] || ![item setData:tiff forType:NSPasteboardTypeTIFF] ||
      ![item setString:link forType:NSPasteboardTypeURL] || ![item setString:link forType:NSPasteboardTypeString])
    return false;
  NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
  [pasteboard clearContents];
  return [pasteboard writeObjects:@[ item ]];
}
