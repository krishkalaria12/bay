// The macOS engine bridge for the GPUI app (include/bay_engine_mac.h). Chromium starts through the app's host glue
// (packages/chromium/macos, NNCoreHost), which owns the data folder, keychain item, content blocker and page
// script. Windows and tabs are NNCore's own; the app places the page views itself.
//
// Input routing follows the reference port's hosted windows: GPUI draws in a window NNCore made, so that window's
// sendEvent:, keyDown:, makeFirstResponder:, performKeyEquivalent: and the key view methods ask GPUI first. The methods
// are replaced once per window class, and only windows routed with bay_engine_route_window go through the hooks.
#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>
#import <pthread.h>

#import "NNCore.h"
#import "NNCoreEngineBridge.h"
#import "NNCoreHost.h"
#import "BayMac-Swift.h"

#include <IOKit/ps/IOPowerSources.h>
#include <IOKit/ps/IOPSKeys.h>
#include <dlfcn.h>
#include <map>
#include <utility>

#include "bay_engine_mac.h"

extern "C" NSMenu *BayShellDockMenu(void);

// MARK: - Launch

@interface BayGpuiAppDelegate : NSObject <NSApplicationDelegate>
@property(nonatomic) BayEngineLaunched launched;
@property(nonatomic) void *context;
@end

namespace {

BayAppEvent gAppHandler;
// Links that arrived before the app set its handler (a launch to open a link).
NSMutableArray<NSString *> *gPendingOpens;

void SendApp(const char *type) {
  if (gAppHandler) gAppHandler(type);
}

}  // namespace

extern "C" void BayEngineSendApp(const char *type) {
  SendApp(type);
}

@implementation BayGpuiAppDelegate {
  BOOL _didLaunch;
}

- (BOOL)application:(NSApplication *)sender delegateHandlesKey:(NSString *)key {
  return [BayScripting handles:key];
}

- (NSMenu *)applicationDockMenu:(NSApplication *)sender { return BayShellDockMenu(); }

- (NSArray<NSObject *> *)appleScriptWindows { return BayScripting.windows; }
- (NSArray<NSObject *> *)appleScriptProfiles { return BayScripting.profiles; }
- (NSString *)version { return BayScripting.scriptVersion; }

- (BOOL)application:(NSApplication *)application continueUserActivity:(NSUserActivity *)activity
    restorationHandler:(void (^)(NSArray<id<NSUserActivityRestoring>> *))restorationHandler {
  if (![activity.activityType isEqualToString:NSUserActivityTypeBrowsingWeb] || !activity.webpageURL) return NO;
  [self application:application openURLs:@[ activity.webpageURL ]];
  return YES;
}

- (void)applicationDidFinishLaunching:(NSNotification *)notification {
  if (_didLaunch) return;
  _didLaunch = YES;
  [self watchSystem];
  if (_launched) _launched(_context);
}

- (void)applicationDidBecomeActive:(NSNotification *)notification {
  SendApp("active");
}

- (void)applicationDidResignActive:(NSNotification *)notification {
  SendApp("inactive");
}

// The screen locking counts as the app going out of use (tabLifecycle's idle time); memory pressure is reported as it
// changes.
- (void)watchSystem {
  [NSDistributedNotificationCenter.defaultCenter addObserverForName:@"com.apple.screenIsLocked"
                                                             object:nil
                                                              queue:NSOperationQueue.mainQueue
                                                         usingBlock:^(NSNotification *note) {
                                                           SendApp("inactive");
                                                         }];
  static dispatch_source_t pressure = dispatch_source_create(
      DISPATCH_SOURCE_TYPE_MEMORYPRESSURE, 0,
      DISPATCH_MEMORYPRESSURE_NORMAL | DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL, dispatch_get_main_queue());
  dispatch_source_set_event_handler(pressure, ^{
    const unsigned long level = dispatch_source_get_data(pressure);
    SendApp(level & DISPATCH_MEMORYPRESSURE_CRITICAL ? "pressure:critical"
            : level & DISPATCH_MEMORYPRESSURE_WARN   ? "pressure:warning"
                                                     : "pressure:normal");
  });
  dispatch_resume(pressure);
}

// Links from other apps, with the app that sent them (its bundle id), as the Mac app's AppDelegate reads it.
- (void)application:(NSApplication *)application openURLs:(NSArray<NSURL *> *)urls {
  const int32_t pid = [[NSAppleEventManager.sharedAppleEventManager.currentAppleEvent attributeDescriptorForKeyword:keySenderPIDAttr]
      int32Value];
  NSString *source = pid > 0 ? [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier : nil;
  NSMutableArray<NSString *> *addresses = [NSMutableArray array];
  for (NSURL *url in urls) [addresses addObject:url.absoluteString];
  NSMutableDictionary *batch = [@{@"urls" : addresses} mutableCopy];
  if (source) batch[@"sourceApp"] = source;
  NSData *json = [NSJSONSerialization dataWithJSONObject:batch options:0 error:nil];
  NSString *event = [@"open:" stringByAppendingString:[[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding]];
  if (gAppHandler) {
    SendApp(event.UTF8String);
  } else {
    if (!gPendingOpens) gPendingOpens = [NSMutableArray array];
    [gPendingOpens addObject:event];
  }
}

// The Dock icon clicked with no window open: the app opens one.
- (BOOL)applicationShouldHandleReopen:(NSApplication *)sender hasVisibleWindows:(BOOL)visible {
  if (!visible) SendApp("reopen");
  return YES;
}

// Every quit (⌘Q, the Dock, logout) waits for the app to save: it answers with bay_engine_reply_terminate. NNCore makes
// -terminate: follow this contract (NNCoreHost.mm).
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender {
  if (!gAppHandler) return NSTerminateNow;
  SendApp("quit");
  return NSTerminateLater;
}

@end

extern "C" void bay_engine_set_app_handler(BayAppEvent handler) {
  gAppHandler = handler;
  if (handler && gPendingOpens) {
    NSArray<NSString *> *pending = gPendingOpens;
    gPendingOpens = nil;
    for (NSString *event in pending) handler(event.UTF8String);
  }
}

// The Mac's memory and power now (tabLifecycle's SystemState).
extern "C" void bay_engine_system_state(uint64_t *memory, bool *low_power, bool *on_battery) {
  *memory = NSProcessInfo.processInfo.physicalMemory;
  *low_power = NSProcessInfo.processInfo.isLowPowerModeEnabled;
  CFTypeRef info = IOPSCopyPowerSourcesInfo();
  CFStringRef source = info ? IOPSGetProvidingPowerSourceType(info) : nullptr;
  *on_battery = source && CFStringCompare(source, CFSTR(kIOPMBatteryPowerKey), 0) == kCFCompareEqualTo;
  if (info) CFRelease(info);
}

extern "C" void bay_engine_terminate(void) {
  [NSApp terminate:nil];
}

extern "C" void bay_engine_reply_terminate(bool quit) {
  [NSApp replyToApplicationShouldTerminate:quit];
}

extern "C" int bay_engine_run(int argc, char **argv, BayEngineLaunched launched, void *context) {
  return [NNCoreHost runWithArgc:argc
                            argv:argv
                        delegate:^id<NSApplicationDelegate> {
                          BayGpuiAppDelegate *delegate = [[BayGpuiAppDelegate alloc] init];
                          delegate.launched = launched;
                          delegate.context = context;
                          return delegate;
                        }];
}

// MARK: - Windows and tabs

namespace {

template <typename T>
T *Object(void *pointer) {
  return (__bridge T *)pointer;
}

void *Retained(id object) {
  return object ? (__bridge_retained void *)object : nullptr;
}

NSString *String(const char *text) {
  return text ? [NSString stringWithUTF8String:text] : @"";
}

}  // namespace

extern "C" void *bay_engine_window_open(double x, double y, double width, double height) {
  NNCoreWindow *window = [[NNCoreWindow alloc] initWithContentRect:NSMakeRect(x, y, width, height)];
  return Retained(window);
}

extern "C" void *bay_engine_window_ns_window(void *window) {
  return (__bridge void *)Object<NNCoreWindow>(window).window;
}

extern "C" void *bay_engine_window_host_view(void *window) {
  return (__bridge void *)Object<NNCoreWindow>(window).hostView;
}

extern "C" void bay_engine_window_show(void *window) {
  NSWindow *ns = Object<NNCoreWindow>(window).window;
  [ns makeKeyAndOrderFront:nil];
  [NSApp activateIgnoringOtherApps:YES];
}

extern "C" void *bay_engine_window_open_tab(void *window, const char *url, bool foreground) {
  NNCoreEngine *engine = NNCoreEngine.sharedEngine;
  if (!engine) return nullptr;
  NNCoreTab *tab = [Object<NNCoreWindow>(window) openTab:String(url) profile:engine.defaultProfile foreground:foreground];
  return Retained(tab);
}

extern "C" void *bay_engine_tab_view(void *tab) {
  return (__bridge void *)Object<NNCoreTab>(tab).view;
}

extern "C" void bay_engine_tab_navigate(void *tab, const char *url) {
  [Object<NNCoreTab>(tab) loadURL:String(url) userInitiated:YES];
}

extern "C" void bay_engine_release(void *object) {
  if (object) CFRelease(object);
}

// MARK: - Hosted window input

namespace {

const void *const kRoutedKey = &kRoutedKey;
BayHostedHooks gHooks;

// The implementation a replaced method had, by class and selector: nil when the class only inherited it, so the
// superclass's current one runs.
std::map<std::pair<Class, SEL>, IMP> &Originals() {
  static std::map<std::pair<Class, SEL>, IMP> originals;
  return originals;
}

IMP Next(Class cls, SEL selector) {
  IMP original = Originals()[{cls, selector}];
  return original ?: class_getMethodImplementation(class_getSuperclass(cls), selector);
}

bool Routed(id window) {
  return pthread_main_np() != 0 && objc_getAssociatedObject(window, kRoutedKey) != nil;
}

struct VoidCall {
  IMP imp;
  __unsafe_unretained id target;
  SEL selector;
  __unsafe_unretained id argument;
  bool called;
};

struct BoolCall {
  IMP imp;
  __unsafe_unretained id target;
  SEL selector;
  __unsafe_unretained id argument;
  bool called;
  bool result;
};

void CallVoid(void *thunk) {
  VoidCall *call = static_cast<VoidCall *>(thunk);
  if (!call || call->called) return;
  call->called = true;
  reinterpret_cast<void (*)(id, SEL, id)>(call->imp)(call->target, call->selector, call->argument);
}

bool CallBool(void *thunk) {
  BoolCall *call = static_cast<BoolCall *>(thunk);
  if (!call) return false;
  if (!call->called) {
    call->called = true;
    call->result = reinterpret_cast<BOOL (*)(id, SEL, id)>(call->imp)(call->target, call->selector, call->argument);
  }
  return call->result;
}

using VoidHook = void (*)(void *, void *, BayVoidSuper, void *);
using BoolHook = bool (*)(void *, void *, BayBoolSuper, void *);

IMP VoidImp(Class cls, SEL selector, VoidHook BayHostedHooks::*slot) {
  return imp_implementationWithBlock(^(NSWindow *window, NSEvent *event) {
    IMP next = Next(cls, selector);
    VoidHook hook = event && Routed(window) ? gHooks.*slot : nullptr;
    if (!hook) return reinterpret_cast<void (*)(id, SEL, id)>(next)(window, selector, event);
    VoidCall call{next, window, selector, event, false};
    hook((__bridge void *)window, (__bridge void *)event, CallVoid, &call);
  });
}

IMP BoolImp(Class cls, SEL selector, BoolHook BayHostedHooks::*slot) {
  return imp_implementationWithBlock(^BOOL(NSWindow *window, id argument) {
    IMP next = Next(cls, selector);
    BoolHook hook = Routed(window) ? gHooks.*slot : nullptr;
    if (!hook) return reinterpret_cast<BOOL (*)(id, SEL, id)>(next)(window, selector, argument);
    BoolCall call{next, window, selector, argument, false, false};
    return hook((__bridge void *)window, (__bridge void *)argument, CallBool, &call) ? YES : NO;
  });
}

// The four ways a page asks for the view after or before it, once Tab has gone through what it holds.
IMP KeyViewImp(Class cls, SEL selector, bool backwards) {
  return imp_implementationWithBlock(^(NSWindow *window, id sender) {
    if (Routed(window) && gHooks.tab_out && gHooks.tab_out((__bridge void *)window, backwards)) return;
    reinterpret_cast<void (*)(id, SEL, id)>(Next(cls, selector))(window, selector, sender);
  });
}

bool OwnsMethod(Class cls, SEL selector) {
  unsigned count = 0;
  Method *methods = class_copyMethodList(cls, &count);
  bool owns = false;
  for (unsigned i = 0; i < count && !owns; i++) owns = method_getName(methods[i]) == selector;
  free(methods);
  return owns;
}

bool Replace(Class cls, SEL selector, IMP replacement) {
  Method inherited = class_getInstanceMethod(cls, selector);
  if (!inherited) return false;
  if (OwnsMethod(cls, selector)) {
    Originals()[{cls, selector}] = method_setImplementation(inherited, replacement);
    return true;
  }
  Originals()[{cls, selector}] = nil;
  return class_addMethod(cls, selector, replacement, method_getTypeEncoding(inherited));
}

bool Install(Class cls) {
  static NSMutableSet<Class> *installed = [NSMutableSet set];
  if ([installed containsObject:cls]) return true;
  bool ok = Replace(cls, @selector(sendEvent:), VoidImp(cls, @selector(sendEvent:), &BayHostedHooks::send_event)) &&
            Replace(cls, @selector(keyDown:), VoidImp(cls, @selector(keyDown:), &BayHostedHooks::key_down)) &&
            Replace(cls, @selector(makeFirstResponder:),
                    BoolImp(cls, @selector(makeFirstResponder:), &BayHostedHooks::make_first_responder)) &&
            Replace(cls, @selector(performKeyEquivalent:),
                    BoolImp(cls, @selector(performKeyEquivalent:), &BayHostedHooks::perform_key_equivalent)) &&
            Replace(cls, @selector(selectNextKeyView:), KeyViewImp(cls, @selector(selectNextKeyView:), false)) &&
            Replace(cls, @selector(selectPreviousKeyView:), KeyViewImp(cls, @selector(selectPreviousKeyView:), true)) &&
            Replace(cls, @selector(selectKeyViewFollowingView:),
                    KeyViewImp(cls, @selector(selectKeyViewFollowingView:), false)) &&
            Replace(cls, @selector(selectKeyViewPrecedingView:),
                    KeyViewImp(cls, @selector(selectKeyViewPrecedingView:), true));
  if (ok) [installed addObject:cls];
  return ok;
}

}  // namespace

extern "C" bool bay_engine_route_window(void *ns_window, const BayHostedHooks *hooks) {
  NSWindow *window = Object<NSWindow>(ns_window);
  if (!window || !hooks || pthread_main_np() == 0) return false;
  gHooks = *hooks;
  if (!Install(window.class)) return false;
  objc_setAssociatedObject(window, kRoutedKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  return true;
}

// MARK: Engine services

extern "C" int bay_engine_abi_version(void) {
  auto version = (int (*)(void))dlsym(RTLD_DEFAULT, "nncore_engine_abi_version");
  return version ? version() : 0;
}

// A service call through the host glue's bridge (the profile by the app's name, "" the default one); `reply` gets
// the JSON answer on the main thread, maybe before this returns.
extern "C" void bay_engine_service_call(const char *name, const char *profile, const char *args, BayEngineReply reply,
                                        void *context) {
  NSString *argsString = args ? @(args) : nil;
  [NNCoreEngineBridge call:@(name ?: "")
                   profile:@(profile ?: "")
                      args:argsString
                completion:^(NSString *json) {
                  reply(context, json.UTF8String);
                }];
}

extern "C" void bay_engine_secret_call(const char *name, const char *profile, const char *args, size_t length,
                                       BayEngineReply reply, void *context) {
  NSMutableData *data = [NSMutableData dataWithBytes:args length:args ? length : 0];
  [NNCoreEngineBridge callWithSecret:@(name ?: "")
                             profile:@(profile ?: "")
                                args:data
                          completion:^(NSString *json) {
                            reply(context, json.UTF8String);
                          }];
}

extern "C" char *bay_engine_data_directory(void) { return strdup(NNCoreHost.dataDirectory.UTF8String ?: ""); }

extern "C" bool bay_engine_uses_mock_keychain(void) { return NNCoreHost.usesMockKeychain; }

// Every engine event from now on: its topic and JSON payload (its "profile" the app's name).
extern "C" void bay_engine_set_event_handler(BayEngineEvent handler, void *context) {
  if (!handler) return [NNCoreEngineBridge setEventHandler:nil];
  [NNCoreEngineBridge setEventHandler:^(NSString *topic, NSString *json) {
    handler(context, topic.UTF8String, json.UTF8String);
  }];
}
