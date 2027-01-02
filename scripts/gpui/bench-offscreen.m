// Test-instance shim, loaded only into fixture copies. Windows stay below the desktop and out of expose animations.
// They also park past the right edge (1 pt of frame, plus AppKit's possible 1 pt server border). Windows still draw
// (BAY_DEV_RENDER_HIDDEN, MacWebContentsOcclusion off) and `screencapture -l <id>` still captures them by id. Every
// window sits at the same spot, so a separate panel's place relative to its window comes from the app's own state.
// Build: clang -dynamiclib -fobjc-arc -framework AppKit offscreen.m -o offscreen.dylib
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

// All but a 1 pt sliver past the right edge of the screens, always exactly there: a window with nothing on screen
// cannot be captured.
static NSRect Away(NSRect r) {
  CGFloat right = 0;
  for (NSScreen *s in NSScreen.screens) right = MAX(right, NSMaxX(s.frame));
  r.origin.x = right - 1;
  return r;
}

static NSInteger BackgroundLevel(void) {
#ifdef BAY_FILMING
  // Nothing may cover the sliver, or macOS stops showing the window's frames.
  return NSFloatingWindowLevel;
#else
  return CGWindowLevelForKey(kCGDesktopWindowLevelKey) - 1;
#endif
}

static NSWindowCollectionBehavior BackgroundBehavior(NSWindowCollectionBehavior behavior) {
  behavior &= ~(NSWindowCollectionBehaviorManaged | NSWindowCollectionBehaviorTransient |
                NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorParticipatesInCycle);
  return behavior | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorCanJoinAllSpaces |
         NSWindowCollectionBehaviorIgnoresCycle;
}

#include "offscreen-windows.h"
