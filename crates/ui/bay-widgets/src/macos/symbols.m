// SF Symbols drawn by the system (decision D16): Apple's licence lets an app use them through AppKit, not ship them.
// A symbol is drawn at a point size, weight and scale into a premultiplied BGRA bitmap in one colour, for GPUI.
#import <AppKit/AppKit.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static NSFontWeight Weight(int weight) {
  switch (weight) {
    case 100: return NSFontWeightUltraLight;
    case 200: return NSFontWeightThin;
    case 300: return NSFontWeightLight;
    case 500: return NSFontWeightMedium;
    case 600: return NSFontWeightSemibold;
    case 700: return NSFontWeightBold;
    case 800: return NSFontWeightHeavy;
    case 900: return NSFontWeightBlack;
    default: return NSFontWeightRegular;
  }
}

// The symbol `name` at `points` (its font size) and `weight` (100–900), `pixel_scale` pixels to a point, filled with the
// colour (0–1, straight alpha): its BGRA pixels in *out (free with bay_symbol_free) and their size. False when the system
// has no symbol of that name.
bool bay_symbol_draw(const char *name, double points, int weight, double pixel_scale, double r, double g, double b, double a,
                     uint8_t **out, size_t *width, size_t *height) {
  @autoreleasepool {
    NSImage *symbol = [NSImage imageWithSystemSymbolName:@(name) accessibilityDescription:nil];
    if (!symbol) return false;
    NSImageSymbolConfiguration *config = [NSImageSymbolConfiguration configurationWithPointSize:points weight:Weight(weight)];
    symbol = [symbol imageWithSymbolConfiguration:config];
    NSSize size = symbol.size;
    size_t w = (size_t)ceil(size.width * pixel_scale), h = (size_t)ceil(size.height * pixel_scale);
    if (!w || !h) return false;
    uint8_t *pixels = calloc(w * h, 4);
    static CGColorSpaceRef space = NULL;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      space = CGColorSpaceCreateDeviceRGB();
    });
    CGContextRef context = CGBitmapContextCreate(pixels, w, h, 8, w * 4, space,
                                                 kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
    if (!context) {
      free(pixels);
      return false;
    }
    NSGraphicsContext *graphics = [NSGraphicsContext graphicsContextWithCGContext:context flipped:NO];
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = graphics;
    NSRect rect = NSMakeRect(0, 0, w, h);
    [symbol drawInRect:rect fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1];
    // The symbol's shape in the one colour asked for, as a tint (contentTintColor) gives it: source-in keeps none of
    // the template's own black, which source-atop mixed into a colour that isn't opaque.
    [[NSColor colorWithSRGBRed:r green:g blue:b alpha:a] set];
    NSRectFillUsingOperation(rect, NSCompositingOperationSourceIn);
    [NSGraphicsContext restoreGraphicsState];
    CGContextRelease(context);
    *out = pixels;
    *width = w;
    *height = h;
    return true;
  }
}

void bay_symbol_free(uint8_t *pixels) { free(pixels); }
