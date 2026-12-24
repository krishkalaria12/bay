// Standalone main-thread regression test. Build with menus.m and link AppKit.
#import <AppKit/AppKit.h>
#import "../src/macos/menus.h"
#import <objc/runtime.h>
#include <assert.h>
#include <string.h>

static int replies;
static bool returned;
static NSWindow *window;
static __weak id captured;
static IMP originalPopup;
static IMP originalCancel;
static bool trackingCancelled;

static void FakeCancel(id menu, SEL selector) {
  (void)menu;
  (void)selector;
  trackingCancelled = true;
}

static BOOL CloseDuringPopup(NSMenu *menu, SEL selector, NSMenuItem *item, NSPoint location, NSView *view) {
  (void)selector;
  (void)item;
  assert(returned);
  assert(view.window == window);
  // Where bay_menu_popup_place put it, from the top left, whatever the pointer is over.
  NSPoint placed = view.isFlipped ? NSMakePoint(40, 30) : NSMakePoint(40, NSHeight(view.frame) - 30);
  assert(NSEqualPoints(location, placed));
  // Simulate a selection already recorded by AppKit before the exact parent closes.
  NSMenuItem *entry = [menu itemAtIndex:0];
  [NSApp sendAction:entry.action to:entry.target from:entry];
  [window close];
  assert(trackingCancelled);
  return YES;
}

static NSWindow *MakeWindow(void) {
  return [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 200, 120)
                                  styleMask:NSWindowStyleMaskTitled
                                    backing:NSBackingStoreBuffered defer:NO];
}

static void Finish(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    // The presentation block releases the capture and close observer on return.
    assert(captured == nil);
    assert(replies == 4);
    CFRunLoopStop(CFRunLoopGetMain());
  });
}

static void ClosedDuringTracking(void *context, const char *choice, const char *error) {
  assert(context == (void *)4);
  assert(returned && trackingCancelled);
  assert(choice == NULL && error == NULL);
  replies++;
  method_setImplementation(class_getInstanceMethod(NSMenu.class, @selector(popUpMenuPositioningItem:atLocation:inView:)), originalPopup);
  method_setImplementation(class_getInstanceMethod(NSMenu.class, @selector(cancelTracking)), originalCancel);
  Finish();
}

static void ClosedBeforePresentation(void *context, const char *choice, const char *error) {
  assert(context == (void *)3);
  assert(returned);
  assert(choice == NULL && error == NULL);
  replies++;
  dispatch_async(dispatch_get_main_queue(), ^{
    assert(captured == nil);
    window = MakeWindow();
    window.releasedWhenClosed = NO;
    void *parent = bay_menu_popup_capture_window((__bridge void *)window);
    captured = (__bridge id)parent;
    bay_menu_popup_place(parent, 40, 30);
    double x = 0, y = 0;
    assert(bay_menu_popup_point(parent, &x, &y));
    assert(x == 40 && y == 30);
    originalPopup = method_setImplementation(class_getInstanceMethod(NSMenu.class, @selector(popUpMenuPositioningItem:atLocation:inView:)), (IMP)CloseDuringPopup);
    originalCancel = method_setImplementation(class_getInstanceMethod(NSMenu.class, @selector(cancelTracking)), (IMP)FakeCancel);
    returned = false;
    bay_menu_popup_show(parent, "[{\"id\":\"open\",\"title\":\"Open\"}]", false, NULL, (void *)4, ClosedDuringTracking);
    returned = true;
  });
}

static void Cancelled(void *context, const char *choice, const char *error) {
  assert(context == (void *)2);
  assert(returned);
  assert(choice == NULL && error == NULL);
  replies++;
  dispatch_async(dispatch_get_main_queue(), ^{
    assert(captured == nil);
    void *parent = bay_menu_popup_capture_window((__bridge void *)window);
    captured = (__bridge id)parent;
    returned = false;
    bay_menu_popup_show(parent, "[]", true, "open", (void *)3, ClosedBeforePresentation);
    // A previously queued successful harness choice must cancel when this exact parent closes.
    [window close];
    returned = true;
  });
}

static void Selected(void *context, const char *choice, const char *error) {
  assert(context == (void *)1);
  assert(returned);
  assert(choice && strcmp(choice, "open") == 0 && error == NULL);
  replies++;
  dispatch_async(dispatch_get_main_queue(), ^{
    assert(captured == nil);
    void *parent = bay_menu_popup_capture((__bridge void *)window.contentView);
    captured = (__bridge id)parent;
    returned = false;
    bay_menu_popup_show(parent, "[]", true, NULL, (void *)2, Cancelled);
    returned = true;
  });
}

int main(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    window = MakeWindow();
    window.releasedWhenClosed = NO;
    // Abandoned captures release their observer without ever presenting or completing.
    void *abandoned = bay_menu_popup_capture_window((__bridge void *)window);
    captured = (__bridge id)abandoned;
    bay_menu_popup_release(abandoned);
    assert(captured == nil);
    assert(replies == 0);
    void *parent = bay_menu_popup_capture_window((__bridge void *)window);
    captured = (__bridge id)parent;
    bay_menu_popup_show(parent, "[]", true, "open", (void *)1, Selected);
    assert(replies == 0);
    returned = true;
    // Run the ordinary main run loop. Production presentation never pumps or waits on it.
    CFRunLoopRun();
    assert(replies == 4);
    puts("popup scheduling: ok");
  }
}
