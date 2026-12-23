// Filming shim, loaded only into the filming copy: its window sits past the right edge of the screen with a 4 pt
// sliver showing, and is captured there by id. The sliver has to be uncovered (a high level, clicks pass through):
// macOS stops recycling a covered window's frames, which stalls the app's animations. From scripts/gpui/bench-offscreen.m.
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

static void Swap(Class c, SEL a, SEL b) {
  Method m1 = class_getInstanceMethod(c, a), m2 = class_getInstanceMethod(c, b);
  if (!m1 || !m2 || strcmp(method_getTypeEncoding(m1), method_getTypeEncoding(m2))) {
    fprintf(stderr, "[offscreen] unavailable/incompatible guard selector %s\n", sel_getName(a));
    _exit(78);
  }
  method_exchangeImplementations(m1, m2);
}

@implementation NSWindow (BayOffscreen)
- (void)bay_setLevel:(NSInteger)level { [self bay_setLevel:BackgroundLevel()]; }
- (void)bay_setCollectionBehavior:(NSWindowCollectionBehavior)behavior {
  [self bay_setCollectionBehavior:BackgroundBehavior(behavior)];
}
- (void)bay_setFrame:(NSRect)r display:(BOOL)d { [self bay_setFrame:Away(r) display:d]; }
- (void)bay_setFrame:(NSRect)r display:(BOOL)d animate:(BOOL)a { [self bay_setFrame:Away(r) display:d animate:NO]; }
// AppKit's screen-adjustment path can bypass the public setters.
- (void)bay_setFrame:(NSRect)r display:(BOOL)d allowImplicitAnimation:(BOOL)a stashSize:(BOOL)s {
  NSRect parked = Away(r);
  if (fabs(parked.origin.x - r.origin.x) > 0.1)
    fprintf(stderr, "[offscreen] internal frame %s x=%.1f -> %.1f\n", self.className.UTF8String, r.origin.x, parked.origin.x);
  [self bay_setFrame:parked display:d allowImplicitAnimation:NO stashSize:s];
}
- (void)bay_setFrameOrigin:(NSPoint)p {
  NSRect r = Away((NSRect){p, self.frame.size});
  [self bay_setFrameOrigin:r.origin];
}
- (void)bay_setFrameTopLeftPoint:(NSPoint)p {
  NSSize s = self.frame.size;
  NSRect r = Away(NSMakeRect(p.x, p.y - s.height, s.width, s.height));
  [self bay_setFrameTopLeftPoint:NSMakePoint(r.origin.x, NSMaxY(r))];
}
// AppKit pulls a titled window back on screen when it's ordered in; leave it where it is.
- (NSRect)bay_constrainFrameRect:(NSRect)r toScreen:(NSScreen *)s { return Away(r); }
// Code that asks which screen a window is on gets the main one, as it would on screen.
- (NSScreen *)bay_screen { return [self bay_screen] ?: NSScreen.mainScreen; }
- (NSWindowOcclusionState)bay_occlusionState { return [self bay_occlusionState] | NSWindowOcclusionStateVisible; }
- (void)bay_park {
  self.ignoresMouseEvents = YES;
  if (self.level != BackgroundLevel()) [self setLevel:BackgroundLevel()];
  NSWindowCollectionBehavior behavior = BackgroundBehavior(self.collectionBehavior);
  if (behavior != self.collectionBehavior) [self setCollectionBehavior:behavior];
  NSRect f = self.frame, a = Away(f);
  if (!NSEqualRects(f, a)) [self bay_setFrame:a display:NO];
}
- (void)bay_orderFront:(id)s { [self bay_park]; [self bay_orderFront:s]; [self bay_park]; }
- (void)bay_makeKeyAndOrderFront:(id)s { [self bay_park]; [self bay_makeKeyAndOrderFront:s]; [self bay_park]; }
- (void)bay_orderFrontRegardless { [self bay_park]; [self bay_orderFrontRegardless]; [self bay_park]; }
- (void)bay_orderWindow:(NSWindowOrderingMode)m relativeTo:(NSInteger)o { [self bay_park]; [self bay_orderWindow:m relativeTo:o]; [self bay_park]; }
@end

__attribute__((constructor)) static void BayOffscreenInstall(void) {
  // Only the app itself: Chromium's helper processes don't inherit it.
  unsetenv("DYLD_INSERT_LIBRARIES");
  Class c = NSWindow.class;
  Swap(c, @selector(setLevel:), @selector(bay_setLevel:));
  Swap(c, @selector(setCollectionBehavior:), @selector(bay_setCollectionBehavior:));
  Swap(c, @selector(setFrame:display:), @selector(bay_setFrame:display:));
  Swap(c, @selector(setFrame:display:animate:), @selector(bay_setFrame:display:animate:));
  Swap(c, NSSelectorFromString(@"_setFrame:display:allowImplicitAnimation:stashSize:"),
       @selector(bay_setFrame:display:allowImplicitAnimation:stashSize:));
  Swap(c, @selector(setFrameOrigin:), @selector(bay_setFrameOrigin:));
  Swap(c, @selector(setFrameTopLeftPoint:), @selector(bay_setFrameTopLeftPoint:));
  Swap(c, @selector(constrainFrameRect:toScreen:), @selector(bay_constrainFrameRect:toScreen:));
  Swap(c, @selector(occlusionState), @selector(bay_occlusionState));
  Swap(c, @selector(screen), @selector(bay_screen));
  Swap(c, @selector(orderFront:), @selector(bay_orderFront:));
  Swap(c, @selector(makeKeyAndOrderFront:), @selector(bay_makeKeyAndOrderFront:));
  Swap(c, @selector(orderFrontRegardless), @selector(bay_orderFrontRegardless));
  Swap(c, @selector(orderWindow:relativeTo:), @selector(bay_orderWindow:relativeTo:));
}
