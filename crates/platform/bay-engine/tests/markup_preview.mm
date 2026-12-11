// Standalone host-compositor regression: no browser, windows, clipboard or engine framework.
#import <AppKit/AppKit.h>
#include <algorithm>
#include <cassert>
#include <chrono>
#include <cstdio>
#include <vector>

extern "C" void *bay_capture_preview_new(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t);
extern "C" bool bay_capture_preview_prepare(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t, uint8_t *, size_t);
extern "C" void *bay_capture_preview_from_baseline(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, uint32_t);
extern "C" bool bay_capture_preview_draw(void *, const char *, double, uint8_t *, size_t);
extern "C" void bay_capture_preview_drop(void *);

int main() {
  @autoreleasepool {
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
    void *preview = bay_capture_preview_from_baseline(baseline.data(), baseline.size(), 16, 16, 16, 16);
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
    preview = bay_capture_preview_from_baseline(baseline.data(), baseline.size(), 4000, 3000, 1400, 1050);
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
