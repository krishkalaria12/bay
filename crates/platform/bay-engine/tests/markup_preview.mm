// Standalone host-compositor regression: no browser, windows, clipboard or engine framework.
#import <AppKit/AppKit.h>
#include <algorithm>
#include <cassert>
#include <chrono>
#include <cstdio>
#include <vector>

extern "C" void *bay_capture_preview_new(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t);
extern "C" bool bay_capture_preview_prepare(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t, uint8_t *, size_t);
extern "C" void *bay_capture_preview_from_baseline(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t, const uint8_t *, size_t);
extern "C" bool bay_capture_preview_draw(void *, const char *, double, uint8_t *, size_t);
extern "C" void bay_capture_preview_drop(void *);

extern "C" char *bay_capture_markup(const char *, const char *, double);

// Compare the interactive surface with an actual exported PNG, including a
// tagged wide-gamut capture. Use solid interiors for the scaled samples since
// the two resolutions antialias edges independently.
static void CheckExport(NSColorSpace *space, unsigned scale) {
  constexpr unsigned width = 640, height = 400;
  std::vector<uint8_t> source(width * height * 4, 255);
  auto cg = CGBitmapContextCreate(source.data(), width, height, 8, width * 4, space.CGColorSpace, kCGImageAlphaPremultipliedLast);
  auto image = CGBitmapContextCreateImage(cg);
  auto rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
  CGImageRelease(image);
  CGContextRelease(cg);
  NSString *path = [NSTemporaryDirectory() stringByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:@"png"]];
  assert([[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES]);
  const char *marks = R"([
    {"shape":{"kind":"stroke","points":[[50,50],[550,50]]},"color":"#FF3B30","width":20},
    {"shape":{"kind":"arrow","from":[50,120],"to":[550,120]},"color":"#34C759","width":6},
    {"shape":{"kind":"stroke","points":[[50,180],[550,180]]},"color":"#0A84FF","width":32,"highlighter":true},
    {"shape":{"kind":"text","at":[50,240],"size":80,"text":"Bay"},"color":"#1C1C1E"}
  ])";
  char *json = bay_capture_markup(path.UTF8String, marks, 4);
  assert(json);
  NSDictionary *result = [NSJSONSerialization JSONObjectWithData:[@(json) dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
  free(json);
  auto png = [NSBitmapImageRep imageRepWithData:[NSData dataWithContentsOfFile:result[@"path"]]];
  assert(png.pixelsWide == width && png.pixelsHigh == height);
  [NSFileManager.defaultManager removeItemAtPath:path error:nil];
  [NSFileManager.defaultManager removeItemAtPath:result[@"path"] error:nil];

  const unsigned w = width / scale, h = height / scale;
  std::vector<uint8_t> baseline(w * h * 4), out(baseline.size());
  assert(bay_capture_preview_prepare(source.data(), source.size(), width, height, w, h, baseline.data(), baseline.size()));
  NSData *profile = space.ICCProfileData;
  auto preview = bay_capture_preview_from_baseline(baseline.data(), baseline.size(), width, height, w, h,
                                                   static_cast<const uint8_t *>(profile.bytes), profile.length);
  assert(preview && bay_capture_preview_draw(preview, marks, 4, out.data(), out.size()));
  bay_capture_preview_drop(preview);
  auto sample = [&](unsigned x, unsigned y) {
    NSUInteger rgba[4] = {};
    [png getPixel:rgba atX:x y:y];
    size_t i = ((y / scale) * w + x / scale) * 4;
    for (int c = 0; c < 3; ++c) assert(abs(int(out[i + 2 - c]) - int(rgba[c])) <= 1);
  };
  sample(200, 50);
  sample(200, 120);
  sample(510, 130); // Within the arrow head sized by pixels per point.
  sample(200, 180);
  sample(200, 200);
  auto textBounds = [&](bool exported) {
    int lo = width, hi = 0, top = height, bottom = 0;
    int step = exported ? 1 : scale;
    for (int y = 220; y < height; y += step) for (int x = 0; x < 300; x += step) {
      NSUInteger rgba[4] = {};
      if (exported) [png getPixel:rgba atX:x y:y];
      if ((exported ? rgba[0] : out[((y / scale) * w + x / scale) * 4 + 2]) >= 128) continue;
      lo = std::min(lo, x); hi = std::max(hi, x); top = std::min(top, y); bottom = std::max(bottom, y);
    }
    assert(hi > lo && bottom > top);
    return std::vector<int>{lo, hi, top, bottom};
  };
  auto a = textBounds(true), b = textBounds(false);
  for (int i = 0; i < 4; ++i) assert(abs(a[i] - b[i]) <= int(scale) * 2);
}

int main() {
  @autoreleasepool {
    for (NSColorSpace *space in @[NSColorSpace.sRGBColorSpace, NSColorSpace.displayP3ColorSpace]) {
      CheckExport(space, 1);
      CheckExport(space, 2);
    }
    std::vector<uint8_t> source(16 * 16 * 4);
    for (size_t y = 0; y < 16; ++y) for (size_t x = 0; x < 16; ++x) {
      const size_t i = (y * 16 + x) * 4;
      source[i] = x >= 8 ? 255 : 0; source[i + 2] = x < 8 ? 255 : 0;
      source[i + 3] = y < 8 ? 255 : x < 8 ? 128 : 0;
    }
    assert(!bay_capture_preview_new(source.data(), source.size() - 1, 16, 16, 16, 16));
    assert(!bay_capture_preview_new(source.data(), source.size(), 16, 16, 2048, 2048));
    std::vector<uint8_t> baseline(source.size());
    assert(bay_capture_preview_prepare(source.data(), source.size(), 16, 16, 16, 16, baseline.data(), baseline.size()));
    void *preview = bay_capture_preview_from_baseline(baseline.data(), baseline.size(), 16, 16, 16, 16, nullptr, 0);
    assert(preview);
    std::vector<uint8_t> out(source.size());
    assert(bay_capture_preview_draw(preview, "[]", 1, out.data(), out.size()));
    auto pixel = [&](size_t x, size_t y, unsigned b, unsigned g, unsigned r, unsigned a) {
      const size_t i = (y * 16 + x) * 4;
      assert(abs(int(out[i]) - int(b)) <= 1 && abs(int(out[i + 1]) - int(g)) <= 1 &&
             abs(int(out[i + 2]) - int(r)) <= 1 && abs(int(out[i + 3]) - int(a)) <= 1);
    };
    pixel(2, 2, 0, 0, 255, 255); pixel(12, 2, 255, 0, 0, 255);
    pixel(2, 12, 0, 0, 255, 128); pixel(12, 12, 0, 0, 0, 0);
    const char *mark = R"([{"shape":{"kind":"stroke","points":[[0,4],[16,4]]},"color":"#FFFF00","width":8,"highlighter":true}])";
    assert(bay_capture_preview_draw(preview, mark, 1, out.data(), out.size()));
    pixel(2, 4, 0, 0, 255, 255); pixel(12, 4, 158, 0, 0, 255);
    assert(bay_capture_preview_draw(preview, "[]", 1, out.data(), out.size()));
    pixel(12, 4, 255, 0, 0, 255); // Removing a draft restores the cached baseline.
    bay_capture_preview_drop(preview);
    puts("channel, orientation, straight alpha, multiply and draft reset passed");

    source.assign(4000 * 3000 * 4, 255);
    auto started = std::chrono::steady_clock::now();
    baseline.assign(1400 * 1050 * 4, 0);
    assert(bay_capture_preview_prepare(source.data(), source.size(), 4000, 3000, 1400, 1050, baseline.data(), baseline.size()));
    const auto create_ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - started).count();
    std::fill(source.begin(), source.end(), 0);
    source.clear(); source.shrink_to_fit(); // The original source is gone before the UI installs its surface.
    started = std::chrono::steady_clock::now();
    preview = bay_capture_preview_from_baseline(baseline.data(), baseline.size(), 4000, 3000, 1400, 1050, nullptr, 0);
    assert(preview);
    const auto install_ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - started).count();
    baseline.clear(); baseline.shrink_to_fit();
    NSMutableArray *points = [NSMutableArray array];
    for (int i = 0; i < 256; ++i) [points addObject:@[@(i * 15), @(100 + i * 10)]];
    NSData *json = [NSJSONSerialization dataWithJSONObject:@[@{@"shape":@{@"kind":@"stroke", @"points":points}, @"color":@"#FFFF00", @"width":@40, @"highlighter":@YES}] options:0 error:nil];
    NSString *marks = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
    std::vector<double> times;
    for (int i = 0; i < 60; ++i) {
      started = std::chrono::steady_clock::now();
      std::vector<uint8_t> frame(1400 * 1050 * 4);
      assert(bay_capture_preview_draw(preview, marks.UTF8String, 2, frame.data(), frame.size()));
      assert(frame[0] == 255 && frame[1] == 255 && frame[2] == 255 && frame[3] == 255);
      times.push_back(std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - started).count());
    }
    bay_capture_preview_drop(preview);
    std::sort(times.begin(), times.end());
    printf("4000x3000 source, 1400x1050 viewport, 256-point draft, 60 frames: worker prepare %.2f ms; UI install %.2f ms; median %.2f ms; p95 %.2f ms; max %.2f ms; frame bytes %u\n",
           create_ms, install_ms, times[30], times[57], times.back(), 1400 * 1050 * 4);
  }
}
