// Filming shim, loaded only into the filming copy: its window sits past the right edge of the screen with a 4 pt
// sliver showing, and is captured there by id. The sliver has to be uncovered (a high level, clicks pass through):
// macOS stops recycling a covered window's frames, which stalls the app's animations.
// Build: clang -dynamiclib -fobjc-arc -framework AppKit parked.m -o offscreen.dylib
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static NSRect Away(NSRect r) {
  CGFloat right = 0;
  for (NSScreen *s in NSScreen.screens) right = MAX(right, NSMaxX(s.frame));
  r.origin = NSMakePoint(right - 4, 28);
  return r;
}

static NSInteger BackgroundLevel(void) {
  return NSStatusWindowLevel;
}

static NSWindowCollectionBehavior BackgroundBehavior(NSWindowCollectionBehavior behavior) {
  behavior &= ~(NSWindowCollectionBehaviorManaged | NSWindowCollectionBehaviorTransient |
                NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorParticipatesInCycle);
  return behavior | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorCanJoinAllSpaces |
         NSWindowCollectionBehaviorFullScreenAuxiliary |
         NSWindowCollectionBehaviorIgnoresCycle;
}

#define BAY_FILMING
#include "../../../../scripts/gpui/offscreen-windows.h"
