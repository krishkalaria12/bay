import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

if (process.platform !== "darwin") {
  console.log("Shadow color ownership requires CoreGraphics; skipped on this platform");
  process.exit(0);
}

const source = readFileSync(process.argv[2] ?? new URL("../../node_modules/react-native-macos/React/Views/RCTView.m", import.meta.url), "utf8");
const setterStart = source.indexOf("- (void)setShadowColor:");
const setterEnd = source.indexOf("- (void)setShadowOffset:", setterStart);
const deallocStart = source.indexOf("- (void)dealloc");

assert(setterStart >= 0 && setterEnd > setterStart, "RCTView shadow setter boundaries changed");

const setter = source.slice(setterStart, setterEnd);
const dealloc = deallocStart >= 0 ? source.slice(deallocStart, setterStart) : "";

// Compile the installed CF-pointer ownership methods. NSShadow and NSColor are deliberately absent so their
// caches cannot hide a borrowed CGColor's lifetime. The full app acceptance run exercises the rendering path.
const fixture = `
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#include <stdio.h>

@interface ShadowFixture : NSObject
@property(nonatomic, assign) CGColorRef shadowColor;
- (void)didUpdateShadow;
@end
@implementation ShadowFixture
- (void)didUpdateShadow {}
${dealloc}
${setter}
@end

#define CHECK(condition, message) do { if (!(condition)) { fprintf(stderr, "%s\\n", message); return 1; } } while (0)
int main(void) {
  @autoreleasepool {
    CGColorRef first = CGColorCreateGenericRGB(0.2, 0.3, 0.4, 1);
    CGColorRef second = CGColorCreateGenericRGB(0.6, 0.7, 0.8, 1);
    CFIndex firstCount = CFGetRetainCount(first), secondCount = CFGetRetainCount(second);
    ShadowFixture *view = [ShadowFixture new];
    view.shadowColor = first;
    CHECK(CFGetRetainCount(first) == firstCount + 1, "setter must retain the borrowed color");
    view.shadowColor = first;
    CHECK(CFGetRetainCount(first) == firstCount + 1, "same-pointer assignment must not leak a retain");
    view.shadowColor = second;
    CHECK(CFGetRetainCount(first) == firstCount, "replacement must release the previous color");
    CHECK(CFGetRetainCount(second) == secondCount + 1, "replacement must retain the next color");
    view.shadowColor = NULL;
    CHECK(CFGetRetainCount(second) == secondCount, "clearing must release the color");
    view.shadowColor = first;
    view = nil;
    CHECK(CFGetRetainCount(first) == firstCount, "deallocation must release the final color");
    CGColorRelease(first);
    CGColorRelease(second);
    puts("PASS: RCTView retains, replaces, clears and releases its shadow color");
  }
  return 0;
}
`;

const directory = mkdtempSync(join(tmpdir(), "bay-rct-shadow-"));

try {
  const file = join(directory, "shadow.m");
  const executable = join(directory, "shadow-check");
  writeFileSync(file, fixture);
  execFileSync("xcrun", ["clang", "-fobjc-arc", "-framework", "Foundation", "-framework", "CoreGraphics", file, "-o", executable], { stdio: "inherit" });
  execFileSync(executable, { stdio: "inherit" });
} finally {
  rmSync(directory, { recursive: true, force: true });
}
