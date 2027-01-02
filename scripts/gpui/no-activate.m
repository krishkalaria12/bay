// Test-instance shim: the app it's loaded into never comes to the front, takes the keyboard or shows in the Dock. Load it
// with one that keeps the windows off screen, such as bench-offscreen.m.
// Build: clang -dynamiclib -fobjc-arc -framework AppKit -framework Carbon no-activate.m -o no-activate.dylib
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <objc/runtime.h>

static void Replace(Class c, SEL selector, id block) {
  Method method = class_getInstanceMethod(c, selector);
  if (method) method_setImplementation(method, imp_implementationWithBlock(block));
}

__attribute__((constructor)) static void BayNoActivateInstall(void) {
  // macOS registers the process with the type its Info.plist gives, and may bring a regular app to the front before it
  // sets its own policy. (With LSUIElement in the plist instead, Chromium takes the app for a helper.)
  ProcessSerialNumber me = {0, kCurrentProcess};
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  TransformProcessType(&me, kProcessTransformToUIElementApplication);
#pragma clang diagnostic pop
  Class app = NSApplication.class;
  Replace(app, @selector(activate), ^(id self) {});
  Replace(app, @selector(activateIgnoringOtherApps:), ^(id self, BOOL ignoring) {});
  Replace(app, @selector(requestUserAttention:), ^NSInteger(id self, NSInteger type) { return 0; });
  Replace(NSRunningApplication.class, @selector(activateWithOptions:), ^BOOL(id self, NSUInteger options) { return NO; });
  SEL policy = @selector(setActivationPolicy:);
  BOOL (*original)(id, SEL, NSInteger) = (void *)method_getImplementation(class_getInstanceMethod(app, policy));
  Replace(app, policy, ^BOOL(id self, NSInteger wanted) { return original(self, policy, NSApplicationActivationPolicyAccessory); });
}
