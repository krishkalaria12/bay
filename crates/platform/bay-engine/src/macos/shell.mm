// The GPUI app's windows and page views on macOS (include/bay_engine_mac.h, "Shell"). Windows are Chrome-hosted
// (NNChromeWindowHost, packages/chromium/macos/NNCoreChromeWindow.mm), placed and observed as
// packages/desktop/macos/Windows.swift does; GPUI draws in the root view embedded in each. Pages are NNCoreWebView,
// with its events sent on as JSON.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <QuartzCore/QuartzCore.h>
#import <ServiceManagement/ServiceManagement.h>
#import <UserNotifications/UserNotifications.h>
#import <WebKit/WebKit.h>
#import <objc/runtime.h>
#include <sys/stat.h>
#include <sys/xattr.h>

#import "NNChromeWindow.h"
#import "NNCoreHost.h"
#import "NNCoreInternal.h"
#import "NNCoreServices.h"
#import "NNCoreWebView.h"
#import "NNSwipe.h"

#include "bay_engine_mac.h"
#import "BayMac-Swift.h"
#import "bay_page.h"

// Chromium's page view answers everything a page is asked (include/bay_page.h).
@interface NNCoreWebView (BayPage) <BayPage>
@end

namespace {

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

NSString *OptionalText(const char *text) {
  return text && *text ? [NSString stringWithUTF8String:text] : nil;
}

template <typename T>
T *Object(void *pointer) {
  return (__bridge T *)pointer;
}

// A page view, of either engine.
NSView<BayPage> *Page(void *pointer) {
  return (__bridge NSView<BayPage> *)pointer;
}

// A report's payload as JSON ("{}" when it holds what JSON can't).
NSString *Json(id payload) {
  if (!payload || ![NSJSONSerialization isValidJSONObject:payload]) return @"{}";
  NSData *data = [NSJSONSerialization dataWithJSONObject:payload options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"{}";
}

}  // namespace

// MARK: - Windows

namespace {

const void *const kWindowIdKey = &kWindowIdKey;
const void *const kSmallKey = &kSmallKey;
BayWindowEvent gWindowHandler;

NSString *WindowId(NSWindow *window) {
  return objc_getAssociatedObject(window, kWindowIdKey);
}

bool IsSmall(NSWindow *window) {
  return [objc_getAssociatedObject(window, kSmallKey) boolValue];
}

void Report(NSWindow *window, const char *type) {
  NSString *id = WindowId(window);
  if (!gWindowHandler || !id) return;
  NSRect f = window.frame;
  gWindowHandler(id.UTF8String, type, f.origin.x, f.origin.y, f.size.width, f.size.height);
}

// The windows this side placed last, for a new one to cascade from (Windows.swift lastPlaced).
__weak NSWindow *gLastPlaced;

bool IsMainWindow(NSWindow *window) {
  return window && WindowId(window) && !IsSmall(window);
}

void ReportFrame(NSWindow *window) {
  if (window.styleMask & NSWindowStyleMaskFullScreen || window.parentWindow) return;
  if (IsMainWindow(window)) [window saveFrameUsingName:@"BrowserWindow"];
  Report(window, "frame");
}

}  // namespace

// For the Swift library (swift/Shell.swift).
@interface BayLittleDockTarget : NSObject
+ (instancetype)shared;
- (void)toggle:(id)sender;
@end

@implementation BayLittleDockTarget
+ (instancetype)shared {
  static BayLittleDockTarget *target;
  if (!target) target = [[BayLittleDockTarget alloc] init];
  return target;
}
- (void)toggle:(id)sender {
  // Background test copies never change the person's windows or activate the app.
  if ([NSProcessInfo.processInfo.environment[@"BAY_BACKGROUND"] isEqualToString:@"1"]) return;
  NSMutableArray<NSWindow *> *windows = [NSMutableArray array];
  BOOL shown = NO;
  for (NSWindow *window in NSApp.windows) if (IsSmall(window)) {
    [windows addObject:window];
    shown |= window.isVisible && !window.isMiniaturized;
  }
  if (!shown && windows.count) [NSApp activateIgnoringOtherApps:YES];
  for (NSWindow *window in windows) {
    if (shown) [window orderOut:nil];
    else {
      if (window.isMiniaturized) [window deminiaturize:nil];
      [window makeKeyAndOrderFront:nil];
    }
  }
}
@end

// The Dock's dynamic Little Bay row, as LittleBayAccess.dockItem makes it.
extern "C" NSMenu *BayShellDockMenu(void) {
  BOOL any = NO, shown = NO;
  for (NSWindow *window in NSApp.windows) if (IsSmall(window)) {
    any = YES;
    shown |= window.isVisible && !window.isMiniaturized;
  }
  NSMenu *menu = [BayDockMenu menu];
  if (any) {
    [menu addItem:NSMenuItem.separatorItem];
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:shown ? @"Hide All Little Bay Windows" : @"Show All Little Bay Windows"
                                               action:@selector(toggle:) keyEquivalent:@""];
    item.target = BayLittleDockTarget.shared;
    [menu addItem:item];
  }
  return menu;
}

extern "C" NSString *BayShellWindowId(NSWindow *window) {
  return WindowId(window);
}

extern "C" NSView *BayShellWindowRoot(NSWindow *window) {
  return [NNChromeWindowHost rootViewOfWindow:window];
}

// What a routed window's notifications report (Windows.swift observeFrame / observeDelegateNotifications).
@interface BayWindowObserver : NSObject
+ (instancetype)shared;
- (void)observe:(NSWindow *)window;
- (void)forget:(NSWindow *)window;
@end

static void CleanupWindowLights(NSWindow *window);

@implementation BayWindowObserver

+ (instancetype)shared {
  static BayWindowObserver *shared = [[BayWindowObserver alloc] init];
  return shared;
}

- (void)observe:(NSWindow *)window {
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  for (NSNotificationName name in @[ NSWindowDidMoveNotification, NSWindowDidEndLiveResizeNotification ])
    [center addObserver:self selector:@selector(moved:) name:name object:window];
  [center addObserver:self selector:@selector(resized:) name:NSWindowDidResizeNotification object:window];
  [center addObserver:self selector:@selector(becameKey:) name:NSWindowDidBecomeKeyNotification object:window];
  [center addObserver:self selector:@selector(willClose:) name:NSWindowWillCloseNotification object:window];
  [center addObserver:self selector:@selector(fullScreen:) name:NSWindowDidEnterFullScreenNotification object:window];
  [center addObserver:self selector:@selector(fullScreen:) name:NSWindowDidExitFullScreenNotification object:window];
}

- (void)forget:(NSWindow *)window {
  [NSNotificationCenter.defaultCenter removeObserver:self name:nil object:window];
  CleanupWindowLights(window);
}

- (void)moved:(NSNotification *)note {
  NSWindow *window = note.object;
  if (!window.inLiveResize) ReportFrame(window);
}

- (void)resized:(NSNotification *)note {
  NSWindow *window = note.object;
  if (!window.inLiveResize) ReportFrame(window);
}

- (void)becameKey:(NSNotification *)note {
  NSWindow *window = note.object;
  if (IsMainWindow(window)) gLastPlaced = window;
  Report(window, "focus");
}

- (void)willClose:(NSNotification *)note {
  NSWindow *window = note.object;
  [self forget:window];
  Report(window, "close");
  dispatch_async(dispatch_get_main_queue(), ^{
    [NNChromeWindowHost removeRootViewOfWindow:window];
  });
}

- (void)fullScreen:(NSNotification *)note {
  NSWindow *window = note.object;
  Report(window, [note.name isEqualToString:NSWindowDidEnterFullScreenNotification] ? "fullscreenEntered" : "fullscreenExited");
}

@end

extern "C" void bay_shell_set_window_handler(BayWindowEvent handler) {
  gWindowHandler = handler;
  // A click on a window's close button asks the app ("closeRequest"), which closes it or not (lib/windowClose.ts).
  NNChromeWindowHost.shouldCloseHandler = ^BOOL(NSWindow *window) {
    if (!WindowId(window) || !gWindowHandler) return YES;
    Report(window, "closeRequest");
    return NO;
  };
}

// The app's standard About panel.
extern "C" void bay_shell_about_panel(void) {
  [NSApp orderFrontStandardAboutPanel:nil];
}

// A string from the app's Info.plist (strdup'd), or NULL.
extern "C" char *bay_shell_info_string(const char *key) {
  id value = [NSBundle.mainBundle objectForInfoDictionaryKey:Text(key)];
  return [value isKindOfClass:NSString.class] ? strdup([(NSString *)value UTF8String]) : nullptr;
}

extern "C" char *bay_shell_choose_files(void) {
  NSOpenPanel *panel = [NSOpenPanel openPanel];
  panel.canChooseFiles = YES;
  panel.canChooseDirectories = NO;
  panel.allowsMultipleSelection = YES;
  NSMutableArray<NSString *> *urls = [NSMutableArray array];
  if ([panel runModal] == NSModalResponseOK)
    for (NSURL *url in panel.URLs) [urls addObject:url.absoluteString];
  return strdup(Json(urls).UTF8String);
}

// Keep in a Shared Folder… (SharedFoldersModule pick): a folder to keep a pinned folder's links in, iCloud Drive's
// Bay Shared first when iCloud Drive is on. Its path, or null when cancelled.
extern "C" char *bay_shell_choose_folder(void) {
  NSOpenPanel *panel = [NSOpenPanel openPanel];
  panel.canChooseFiles = NO;
  panel.canChooseDirectories = YES;
  panel.canCreateDirectories = YES;
  panel.allowsMultipleSelection = NO;
  panel.message = @"Choose a folder to keep this folder's links in. Anyone you share it with sees the same links.";
  panel.prompt = @"Choose";
  NSURL *home = NSFileManager.defaultManager.homeDirectoryForCurrentUser;
  NSURL *iCloud = [home URLByAppendingPathComponent:@"Library/Mobile Documents/com~apple~CloudDocs"];
  if ([NSFileManager.defaultManager fileExistsAtPath:iCloud.path]) {
    NSURL *bay = [iCloud URLByAppendingPathComponent:@"Bay Shared"];
    [NSFileManager.defaultManager createDirectoryAtURL:bay withIntermediateDirectories:YES attributes:nil error:nil];
    panel.directoryURL = bay;
  } else {
    panel.directoryURL = home;
  }
  if ([panel runModal] != NSModalResponseOK || !panel.URL) return NULL;
  return strdup(panel.URL.standardizedURL.path.UTF8String);
}

// A downloaded file (lib/files.ts): "exists", "open" in its app, "reveal" in Finder, "trash", or "copy" to the pasteboard
// as a file. Whether it was done.
extern "C" bool bay_shell_file_action(const char *action, const char *path) {
  NSString *kind = Text(action), *file = Text(path);
  if (!file.length) return false;
  NSURL *url = [NSURL fileURLWithPath:file];
  BOOL exists = [NSFileManager.defaultManager fileExistsAtPath:file];
  if ([kind isEqualToString:@"exists"]) return exists;
  if (!exists) return false;
  if ([kind isEqualToString:@"open"]) return [NSWorkspace.sharedWorkspace openURL:url];
  if ([kind isEqualToString:@"reveal"]) {
    [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[ url ]];
    return true;
  }
  if ([kind isEqualToString:@"trash"]) return [NSFileManager.defaultManager trashItemAtURL:url resultingItemURL:nil error:nil];
  if ([kind isEqualToString:@"copy"]) {
    NSPasteboard *board = NSPasteboard.generalPasteboard;
    [board clearContents];
    return [board writeObjects:@[ url ]];
  }
  return false;
}

// NSURLCustomIconKey is unimplemented. Finder stores the custom-icon and alias
// flags in the big-endian FinderInfo attribute. Keep bundles, links and files
// with unknown metadata path-specific. Both probes run on the icon worker.
extern "C" bool bay_shell_ordinary_file(const char *path) {
  struct stat info;
  if (lstat(path, &info) != 0) return errno == ENOENT;
  if (!S_ISREG(info.st_mode)) return false;
  uint8_t finder[32];
  ssize_t size = getxattr(path, "com.apple.FinderInfo", finder, sizeof(finder), 0, XATTR_NOFOLLOW);
  if (size < 0) return errno == ENOATTR;
  if (size != ssize_t(sizeof(finder))) return false;
  const unsigned flags = (unsigned(finder[8]) << 8) | finder[9];
  return !(flags & (kHasCustomIcon | kIsAlias));
}

// The Finder's icon for a file (or for its kind, when it isn't there yet) as PNG bytes at `size` points, drawn at 2x;
// malloc'd, its length in `length`.
extern "C" uint8_t *bay_shell_file_icon(const char *path, double size, bool by_type, size_t *length) {
  @autoreleasepool {
    NSString *file = Text(path);
    NSImage *icon = !by_type && [NSFileManager.defaultManager fileExistsAtPath:file]
                        ? [NSWorkspace.sharedWorkspace iconForFile:file]
                        : [NSWorkspace.sharedWorkspace iconForContentType:
                                                      [UTType typeWithFilenameExtension:by_type ? file : file.pathExtension] ?: UTTypeData];
    if (!icon) return nullptr;
    NSInteger pixels = (NSInteger)(size * 2);
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                    pixelsWide:pixels
                                                                    pixelsHigh:pixels
                                                                 bitsPerSample:8
                                                               samplesPerPixel:4
                                                                      hasAlpha:YES
                                                                      isPlanar:NO
                                                                colorSpaceName:NSCalibratedRGBColorSpace
                                                                   bytesPerRow:0
                                                                  bitsPerPixel:0];
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    [icon drawInRect:NSMakeRect(0, 0, pixels, pixels)];
    [NSGraphicsContext restoreGraphicsState];
    NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    if (!png.length) return nullptr;
    *length = png.length;
    uint8_t *bytes = (uint8_t *)malloc(png.length);
    if (bytes) memcpy(bytes, png.bytes, png.length);
    return bytes;
  }
}

// The engine's facts (NNCoreHost.engineInfo: its Chromium version and the rest) as JSON; malloc'd.
extern "C" char *bay_shell_engine_info(void) {
  return strdup(Json(NNCoreHost.engineInfo).UTF8String);
}

// The engine's components (Widevine…) as a JSON array, to `done` on the main thread.
extern "C" void bay_shell_components(void *context, void (*done)(void *, const char *)) {
  [NNCoreServices components:^(NSArray *components) {
    NSString *json = Json(components ?: @[]);
    dispatch_async(dispatch_get_main_queue(), ^{
      done(context, json.UTF8String);
    });
  }];
}

// Whether this app opens web links (System.swift isDefaultBrowser).
extern "C" bool bay_shell_is_default_browser(void) {
  NSURL *handler = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:[NSURL URLWithString:@"https://example.com"]];
  return handler && [handler.URLByStandardizingPath isEqual:NSBundle.mainBundle.bundleURL.URLByStandardizingPath];
}

// Asks macOS to make this app the browser (it asks the person); `done` gets "1" when it is now, "" when not.
extern "C" void bay_shell_set_default_browser(void *context, void (*done)(void *, const char *)) {
  NSURL *app = NSBundle.mainBundle.bundleURL;
  [NSWorkspace.sharedWorkspace setDefaultApplicationAtURL:app
                                     toOpenURLsWithScheme:@"http"
                                        completionHandler:^(NSError *error) {
                                          if (error) {
                                            dispatch_async(dispatch_get_main_queue(), ^{
                                              done(context, "");
                                            });
                                            return;
                                          }
                                          [NSWorkspace.sharedWorkspace
                                              setDefaultApplicationAtURL:app
                                                    toOpenURLsWithScheme:@"https"
                                                       completionHandler:^(NSError *) {
                                                         dispatch_async(dispatch_get_main_queue(), ^{
                                                           done(context, bay_shell_is_default_browser() ? "1" : "");
                                                         });
                                                       }];
                                        }];
}

// The app's login item (SMAppService.mainAppService): 0 not registered, 1 enabled, 2 waiting for approval, 3 not found.
extern "C" int bay_shell_login_item_status(void) {
  switch (SMAppService.mainAppService.status) {
    case SMAppServiceStatusEnabled: return 1;
    case SMAppServiceStatusRequiresApproval: return 2;
    case SMAppServiceStatusNotFound: return 3;
    default: return 0;
  }
}

// Opens the app at login, or stops; whether it worked.
extern "C" bool bay_shell_set_login_item(bool enabled) {
  NSError *error = nil;
  BOOL ok = enabled ? [SMAppService.mainAppService registerAndReturnError:&error] : [SMAppService.mainAppService unregisterAndReturnError:&error];
  return ok;
}

// A question whose answer destroys something (an NSAlert with its first button marked destructive).
extern "C" bool bay_shell_confirm_destructive(const char *title, const char *message, const char *confirm) {
  NSAlert *alert = [[NSAlert alloc] init];
  alert.messageText = Text(title);
  alert.informativeText = Text(message);
  NSButton *button = [alert addButtonWithTitle:Text(confirm)];
  if (@available(macOS 11.0, *)) button.hasDestructiveAction = YES;
  button.keyEquivalent = @"";  // Return doesn't destroy anything.
  [alert addButtonWithTitle:@"Cancel"];
  return [alert runModal] == NSAlertFirstButtonReturn;
}

// Asks for a line of text (an NSAlert with a field): what was typed, trimmed, or NULL when cancelled or empty.
// malloc'd. Main thread; it returns once answered.
extern "C" char *bay_shell_prompt(const char *title, const char *message, const char *placeholder, const char *confirm) {
  NSAlert *alert = [[NSAlert alloc] init];
  alert.messageText = Text(title);
  alert.informativeText = Text(message);
  [alert addButtonWithTitle:Text(confirm)];
  [alert addButtonWithTitle:@"Cancel"];
  NSTextField *field = [NSTextField textFieldWithString:@""];
  field.placeholderString = Text(placeholder);
  field.frame = NSMakeRect(0, 0, 260, 24);
  alert.accessoryView = field;
  alert.window.initialFirstResponder = field;
  if ([alert runModal] != NSAlertFirstButtonReturn) return nullptr;
  NSString *text = [field.stringValue stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
  return text.length ? strdup(text.UTF8String) : nullptr;
}

// A question with two answers (an NSAlert): whether the first was chosen, and whether "Don't ask me again" was ticked
// (`suppression` NULL for none). Main thread; it returns once answered.
extern "C" bool bay_shell_confirm(const char *title, const char *message, const char *confirm, const char *suppression, bool *suppressed) {
  NSAlert *alert = [[NSAlert alloc] init];
  alert.messageText = Text(title);
  alert.informativeText = Text(message);
  [alert addButtonWithTitle:Text(confirm)];
  [alert addButtonWithTitle:@"Cancel"];
  if (suppression) {
    alert.showsSuppressionButton = YES;
    alert.suppressionButton.title = Text(suppression);
  }
  const NSModalResponse response = [alert runModal];
  if (suppressed) *suppressed = alert.suppressionButton.state == NSControlStateValueOn;
  return response == NSAlertFirstButtonReturn;
}

extern "C" void *bay_shell_window_make(const char *window_id, const char *profile, bool incognito, bool small) {
  NSWindow *window = [NNChromeWindowHost makeWindowForProfile:Text(profile)];
  if (!window) return nullptr;
  objc_setAssociatedObject(window, kWindowIdKey, Text(window_id), OBJC_ASSOCIATION_COPY_NONATOMIC);
  objc_setAssociatedObject(window, kSmallKey, @(small), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  if (incognito) window.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
  if (small) {
    // Little Arc's: opens on the Space you're on rather than pulling you to the app's last one.
    window.minSize = NSMakeSize(420, 300);
    window.collectionBehavior |= NSWindowCollectionBehaviorMoveToActiveSpace;
  }
  // GPUI draws in a root view of its own over Chrome's.
  NSView *root = [[NSView alloc] initWithFrame:NSZeroRect];
  [NNChromeWindowHost embedRootView:root inWindow:window];
  return (__bridge_retained void *)window;
}

extern "C" void *bay_shell_window_root(void *window) {
  return (__bridge void *)[NNChromeWindowHost rootViewOfWindow:Object<NSWindow>(window)];
}

// Windows.swift place / placeSmall.
extern "C" void bay_shell_window_place(void *pointer, bool has_frame, double x, double y, double width, double height,
                                       bool small, double small_width, double small_height) {
  NSWindow *window = Object<NSWindow>(pointer);
  if (small) {
    // The remembered size, centred on the screen you're working on, a little above centre.
    NSPoint mouse = NSEvent.mouseLocation;
    NSScreen *screen = (NSApp.isActive ? NSApp.keyWindow.screen : nil);
    for (NSScreen *candidate in NSScreen.screens)
      if (!screen && NSMouseInRect(mouse, candidate.frame, NO)) screen = candidate;
    screen = screen ?: NSScreen.mainScreen;
    if (!screen) return [window center];
    NSRect visible = screen.visibleFrame;
    CGFloat w = MIN(MAX(small_width > 0 ? small_width : 900, window.minSize.width), visible.size.width);
    CGFloat h = MIN(MAX(small_height > 0 ? small_height : 640, window.minSize.height), visible.size.height);
    CGFloat lift = MIN(visible.size.height * 0.05, (visible.size.height - h) / 2);
    NSPoint origin = NSMakePoint(round(NSMidX(visible) - w / 2), round(NSMidY(visible) - h / 2 + lift));
    [window setFrame:NSMakeRect(origin.x, origin.y, round(w), round(h)) display:NO];
    return;
  }
  if (has_frame) {
    [window setFrame:NSMakeRect(x, y, width, height) display:NO];
    if (NSScreen *screen = window.screen ?: NSScreen.mainScreen)
      [window setFrame:[window constrainFrameRect:window.frame toScreen:screen] display:NO];
    gLastPlaced = window;
    return;
  }
  NSWindow *source = nil;
  for (NSWindow *candidate in @[ NSApp.keyWindow ?: NSNull.null, NSApp.mainWindow ?: NSNull.null ])
    if (!source && [candidate isKindOfClass:NSWindow.class] && candidate != window && IsMainWindow(candidate)) source = candidate;
  if (!source && gLastPlaced != window && IsMainWindow(gLastPlaced)) source = gLastPlaced;
  if (!source)
    for (NSWindow *candidate in NSApp.windows)
      if (!source && candidate != window && candidate.isVisible && IsMainWindow(candidate)) source = candidate;
  if (source) {
    [window setFrame:NSMakeRect(0, 0, source.frame.size.width, source.frame.size.height) display:NO];
    NSPoint topLeft = NSMakePoint(NSMinX(source.frame), NSMaxY(source.frame));
    [window setFrameTopLeftPoint:[window cascadeTopLeftFromPoint:topLeft]];
  } else if (![window setFrameUsingName:@"BrowserWindow"]) {
    if (NSScreen *screen = window.screen ?: NSScreen.mainScreen)
      [window setFrame:screen.visibleFrame display:NO];
    else
      [window center];
  }
  gLastPlaced = window;
}

// The window's frame in screen points from the bottom-left: x, y, width, height.
extern "C" void bay_shell_window_frame(void *pointer, double *out) {
  NSRect frame = Object<NSWindow>(pointer).frame;
  out[0] = frame.origin.x, out[1] = frame.origin.y, out[2] = frame.size.width, out[3] = frame.size.height;
}

extern "C" void bay_shell_window_set_alpha(void *pointer, double alpha) {
  Object<NSWindow>(pointer).alphaValue = alpha;
  if (alpha > 0) [CATransaction flush];
}

extern "C" void bay_shell_window_show(void *pointer, bool focus) {
  NSWindow *window = Object<NSWindow>(pointer);
  [BayWindowObserver.shared observe:window];
  if (focus) {
    [window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
  } else if (NSWindow *key = NSApp.keyWindow; key && key != window && key.isVisible) {
    // A window opened without focus goes behind the key window instead of over it.
    [window orderWindow:NSWindowBelow relativeTo:key.windowNumber];
  } else {
    [window orderFront:nil];
  }
  ReportFrame(window);
}

// The real destination stays fully laid out while its picture grows (Windows.swift DragPreview).
@interface BayGrowPanel : NSPanel
@end
@implementation BayGrowPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface BayGrowPicture : NSView
@property(nonatomic, strong) NSImageView *picture;
@end
@implementation BayGrowPicture
- (BOOL)isFlipped { return YES; }
- (void)resizeSubviewsWithOldSize:(NSSize)oldSize {
  NSImage *image = self.picture.image;
  if (image.size.width > 0) self.picture.frame = NSMakeRect(0, 0, self.bounds.size.width,
      self.bounds.size.width * image.size.height / image.size.width);
}
@end

extern "C" bool bay_shell_window_grow_picture(void *pointer, const double *from, const uint8_t *bytes, size_t length) {
  NSWindow *window = Object<NSWindow>(pointer);
  if (!window || !from || !bytes || !length || from[2] <= 0 || from[3] <= 0) return false;
  NSImage *image = [[NSImage alloc] initWithData:[NSData dataWithBytes:bytes length:length]];
  if (!image || image.size.width <= 0 || image.size.height <= 0) return false;
  if (NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) return false;
  NSRect target = window.frame;
  BayGrowPanel *panel = [[BayGrowPanel alloc] initWithContentRect:NSMakeRect(from[0], from[1], from[2], from[3])
      styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
  panel.releasedWhenClosed = NO;
  panel.opaque = NO;
  panel.backgroundColor = NSColor.clearColor;
  panel.hasShadow = YES;
  panel.ignoresMouseEvents = YES;
  panel.level = window.level;
  panel.animationBehavior = NSWindowAnimationBehaviorNone;
  BayGrowPicture *view = [[BayGrowPicture alloc] initWithFrame:NSMakeRect(0, 0, from[2], from[3])];
  view.wantsLayer = YES;
  view.layer.masksToBounds = YES;
  view.layer.cornerRadius = 12;
  view.picture = [[NSImageView alloc] initWithFrame:NSZeroRect];
  view.picture.image = image;
  view.picture.imageScaling = NSImageScaleAxesIndependently;
  [view addSubview:view.picture];
  panel.contentView = view;
  [view resizeSubviewsWithOldSize:NSZeroSize];
  // A child stays with its destination, including background test copies; neither window becomes key.
  window.alphaValue = 0;
  [window addChildWindow:panel ordered:NSWindowAbove];
  [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
    context.duration = 0.2;
    context.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
    [panel.animator setFrame:target display:YES];
  } completionHandler:^{
    window.alphaValue = 1;
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = 0.1;
      panel.animator.alphaValue = 0;
    } completionHandler:^{
      [window removeChildWindow:panel];
      [panel close];
    }];
  }];
  return true;
}

extern "C" void bay_shell_window_focus(void *window) {
  [Object<NSWindow>(window) makeKeyAndOrderFront:nil];
}

extern "C" void bay_shell_window_set_title(void *pointer, const char *title) {
  NSWindow *window = Object<NSWindow>(pointer);
  NSString *text = Text(title);
  if (![window.title isEqualToString:text]) window.title = text;
}

extern "C" void bay_shell_window_set_profile(void *pointer, const char *profile, const char *const *neighbours, int count) {
  NSWindow *window = Object<NSWindow>(pointer);
  [NNChromeWindowHost showProfile:Text(profile) inWindow:window];
  NSMutableArray<NSString *> *next = [NSMutableArray array];
  for (int i = 0; i < count; i++) [next addObject:Text(neighbours[i])];
  if (next.count) [NNChromeWindowHost prepareProfiles:next forWindow:window];
}

extern "C" void bay_shell_window_set_lights_center(void *window, bool has_center, double x, double y) {
  NSValue *center = has_center ? [NSValue valueWithPoint:NSMakePoint(x, y)] : nil;
  [NNChromeWindowHost setTrafficLightsCenter:center inWindow:Object<NSWindow>(window)];
}

// The traffic lights' modes (Windows.swift setTrafficLightsMode): shown; "hover", shown only while the pointer is over
// the window's top, a strip of the window's colour behind them then, as Zen has it; or hidden, as Arc has them with the
// sidebar closed. Full screen keeps them in the menu bar's reveal, never faded there.
static const CGFloat kLightsStripHeight = 28;

@interface BayLightsStrip : NSView
@property(nonatomic, copy) void (^onHover)(BOOL inside);
@end

@implementation BayLightsStrip {
  NSView *_background;
}

- (instancetype)initInView:(NSView *)content {
  NSRect bounds = content.bounds;
  BOOL flipped = content.isFlipped;
  self = [super initWithFrame:NSMakeRect(0, flipped ? 0 : NSHeight(bounds) - kLightsStripHeight, NSWidth(bounds), kLightsStripHeight)];
  self.autoresizingMask = flipped ? (NSViewWidthSizable | NSViewMaxYMargin) : (NSViewWidthSizable | NSViewMinYMargin);
  _background = [[NSView alloc] initWithFrame:self.bounds];
  _background.wantsLayer = YES;
  _background.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  _background.alphaValue = 0;
  [self addSubview:_background];
  [content addSubview:self];
  return self;
}

- (void)setColor:(NSColor *)color {
  _background.layer.backgroundColor = color.CGColor;
}

- (NSView *)hitTest:(NSPoint)point {
  return nil;
}

- (void)updateTrackingAreas {
  [super updateTrackingAreas];
  for (NSTrackingArea *area in self.trackingAreas) [self removeTrackingArea:area];
  [self addTrackingArea:[[NSTrackingArea alloc] initWithRect:NSZeroRect
                                                     options:NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways | NSTrackingInVisibleRect
                                                       owner:self
                                                    userInfo:nil]];
}

- (BOOL)pointerInside {
  NSWindow *window = self.window;
  return window && NSPointInRect([self convertPoint:window.mouseLocationOutsideOfEventStream fromView:nil], self.bounds);
}

- (void)setRevealed:(BOOL)revealed animated:(BOOL)animated {
  if (!animated) {
    _background.alphaValue = revealed ? 1 : 0;
    return;
  }
  [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
    context.duration = 0.15;
    self->_background.animator.alphaValue = revealed ? 1 : 0;
  }];
}

- (void)mouseEntered:(NSEvent *)event {
  if (self.onHover) self.onHover(YES);
}

- (void)mouseExited:(NSEvent *)event {
  if (self.onHover) self.onHover(NO);
}
@end

static char kLightsStripKey, kLightsModeKey, kLightsObserversKey;

static void CleanupWindowLights(NSWindow *window) {
  if (!window) return;
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  NSArray *lightsObservers = objc_getAssociatedObject(window, &kLightsObserversKey);
  if (lightsObservers) {
    for (id observer in lightsObservers) [center removeObserver:observer];
    objc_setAssociatedObject(window, &kLightsObserversKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  BayLightsStrip *strip = objc_getAssociatedObject(window, &kLightsStripKey);
  if (strip) {
    strip.onHover = nil;
    [strip removeFromSuperview];
    objc_setAssociatedObject(window, &kLightsStripKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
}

static constexpr NSWindowButton kTrafficLights[] = {NSWindowCloseButton, NSWindowMiniaturizeButton, NSWindowZoomButton};

// Faded out, they're hidden too: a button at no opacity still takes the clicks meant for the page under it.
static void FadeTrafficLights(NSWindow *window, BOOL hidden, BOOL animated) {
  NSMutableArray<NSButton *> *buttons = [NSMutableArray array];
  for (NSWindowButton type : kTrafficLights) {
    NSButton *button = [window standardWindowButton:type];
    if (button) [buttons addObject:button];
  }
  BOOL hide = hidden && !(window.styleMask & NSWindowStyleMaskFullScreen);
  if (!hide)
    for (NSButton *button in buttons) button.hidden = NO;
  void (^finish)(void) = ^{
    if (hide)
      for (NSButton *button in buttons)
        if (button.alphaValue == 0) button.hidden = YES;
  };
  if (!animated) {
    for (NSButton *button in buttons) button.alphaValue = hide ? 0 : 1;
    return finish();
  }
  [NSAnimationContext
      runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = 0.15;
        for (NSButton *button in buttons) button.animator.alphaValue = hide ? 0 : 1;
      }
      completionHandler:finish];
}

// The sidebar already animates its own position and opacity. Only the hover strip has an AppKit fade.
static void SetSidebarLights(NSWindow *window, CGFloat opacity) {
  if (window.styleMask & NSWindowStyleMaskFullScreen) opacity = 1;
  for (NSWindowButton type : kTrafficLights) {
    NSButton *button = [window standardWindowButton:type];
    button.alphaValue = opacity;
    button.hidden = opacity == 0;
  }
}

// mode: 0 shown, 1 hover, 2 hidden. `rgba`: the hover strip's colour.
extern "C" void bay_shell_window_set_lights_mode(void *pointer, int mode, double r, double g, double b, double a,
                                                double opacity) {
  NSWindow *window = Object<NSWindow>(pointer);
  NSColor *color = [NSColor colorWithSRGBRed:r green:g blue:b alpha:a];
  NSNumber *before = objc_getAssociatedObject(window, &kLightsModeKey);
  BayLightsStrip *strip = objc_getAssociatedObject(window, &kLightsStripKey);
  if (before && before.intValue == mode) {
    if (mode == 1) [strip setColor:color];
    else SetSidebarLights(window, opacity);
    return;
  }
  objc_setAssociatedObject(window, &kLightsModeKey, @(mode), OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [strip removeFromSuperview];
  objc_setAssociatedObject(window, &kLightsStripKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  if (!objc_getAssociatedObject(window, &kLightsObserversKey)) {
    // Entering full screen shows them in the menu bar's reveal; leaving puts the mode back.
    __weak NSWindow *weakWindow = window;
    void (^changed)(NSNotification *) = ^(NSNotification *note) {
      NSWindow *w = weakWindow;
      if (!w) return;
      int now = [objc_getAssociatedObject(w, &kLightsModeKey) intValue];
      if (now == 0) return;
      BOOL entering = [note.name isEqualToString:NSWindowWillEnterFullScreenNotification];
      BayLightsStrip *s = objc_getAssociatedObject(w, &kLightsStripKey);
      BOOL hidden = now == 2 || !s.pointerInside;
      [s setRevealed:!entering && !hidden animated:NO];
      FadeTrafficLights(w, !entering && hidden, NO);
    };
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    NSArray *observers = @[
      [center addObserverForName:NSWindowWillEnterFullScreenNotification object:window queue:nil usingBlock:changed],
      [center addObserverForName:NSWindowDidExitFullScreenNotification object:window queue:nil usingBlock:changed],
    ];
    objc_setAssociatedObject(window, &kLightsObserversKey, observers, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  NSView *content = window.contentView;
  if (mode != 1 || !content) return SetSidebarLights(window, opacity);
  strip = [[BayLightsStrip alloc] initInView:content];
  [strip setColor:color];
  __weak NSWindow *weakWindow = window;
  __weak BayLightsStrip *weakStrip = strip;
  strip.onHover = ^(BOOL inside) {
    NSWindow *w = weakWindow;
    if (!w) return;
    [weakStrip setRevealed:inside && !(w.styleMask & NSWindowStyleMaskFullScreen) animated:YES];
    FadeTrafficLights(w, !inside, YES);
  };
  objc_setAssociatedObject(window, &kLightsStripKey, strip, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  // A window shown, or the mode changed, with the pointer already there shows them.
  BOOL inside = strip.pointerInside;
  [strip setRevealed:inside && !(window.styleMask & NSWindowStyleMaskFullScreen) animated:YES];
  FadeTrafficLights(window, !inside, YES);
}

extern "C" bool bay_shell_window_is_fullscreen(void *window) {
  return (Object<NSWindow>(window).styleMask & NSWindowStyleMaskFullScreen) != 0;
}

extern "C" void bay_shell_window_toggle_fullscreen(void *window) {
  [Object<NSWindow>(window) toggleFullScreen:nil];
}

// Keep Window on Top: floating over other apps' windows, or back to normal. Returns whether it floats now.
extern "C" bool bay_shell_window_toggle_on_top(void *pointer) {
  NSWindow *window = Object<NSWindow>(pointer);
  window.level = window.level == NSFloatingWindowLevel ? NSNormalWindowLevel : NSFloatingWindowLevel;
  return window.level == NSFloatingWindowLevel;
}

extern "C" bool bay_shell_window_on_top(void *pointer) {
  return Object<NSWindow>(pointer).level == NSFloatingWindowLevel;
}

// The app's appearance: "light", "dark", or "auto" (the Mac's).
extern "C" void bay_shell_set_appearance(const char *mode) {
  NSString *name = Text(mode);
  NSApp.appearance = [name isEqualToString:@"light"]  ? [NSAppearance appearanceNamed:NSAppearanceNameAqua]
                     : [name isEqualToString:@"dark"] ? [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua]
                                                      : nil;
}

// The app closes the window (Windows.swift close): no close report comes back.
extern "C" void bay_shell_window_close(void *pointer) {
  NSWindow *window = Object<NSWindow>(pointer);
  [BayWindowObserver.shared forget:window];
  // Off the screen at once: its content goes before the window does, and Chrome fades a closing window out.
  window.animationBehavior = NSWindowAnimationBehaviorNone;
  [window orderOut:nil];
  [CATransaction flush];
  [NNChromeWindowHost closeWindow:window];
  dispatch_async(dispatch_get_main_queue(), ^{
    [NNChromeWindowHost removeRootViewOfWindow:window];
  });
}

// MARK: - Pages

namespace {

BayPageEvent gPageHandler;

}  // namespace

@interface BayPageDelegate : NSObject <NNCoreWebViewDelegate>
@property(nonatomic) uint64_t token;
- (void)event:(NSString *)name payload:(NSDictionary<NSString *, id> *)payload;
@end

@implementation BayPageDelegate

- (void)webView:(NNCoreWebView *)view event:(NSString *)name payload:(NSDictionary<NSString *, id> *)payload {
  [self event:name payload:payload];
}

- (void)event:(NSString *)name payload:(NSDictionary<NSString *, id> *)payload {
  if (gPageHandler) gPageHandler(_token, name.UTF8String, Json(payload).UTF8String);
}

@end

namespace {

const void *const kDelegateKey = &kDelegateKey;

}  // namespace

// Two-finger swipes across the page, for Back and Forward (SwipeModule.swift's SwipeArea): NNSwipe finds the area over
// the page's content, and its events go out as the page's "swipe".
@interface BaySwipeArea : NSView <NNSwipeTarget>
@property(nonatomic) BOOL canSwipeBack;
@property(nonatomic) BOOL canSwipeForward;
@property(nonatomic) BOOL allowsVerticalMotion;
@property(nonatomic) uint64_t token;
@end

@implementation BaySwipeArea

- (BOOL)tracksUnavailableDirections {
  return NO;
}

- (NSView *)hitTest:(NSPoint)point {
  return nil;
}

- (void)viewDidMoveToWindow {
  [super viewDidMoveToWindow];
  if (self.window)
    [NNSwipe addTarget:self];
  else
    [NNSwipe removeTarget:self];
}

- (void)swipeEvent:(NSDictionary<NSString *, id> *)event {
  if (gPageHandler) gPageHandler(_token, "swipe", Json(event).UTF8String);
}

@end

namespace {

const void *const kSwipeKey = &kSwipeKey;
const void *const kSwipeCleanupKey = &kSwipeCleanupKey;

}  // namespace

// Goes with its page: the page's area leaves the window with it.
@interface BaySwipeCleanup : NSObject
@property(nonatomic, weak) BaySwipeArea *area;
@end

@implementation BaySwipeCleanup
- (void)dealloc {
  BaySwipeArea *area = _area;
  id observer = area ? objc_getAssociatedObject(area, &kSwipeKey) : nil;
  if (observer) [NSNotificationCenter.defaultCenter removeObserver:observer];
  dispatch_async(dispatch_get_main_queue(), ^{
    [area removeFromSuperview];
  });
}
@end

// Which ways the page can be swiped now; the area comes with the first call. GPUI's view is over the pages and routes
// their input, so NNSwipe hits it: the area sits in the window's content view, over the page's frame, and follows it.
static void PlaceSwipeArea(NSView *view, BaySwipeArea *area) {
  NSView *root = view.window.contentView;
  if (!root || view.isHiddenOrHasHiddenAncestor) {
    area.hidden = YES;
    return;
  }
  if (area.superview != root) [root addSubview:area positioned:NSWindowAbove relativeTo:nil];
  area.frame = [view convertRect:view.bounds toView:root];
  area.hidden = NO;
}

extern "C" void bay_shell_page_set_swipe(void *page, bool back, bool forward, bool vertical) {
  NSView<BayPage> *view = Page(page);
  BaySwipeArea *area = objc_getAssociatedObject(view, kSwipeKey);
  if (!area) {
    area = [[BaySwipeArea alloc] initWithFrame:NSZeroRect];
    area.token = [(BayPageDelegate *)objc_getAssociatedObject(view, kDelegateKey) token];
    objc_setAssociatedObject(view, kSwipeKey, area, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    view.postsFrameChangedNotifications = YES;
    __weak NSView *weakView = view;
    __weak BaySwipeArea *weakArea = area;
    id observer = [NSNotificationCenter.defaultCenter addObserverForName:NSViewFrameDidChangeNotification
                                                                  object:view
                                                                   queue:nil
                                                              usingBlock:^(NSNotification *) {
                                                                if (weakView && weakArea) PlaceSwipeArea(weakView, weakArea);
                                                              }];
    objc_setAssociatedObject(area, &kSwipeKey, observer, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    BaySwipeCleanup *cleanup = [[BaySwipeCleanup alloc] init];
    cleanup.area = area;
    objc_setAssociatedObject(view, kSwipeCleanupKey, cleanup, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  }
  area.canSwipeBack = back;
  area.canSwipeForward = forward;
  area.allowsVerticalMotion = vertical;
  if (!back && !forward) {
    area.hidden = YES;
    return;
  }
  PlaceSwipeArea(view, area);
}

// Development: a two-finger swipe replayed at `x`, `y` (points from the content's top-left) inside the app, as
// NNSwipe's tests do. `steps` is a JSON array of {phase, dx, dy}. The report goes to stderr.
extern "C" void bay_shell_window_simulate_swipe(void *pointer, double x, double y, const char *steps) {
  NSData *data = [Text(steps) dataUsingEncoding:NSUTF8StringEncoding];
  NSArray *list = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  if (![list isKindOfClass:NSArray.class]) return;
  [NNSwipe simulateInWindow:Object<NSWindow>(pointer)
                       point:NSMakePoint(x, y)
                       steps:list
      ignoreSystemPreference:YES
                  completion:^(NSDictionary<NSString *, id> *result) {
                    NSLog(@"bay: swipe %@", result[@"where"]);
                  }];
}

// Development: mouse events sent to this window alone (never the system's queue), one per step, a frame apart:
// `steps` is a JSON array of {type: "move" | "down" | "drag" | "up" | "middleDown" | "middleUp" | "rightDown" |
// "rightUp" | "scroll", x, y, modifiers?, dy?, dx?, phase?} in points from the content's top-left; `modifiers` lists "shift", "command", "option" or "control", and `clicks` is the
// click count (2 for a double click's second press).
extern "C" void bay_shell_window_simulate_mouse(void *pointer, const char *steps) {
  // A window, or a view in one (a plain GPUI window's, as Settings is).
  id object = (__bridge id)pointer;
  NSWindow *window = [object isKindOfClass:NSView.class] ? ((NSView *)object).window : Object<NSWindow>(pointer);
  if (!window) return;
  NSData *data = [Text(steps) dataUsingEncoding:NSUTF8StringEncoding];
  NSArray<NSDictionary *> *list = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  if (![list isKindOfClass:NSArray.class]) return;
  NSView *content = window.contentView;
  for (NSUInteger i = 0; i < list.count; i++) {
    NSDictionary *s = list[i];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(i * 16 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
      double x = [s[@"x"] doubleValue], y = [s[@"y"] doubleValue];
      NSPoint local = content.isFlipped ? NSMakePoint(x, y) : NSMakePoint(x, NSHeight(content.bounds) - y);
      NSPoint at = [content convertPoint:local toView:nil];
      NSString *kind = s[@"type"];
      // A scroll by `dy` points down the content (a wheel or trackpad), to the view under the pointer.
      if ([kind isEqualToString:@"scroll"]) {
        NSPoint screen = [window convertPointToScreen:at];
        CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
        CGEventRef wheel = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel, 2, (int32_t)-[s[@"dy"] doubleValue],
                                                         (int32_t)[s[@"dx"] doubleValue]);
        // A trackpad's: `phase` began, changed, ended or cancelled (`dx` right, as the fingers go).
        NSDictionary<NSString *, NSNumber *> *phases = @{@"began" : @1, @"changed" : @2, @"ended" : @4, @"cancelled" : @8};
        if (NSNumber *phase = [s[@"phase"] isKindOfClass:NSString.class] ? phases[s[@"phase"]] : nil) {
          CGEventSetIntegerValueField(wheel, kCGScrollWheelEventIsContinuous, 1);
          CGEventSetIntegerValueField(wheel, kCGScrollWheelEventScrollPhase, phase.longLongValue);
        }
        // Synthetic wheel events can have a zero timestamp. Use the same uptime clock
        // as NSEvent so the dev harness measures event-to-presentation latency.
        CGEventSetTimestamp(wheel, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
        CGEventSetLocation(wheel, CGPointMake(screen.x, top - screen.y));
        CGEventSetIntegerValueField(wheel, kCGMouseEventWindowUnderMousePointer, window.windowNumber);
        CGEventSetIntegerValueField(wheel, kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent, window.windowNumber);
        NSEvent *event = [NSEvent eventWithCGEvent:wheel];
        CFRelease(wheel);
        NSView *under = [content hitTest:[content.superview convertPoint:at fromView:nil]];
        if (under) [under scrollWheel:event];
        return;
      }
      NSDictionary<NSString *, NSNumber *> *types = @{
        @"move" : @(NSEventTypeMouseMoved),
        @"down" : @(NSEventTypeLeftMouseDown),
        @"up" : @(NSEventTypeLeftMouseUp),
        @"middleDown" : @(NSEventTypeOtherMouseDown),
        @"middleUp" : @(NSEventTypeOtherMouseUp),
        @"rightDown" : @(NSEventTypeRightMouseDown),
        @"rightUp" : @(NSEventTypeRightMouseUp),
      };
      NSEventType type = types[kind] ? (NSEventType)types[kind].unsignedIntegerValue : NSEventTypeLeftMouseDragged;
      NSEventModifierFlags flags = 0;
      NSDictionary<NSString *, NSNumber *> *keys = @{
        @"shift" : @(NSEventModifierFlagShift),
        @"command" : @(NSEventModifierFlagCommand),
        @"option" : @(NSEventModifierFlagOption),
        @"control" : @(NSEventModifierFlagControl),
      };
      for (NSString *name in [s[@"modifiers"] isKindOfClass:NSArray.class] ? s[@"modifiers"] : @[]) {
        flags |= keys[name].unsignedIntegerValue;
      }
      BOOL lifted = type == NSEventTypeLeftMouseUp || type == NSEventTypeOtherMouseUp ||
                    type == NSEventTypeRightMouseUp || type == NSEventTypeMouseMoved;
      NSEvent *event = [NSEvent mouseEventWithType:type
                                          location:at
                                     modifierFlags:flags
                                         timestamp:NSProcessInfo.processInfo.systemUptime
                                      windowNumber:window.windowNumber
                                           context:nil
                                       eventNumber:0
                                        clickCount:s[@"clicks"] ? [s[@"clicks"] integerValue] : 1
                                          pressure:lifted ? 0 : 1];
      BOOL right = type == NSEventTypeRightMouseDown || type == NSEventTypeRightMouseUp;
      if (right || type == NSEventTypeOtherMouseDown || type == NSEventTypeOtherMouseUp) {
        // The right and middle buttons: AppKit's constructor leaves the button's number unset.
        CGEventRef copy = CGEventCreateCopy(event.CGEvent);
        CGEventSetIntegerValueField(copy, kCGMouseEventButtonNumber, right ? 1 : 2);
        event = [NSEvent eventWithCGEvent:copy];
        CFRelease(copy);
      }
      // Each event goes straight to a view, never through the window: AppKit takes a click a window is sent as the
      // person's, which can make the app active and take the screen from whatever the person is using. A move goes
      // to the view under the pointer (as its tracking area's would), a press too, and a drag or release to the view
      // the press went to.
      static NSView *pressed = nil;
      NSView *under = [content hitTest:[content.superview convertPoint:at fromView:nil]];
      switch (type) {
        case NSEventTypeMouseMoved:
          [under mouseMoved:event];
          break;
        case NSEventTypeLeftMouseDown:
          pressed = under;
          [under mouseDown:event];
          break;
        case NSEventTypeLeftMouseDragged:
          [(pressed ?: under) mouseDragged:event];
          break;
        case NSEventTypeLeftMouseUp:
          [(pressed ?: under) mouseUp:event];
          pressed = nil;
          break;
        case NSEventTypeOtherMouseDown:
          [under otherMouseDown:event];
          break;
        case NSEventTypeOtherMouseUp:
          [under otherMouseUp:event];
          break;
        case NSEventTypeRightMouseDown:
          [under rightMouseDown:event];
          break;
        case NSEventTypeRightMouseUp:
          [under rightMouseUp:event];
          break;
        default:
          break;
      }
    });
  }
}

// Development, test instances: key presses as the keyboard sends them, a few frames apart, through AppKit's own order:
// the window's key equivalents (GPUI's bindings and a page's), then the main menu's, then the first responder's key
// down. `steps` is a JSON array of {key, modifiers}: key a character or "enter", "escape", "tab", "space",
// "backspace", "delete", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "f1"…"f12"; modifiers
// as the mouse's. Each press goes to the window's own objects, never through NSApp, so the app stays in the background.
// What took each press is read back with bay_shell_simulated_keys once they've all run.
static NSString *gSimulatedKeys;

namespace {

int KeyCodeForCharacter(NSString *wanted) {
  TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
  if (!source) return -1;
  CFDataRef data = static_cast<CFDataRef>(TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData));
  int found = -1;
  if (data) {
    const UCKeyboardLayout *layout = reinterpret_cast<const UCKeyboardLayout *>(CFDataGetBytePtr(data));
    for (UInt16 code = 0; code < 128; ++code) {
      UInt32 dead = 0;
      UniChar chars[8];
      UniCharCount length = 0;
      if (UCKeyTranslate(layout, code, kUCKeyActionDown, 0, LMGetKbdType(), kUCKeyTranslateNoDeadKeysBit, &dead, 8,
                         &length, chars) != noErr || !length)
        continue;
      if ([[[NSString alloc] initWithCharacters:chars length:length] isEqualToString:wanted.lowercaseString]) {
        found = code;
        break;
      }
    }
  }
  CFRelease(source);
  return found;
}

}  // namespace

extern "C" void bay_shell_window_simulate_keys(void *pointer, const char *steps) {
  id object = (__bridge id)pointer;
  NSWindow *window = [object isKindOfClass:NSView.class] ? ((NSView *)object).window : Object<NSWindow>(pointer);
  NSArray<NSDictionary *> *list =
      [NSJSONSerialization JSONObjectWithData:[Text(steps) dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
  gSimulatedKeys = nil;
  if (!window || ![list isKindOfClass:NSArray.class]) {
    gSimulatedKeys = @"[]";
    return;
  }
  // (key code, function key) for the named keys.
  NSDictionary<NSString *, NSArray *> *named = @{
    @"enter" : @[ @36, @NO ], @"tab" : @[ @48, @NO ], @"space" : @[ @49, @NO ], @"backspace" : @[ @51, @NO ],
    @"escape" : @[ @53, @NO ], @"delete" : @[ @117, @YES ], @"left" : @[ @123, @YES ], @"right" : @[ @124, @YES ],
    @"down" : @[ @125, @YES ], @"up" : @[ @126, @YES ], @"home" : @[ @115, @YES ], @"end" : @[ @119, @YES ],
    @"pageup" : @[ @116, @YES ], @"pagedown" : @[ @121, @YES ],
  };
  NSArray<NSNumber *> *fkeys = @[ @122, @120, @99, @118, @96, @97, @98, @100, @101, @109, @103, @111 ];
  NSMutableArray *results = [NSMutableArray array];
  for (NSUInteger i = 0; i < list.count; i++) {
    NSDictionary *s = list[i];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)((i + 1) * 120 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
      NSString *key = [s[@"key"] isKindOfClass:NSString.class] ? s[@"key"] : @"";
      NSEventModifierFlags flags = 0;
      NSDictionary<NSString *, NSNumber *> *modifierFlags = @{
        @"shift" : @(NSEventModifierFlagShift),
        @"command" : @(NSEventModifierFlagCommand),
        @"option" : @(NSEventModifierFlagOption),
        @"control" : @(NSEventModifierFlagControl),
      };
      for (NSString *name in [s[@"modifiers"] isKindOfClass:NSArray.class] ? s[@"modifiers"] : @[])
        flags |= modifierFlags[name].unsignedIntegerValue;
      int code = 0;
      if (NSArray *n = named[key.lowercaseString]) {
        code = [n[0] intValue];
        if ([n[1] boolValue]) flags |= NSEventModifierFlagFunction | NSEventModifierFlagNumericPad;
      } else if ([key.lowercaseString rangeOfString:@"^f([1-9]|1[0-2])$" options:NSRegularExpressionSearch].location != NSNotFound) {
        code = fkeys[[key substringFromIndex:1].intValue - 1].intValue;
        flags |= NSEventModifierFlagFunction;
      } else {
        code = KeyCodeForCharacter(key);
        if (code < 0) {
          [results addObject:@{@"key" : key, @"error" : @"Unknown key"}];
          if (results.count == list.count) gSimulatedKeys = Json(results);
          return;
        }
      }
      // Built from the key code, as the keyboard's events are: the system derives their characters from the layout,
      // so menus match them the way they match a real press.
      NSEvent *(^make)(bool) = ^(bool isDown) {
        CGEventRef cg = CGEventCreateKeyboardEvent(NULL, (CGKeyCode)code, isDown);
        CGEventSetFlags(cg, (CGEventFlags)flags);
        NSEvent *event = [NSEvent eventWithCGEvent:cg];
        CFRelease(cg);
        return event;
      };
      NSEvent *down = make(true);
      NSString *took = @"keyDown";
      // AppKit never offers a Tab without Command or Control as a key equivalent.
      bool held = flags & (NSEventModifierFlagCommand | NSEventModifierFlagControl);
      if ([key isEqualToString:@"tab"] && !held) [window.firstResponder keyDown:down];
      else if ([window performKeyEquivalent:down]) took = @"window";
      else if ([NSApp.mainMenu performKeyEquivalent:down]) took = @"menu";
      else [window.firstResponder keyDown:down];
      [window.firstResponder keyUp:make(false)];
      [results addObject:@{@"key" : key, @"modifiers" : s[@"modifiers"] ?: @[], @"took" : took}];
      if (results.count == list.count) gSimulatedKeys = Json(results);
    });
  }
}

// Development: every item in the main menu with a key equivalent, as JSON {path, key, modifiers, hidden, enabled}.
extern "C" char *bay_shell_menu_keys(void) {
  NSMutableArray *out = [NSMutableArray array];
  __block void (^walk)(NSMenu *, NSString *);
  __block __weak void (^weakWalk)(NSMenu *, NSString *);
  weakWalk = walk = ^(NSMenu *menu, NSString *path) {
    [menu update];
    for (NSMenuItem *item in menu.itemArray) {
      NSString *here = path.length ? [NSString stringWithFormat:@"%@ › %@", path, item.title] : item.title;
      if (item.submenu) weakWalk(item.submenu, here);
      if (!item.keyEquivalent.length) continue;
      NSMutableArray *mods = [NSMutableArray array];
      NSEventModifierFlags m = item.keyEquivalentModifierMask;
      if (m & NSEventModifierFlagControl) [mods addObject:@"control"];
      if (m & NSEventModifierFlagOption) [mods addObject:@"option"];
      if (m & NSEventModifierFlagShift) [mods addObject:@"shift"];
      if (m & NSEventModifierFlagCommand) [mods addObject:@"command"];
      NSString *key = item.keyEquivalent;
      NSMutableString *spelled = [NSMutableString string];
      for (NSUInteger i = 0; i < key.length; i++) {
        unichar c = [key characterAtIndex:i];
        if (c < 0x20 || c >= 0xF700) [spelled appendFormat:@"U+%04X", c];
        else [spelled appendFormat:@"%C", c];
      }
      [out addObject:@{
        @"path" : here,
        @"key" : spelled,
        @"modifiers" : mods,
        @"hidden" : @(item.hidden),
        @"enabled" : @(item.enabled),
        @"action" : item.action ? NSStringFromSelector(item.action) : @"",
      }];
    }
  };
  walk(NSApp.mainMenu, @"");
  return strdup(Json(out).UTF8String);
}

extern "C" char *bay_shell_simulated_keys(void) { return strdup((gSimulatedKeys ?: @"null").UTF8String); }

extern "C" void bay_shell_set_page_handler(BayPageEvent handler) {
  gPageHandler = handler;
}

extern "C" void *bay_shell_page_new(uint64_t token, bool webkit, const char *profile, const char *url, const char *adopt_id,
                                    const char *transfer_key, bool peek_links) {
  BayPageDelegate *delegate = [[BayPageDelegate alloc] init];
  delegate.token = token;
  if (webkit) {
    BayWebKitPage *page = [[BayWebKitPage alloc] initWithProfile:Text(profile)
                                                             url:OptionalText(url)
                                                         adoptId:OptionalText(adopt_id)
                                                     transferKey:OptionalText(transfer_key)
                                                         onEvent:^(NSString *name, NSDictionary<NSString *, id> *payload) {
                                                           [delegate event:name payload:payload];
                                                         }];
    objc_setAssociatedObject(page, kDelegateKey, delegate, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return (__bridge_retained void *)page;
  }
  NNCoreWebView *view = [[NNCoreWebView alloc] initWithFrame:NSZeroRect];
  // The view's delegate is weak: the view keeps it.
  objc_setAssociatedObject(view, kDelegateKey, delegate, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  view.delegate = delegate;
  view.profile = Text(profile);
  view.initialURL = OptionalText(url);
  view.adoptId = OptionalText(adopt_id);
  view.transferKey = OptionalText(transfer_key);
  view.peekLinks = peek_links;
  view.visible = NO;
  return (__bridge_retained void *)view;
}

extern "C" void bay_shell_page_prepare_embed(void *page) {
  NSView<BayPage> *view = Page(page);
  if (![view isKindOfClass:NNCoreWebView.class]) return;
  NNCoreWebView *embed = (NNCoreWebView *)view;
  embed.standalone = YES;
  embed.suppressFocusAfterLoad = YES;
  embed.autoPictureInPicture = NO;
}

extern "C" void bay_shell_page_set_visible(void *page, bool visible) {
  NSView<BayPage> *view = Page(page);
  if (view.visible != visible) view.visible = visible;
}

extern "C" void bay_shell_page_set_warm(void *page, bool warm) {
  NSView<BayPage> *view = Page(page);
  if (view.warm != warm) view.warm = warm;
}

extern "C" void bay_shell_page_set_peek_links(void *page, bool peek_links) {
  Page(page).peekLinks = peek_links;
}

extern "C" void bay_shell_page_set_muted(void *page, bool muted) {
  [Page(page) setMuted:muted];
}

extern "C" void bay_shell_page_load(void *page, const char *url, bool user_initiated) {
  [Page(page) loadURL:Text(url) userInitiated:user_initiated];
}

// The page's commands that take nothing: "back", "forward", "reload", "reloadIgnoringCache", "stop", "focus",
// "print", "devTools", "close".
extern "C" void bay_shell_page_command(void *page, const char *command) {
  NSView<BayPage> *view = Page(page);
  NSString *name = Text(command);
  if ([name isEqualToString:@"back"]) [view goBack];
  else if ([name isEqualToString:@"forward"]) [view goForward];
  else if ([name isEqualToString:@"reload"]) [view reload];
  else if ([name isEqualToString:@"reloadIgnoringCache"]) [view reloadIgnoringCache];
  else if ([name isEqualToString:@"stop"]) [view stopLoading];
  else if ([name isEqualToString:@"focus"]) [view focusPage];
  else if ([name isEqualToString:@"print"]) [view print];
  else if ([name isEqualToString:@"devTools"]) [view showDevTools];
  else if ([name isEqualToString:@"close"]) [view closeBrowser];
}

extern "C" void bay_shell_page_zoom(void *page, int direction) {
  [Page(page) zoomStep:direction];
}

extern "C" void bay_shell_page_find(void *page, const char *text, bool forward, bool find_next) {
  [Page(page) find:Text(text) forward:forward findNext:find_next];
}

extern "C" void bay_shell_page_stop_finding(void *page, bool clear_selection) {
  [Page(page) stopFinding:clear_selection];
}

extern "C" void bay_shell_page_go_to_offset(void *page, int offset) {
  [Page(page) goToHistoryOffset:offset];
}

extern "C" void bay_shell_page_run_command(void *page, const char *name) {
  [Page(page) runPageCommand:Text(name)];
}

extern "C" void bay_shell_page_dev_tools(void *page, const char *panel) {
  [Page(page) showDevToolsPanel:OptionalText(panel)];
}

extern "C" void bay_shell_page_set_zoom(void *page, double factor) {
  [Page(page) setZoomFactor:factor];
}

extern "C" void bay_shell_page_resolve_unresponsive(void *page, bool terminate) {
  [Page(page) resolveUnresponsive:terminate];
}

extern "C" void bay_shell_page_set_frozen(void *page, bool frozen) {
  NSView<BayPage> *view = Page(page);
  if (view.frozen != frozen) view.frozen = frozen;
}

// Discards the page, keeping its tab (unload: Chrome's tab discarding frees it entirely).
extern "C" void bay_shell_page_discard(void *page, bool unload) {
  [Page(page) discard:unload];
}

extern "C" bool bay_shell_page_is_discarded(void *page) {
  return Page(page).discarded;
}

// Runs `code` in the page; `done` gets its JSON result (NULL on failure) on the main thread, once.
extern "C" void bay_shell_page_evaluate(void *page, const char *code, void *context, void (*done)(void *, const char *)) {
  [Page(page) evaluate:Text(code)
                             completion:^(NSString *json) {
                               done(context, json.UTF8String);
                             }];
}

// The page as painted (capturePicture at `scale`, a JPEG): JSON {data, frame} to `done` on the main thread, once; NULL
// when the page is hidden, unpainted or hung.
extern "C" void bay_shell_page_capture_picture(void *page, double scale, void *context, void (*done)(void *, const char *)) {
  [Page(page) capturePicture:scale
                                   completion:^(NSDictionary<NSString *, id> *picture) {
                                     done(context, picture ? Json(picture).UTF8String : nullptr);
                                   }];
}

// The page's connection (securityInfo: level, certificate, protocol): JSON to `done` on the main thread, once.
extern "C" void bay_shell_page_security_info(void *page, void *context, void (*done)(void *, const char *)) {
  [Page(page) securityInfo:^(NSDictionary<NSString *, id> *info) {
    NSString *json = Json(info);
    dispatch_async(dispatch_get_main_queue(), ^{
      done(context, json.UTF8String);
    });
  }];
}

// Clears the cookies and site data the page's engine holds for its site (clearSiteData): JSON {cookies, storage} to
// `done`, once.
extern "C" void bay_shell_page_clear_site_data(void *page, void *context, void (*done)(void *, const char *)) {
  [Page(page) clearSiteData:^(NSDictionary<NSString *, id> *result) {
    NSString *json = Json(result);
    dispatch_async(dispatch_get_main_queue(), ^{
      done(context, json.UTF8String);
    });
  }];
}

// Site data plus the actual page profile's cache; WebKit's website records include its cache already.
extern "C" void bay_shell_page_clear_site_cache(void *page, void *context, void (*done)(void *, const char *)) {
  void (^answer)(NSDictionary *) = ^(NSDictionary *result) {
    NSString *json = Json(result);
    dispatch_async(dispatch_get_main_queue(), ^{ done(context, json.UTF8String); });
  };
  NSView<BayPage> *view = Page(page);
  if ([view isKindOfClass:NNCoreWebView.class]) [(NNCoreWebView *)view clearSiteDataAndCache:answer];
  else [view clearSiteData:answer];
}

// The page's back and forward list: JSON [{url, title, offset}], to `done` on the main thread, once.
extern "C" void bay_shell_page_history(void *page, void *context, void (*done)(void *, const char *)) {
  [Page(page) navigationEntries:^(NSArray<NSDictionary<NSString *, id> *> *entries) {
    done(context, Json(entries).UTF8String);
  }];
}

// Clears the profile's data of `types` ("history", "siteData", "cache"; a JSON array) since `since_ms` (0: all time).
// `done` runs on the main thread once the engine says it's done, with the types it couldn't clear (a JSON array), or
// NULL when it has no such profile to clear.
extern "C" void bay_shell_clear_browsing_data(const char *profile, const char *types, double since_ms, void *context,
                                              void (*done)(void *, const char *)) {
  NSData *data = [Text(types) dataUsingEncoding:NSUTF8StringEncoding];
  NSArray *list = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  if (![list isKindOfClass:NSArray.class]) list = @[];
  NSString *name = Text(profile);
  nncore_host::WithProfile(name, ^(NNCoreProfile *loaded) {
    if (![loaded respondsToSelector:@selector(clearBrowsingData:since:whenDone:)]) return done(context, nullptr);
    [NNCoreServices clearBrowsingData:name
                                types:list
                                since:since_ms
                           completion:^(NSArray<NSString *> *failed) {
                             dispatch_async(dispatch_get_main_queue(), ^{
                               done(context, Json(failed).UTF8String);
                             });
                           }];
  });
}

extern "C" void bay_shell_fetch(const char *url, void *context, void (*done)(void *, const char *)) {
  static NSURLSession *session = [NSURLSession sessionWithConfiguration:NSURLSessionConfiguration.ephemeralSessionConfiguration];
  NSURL *target = [NSURL URLWithString:Text(url)];
  if (!target) return done(context, nullptr);
  NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:target];
  request.timeoutInterval = 8;
  [[session dataTaskWithRequest:request
              completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
                NSInteger status = [response isKindOfClass:NSHTTPURLResponse.class] ? ((NSHTTPURLResponse *)response).statusCode : 0;
                NSString *body = !error && status >= 200 && status < 300 && data
                                     ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding]
                                           ?: [[NSString alloc] initWithData:data encoding:NSISOLatin1StringEncoding]
                                     : nil;
                dispatch_async(dispatch_get_main_queue(), ^{
                  done(context, body.UTF8String);
                });
              }] resume];
}

// Collects a bounded response before creating its string or JSON; plugin redirects are checked in Rust.
@interface BayRequestEntry : NSObject
@property(nonatomic) NSUInteger limit;
@property(nonatomic) BOOL redirects;
@property(nonatomic, strong) NSMutableData *body;
@property(nonatomic, strong) NSURLResponse *response;
@property(nonatomic, strong) NSError *failure;
@property(nonatomic, copy) void (^done)(NSData *, NSURLResponse *, NSError *);
@end
@implementation BayRequestEntry
- (instancetype)init {
  if ((self = [super init])) _body = [NSMutableData data];
  return self;
}
@end

// Pooled shared NSURLSessions (standard vs anonymous) keyed by taskIdentifier so bounded,
// no-redirect, and anonymous requests reuse TCP/TLS/HTTP2 connections instead of creating
// and invalidating a session per request.
@interface BayRequestPool : NSObject <NSURLSessionDataDelegate>
@property(nonatomic, strong, readonly) NSURLSession *session;
@end
@implementation BayRequestPool {
  NSMutableDictionary<NSNumber *, BayRequestEntry *> *_entries;
}
- (instancetype)initAnonymous:(BOOL)anonymous {
  if ((self = [super init])) {
    _entries = [NSMutableDictionary dictionary];
    NSURLSessionConfiguration *configuration = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    if (anonymous) {
      configuration.URLCredentialStorage = nil;
      configuration.HTTPCookieStorage = nil;
    }
    NSOperationQueue *queue = [NSOperationQueue new];
    queue.maxConcurrentOperationCount = 1;
    _session = [NSURLSession sessionWithConfiguration:configuration delegate:self delegateQueue:queue];
  }
  return self;
}
- (NSURLSessionDataTask *)taskWithRequest:(NSURLRequest *)request
                                    limit:(NSUInteger)limit
                                redirects:(BOOL)redirects
                                     done:(void (^)(NSData *, NSURLResponse *, NSError *))done {
  BayRequestEntry *entry = [BayRequestEntry new];
  entry.limit = limit;
  entry.redirects = redirects;
  entry.done = done;
  NSURLSessionDataTask *task = [_session dataTaskWithRequest:request];
  @synchronized(self) {
    _entries[@(task.taskIdentifier)] = entry;
  }
  return task;
}
- (BayRequestEntry *)entryForTask:(NSURLSessionTask *)task {
  @synchronized(self) {
    return _entries[@(task.taskIdentifier)];
  }
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
             completionHandler:(void (^)(NSURLRequest *))completion {
  BayRequestEntry *entry = [self entryForTask:task];
  completion(entry && entry.redirects ? request : nil);
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task
    didReceiveResponse:(NSURLResponse *)response completionHandler:(void (^)(NSURLSessionResponseDisposition))completion {
  BayRequestEntry *entry = [self entryForTask:task];
  if (!entry) return completion(NSURLSessionResponseCancel);
  entry.response = response;
  if (entry.limit && response.expectedContentLength > 0 && (uint64_t)response.expectedContentLength > entry.limit) {
    entry.failure = [NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorDataLengthExceedsMaximum userInfo:nil];
    completion(NSURLSessionResponseCancel);
  } else {
    completion(NSURLSessionResponseAllow);
  }
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task didReceiveData:(NSData *)data {
  BayRequestEntry *entry = [self entryForTask:task];
  if (!entry || entry.failure) return;
  if (entry.limit && (data.length > entry.limit || entry.body.length > entry.limit - data.length)) {
    entry.failure = [NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorDataLengthExceedsMaximum userInfo:nil];
    [entry.body setLength:0];
    [task cancel];
  } else {
    [entry.body appendData:data];
  }
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error {
  BayRequestEntry *entry;
  @synchronized(self) {
    NSNumber *key = @(task.taskIdentifier);
    entry = _entries[key];
    [_entries removeObjectForKey:key];
  }
  if (entry.done) {
    void (^done)(NSData *, NSURLResponse *, NSError *) = entry.done;
    entry.done = nil;
    done(entry.body, entry.response, entry.failure ?: error);
  }
}
@end

static BayRequestPool *RequestPool(BOOL anonymous) {
  static BayRequestPool *standardPool;
  static BayRequestPool *anonymousPool;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    standardPool = [[BayRequestPool alloc] initAnonymous:NO];
    anonymousPool = [[BayRequestPool alloc] initAnonymous:YES];
  });
  return anonymous ? anonymousPool : standardPool;
}

// The requests that may still be cancelled, by their token.
static NSMutableDictionary<NSNumber *, NSURLSessionDataTask *> *Requests() {
  static NSMutableDictionary *tasks = [NSMutableDictionary dictionary];
  return tasks;
}

// A request to a service (bay_live::net::Request as JSON: url, method, headers, body), with no cookies or cache kept:
// `done` gets {status, headers (names in lower case), url (where it answered from), body} on the main thread, or
// {error} when it got no answer.
extern "C" uint64_t bay_shell_request_cancellable(const char *json, void *context, void (*done)(void *, const char *)) {
  static uint64_t nextToken = 0;
  NSData *data = [Text(json) dataUsingEncoding:NSUTF8StringEncoding];
  id parsed = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  NSDictionary *spec = [parsed isKindOfClass:NSDictionary.class] ? parsed : @{};
  NSURL *target = [spec[@"url"] isKindOfClass:NSString.class] ? [NSURL URLWithString:spec[@"url"]] : nil;
  const uint64_t token = ++nextToken;
  void (^answer)(NSDictionary *) = ^(NSDictionary *value) {
    NSString *text = Json(value);
    dispatch_async(dispatch_get_main_queue(), ^{
      [Requests() removeObjectForKey:@(token)];
      done(context, text.UTF8String);
    });
  };
  if (!target) {
    answer(@{@"error" : @"bad address"});
    return token;
  }
  NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:target];
  request.timeoutInterval = 30;
  request.HTTPShouldHandleCookies = NO;
  if ([spec[@"method"] isKindOfClass:NSString.class]) request.HTTPMethod = spec[@"method"];
  if ([spec[@"body"] isKindOfClass:NSString.class]) request.HTTPBody = [spec[@"body"] dataUsingEncoding:NSUTF8StringEncoding];
  // A body that isn't text (sync's sealed files) goes as base64, and `binary` answers with the body as base64 too.
  if ([spec[@"bodyBase64"] isKindOfClass:NSString.class])
    request.HTTPBody = [[NSData alloc] initWithBase64EncodedString:spec[@"bodyBase64"] options:0];
  BOOL binary = [spec[@"binary"] isEqual:@YES];
  if ([spec[@"headers"] isKindOfClass:NSArray.class]) {
    for (id pair in spec[@"headers"]) {
      if ([pair isKindOfClass:NSArray.class] && [pair count] == 2 && [pair[0] isKindOfClass:NSString.class] &&
          [pair[1] isKindOfClass:NSString.class])
        [request setValue:pair[1] forHTTPHeaderField:pair[0]];
    }
  }
  const NSUInteger limit = [spec[@"maxResponseBytes"] isKindOfClass:NSNumber.class] ? [spec[@"maxResponseBytes"] unsignedLongLongValue] : 0;
  const BOOL redirects = ![spec[@"redirects"] isEqual:@NO];
  const BOOL anonymous = [spec[@"anonymous"] isEqual:@YES];
  void (^completed)(NSData *, NSURLResponse *, NSError *) = ^(NSData *body, NSURLResponse *response, NSError *error) {
          if (error || ![response isKindOfClass:NSHTTPURLResponse.class])
            return answer(@{@"error" : error.code == NSURLErrorDataLengthExceedsMaximum ? @"answer too large" :
                error.code == NSURLErrorCancelled ? @"cancelled" : @"no answer"});
          NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
          NSMutableDictionary *headers = [NSMutableDictionary dictionary];
          [http.allHeaderFields enumerateKeysAndObjectsUsingBlock:^(id key, id value, BOOL *) {
            if ([key isKindOfClass:NSString.class] && [value isKindOfClass:NSString.class])
              headers[[key lowercaseString]] = value;
          }];
          // The address it answered from, after any redirect.
          NSString *url = http.URL.absoluteString ?: @"";
          if (binary)
            return answer(@{@"status" : @(http.statusCode), @"headers" : headers, @"url" : url,
                            @"bodyBase64" : [body ?: [NSData data] base64EncodedStringWithOptions:0]});
          NSString *text = body ? [[NSString alloc] initWithData:body encoding:NSUTF8StringEncoding] : @"";
          answer(@{@"status" : @(http.statusCode), @"headers" : headers, @"url" : url, @"body" : text ?: @""});
        };
  NSURLSessionDataTask *task =
      [RequestPool(anonymous) taskWithRequest:request limit:limit redirects:redirects done:completed];
  Requests()[@(token)] = task;
  [task resume];
  return token;
}

extern "C" void bay_shell_request(const char *json, void *context, void (*done)(void *, const char *)) {
  bay_shell_request_cancellable(json, context, done);
}

extern "C" void bay_shell_cancel_request(uint64_t token) {
  [Requests()[@(token)] cancel];
}

// Visit Anyway on a page the content blocker stopped: for this run, or kept (remember). `done` gets an error or NULL.
extern "C" void bay_shell_allow_blocked_page(const char *host, bool allowed, bool remember, void *context,
                                             void (*done)(void *, const char *)) {
  [NNCoreContentBlocker setPageAllowed:allowed
                                onHost:Text(host)
                              remember:remember
                            completion:^(NSString *error) {
                              done(context, error.UTF8String);
                            }];
}

// Settings' content blocker (NNCoreContentBlocker): `command` with its JSON arguments; `done` gets a JSON answer, with
// "error" when the change failed (and changed nothing).
extern "C" void bay_shell_content_blocker(const char *command, const char *args, void *context,
                                          void (*done)(void *, const char *)) {
  NSString *name = Text(command);
  NSData *data = [Text(args) dataUsingEncoding:NSUTF8StringEncoding];
  id parsed = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  NSDictionary *a = [parsed isKindOfClass:NSDictionary.class] ? parsed : @{};
  NSString *(^string)(NSString *) = ^NSString *(NSString *key) {
    return [a[key] isKindOfClass:NSString.class] ? a[key] : @"";
  };
  BOOL (^boolean)(NSString *) = ^BOOL(NSString *key) {
    return [a[key] respondsToSelector:@selector(boolValue)] && [a[key] boolValue];
  };
  void (^answer)(NSDictionary *) = ^(NSDictionary *value) {
    NSString *json = Json(value);
    dispatch_async(dispatch_get_main_queue(), ^{
      done(context, json.UTF8String);
    });
  };
  void (^changed)(NSString *) = ^(NSString *error) {
    answer(error ? @{@"error" : error} : @{});
  };
  if ([name isEqualToString:@"state"]) {
    [NNCoreContentBlocker state:^(NSDictionary *state) { answer(state ?: @{@"error" : @"no state"}); }];
  } else if ([name isEqualToString:@"setEnabled"]) {
    [NNCoreContentBlocker setEnabled:boolean(@"enabled") completion:changed];
  } else if ([name isEqualToString:@"setList"]) {
    [NNCoreContentBlocker setList:string(@"id") enabled:boolean(@"enabled") completion:changed];
  } else if ([name isEqualToString:@"setAllowed"]) {
    [NNCoreContentBlocker setAllowed:boolean(@"allowed") onHost:string(@"host") completion:changed];
  } else if ([name isEqualToString:@"isAllowed"]) {
    [NNCoreContentBlocker isAllowedOnHost:string(@"host") completion:^(BOOL allowed) { answer(@{@"allowed" : @(allowed)}); }];
  } else if ([name isEqualToString:@"setPageAllowed"]) {
    [NNCoreContentBlocker setPageAllowed:boolean(@"allowed") onHost:string(@"host") remember:boolean(@"remember") completion:changed];
  } else if ([name isEqualToString:@"addList"]) {
    [NNCoreContentBlocker addListWithURL:string(@"url")
                                   title:string(@"title")
                              completion:^(NSString *listId, NSString *error) {
                                answer(error ? @{@"error" : error} : @{@"id" : listId ?: @""});
                              }];
  } else if ([name isEqualToString:@"removeList"]) {
    [NNCoreContentBlocker removeList:string(@"id") completion:changed];
  } else if ([name isEqualToString:@"userFilters"]) {
    answer(@{@"text" : NNCoreContentBlocker.userFilters ?: @""});
  } else if ([name isEqualToString:@"setUserFilters"]) {
    [NNCoreContentBlocker setUserFilters:string(@"text") completion:changed];
  } else {
    answer(@{@"error" : [@"no content blocker command " stringByAppendingString:name]});
  }
}

// Export Passwords (NNCoreServices exportPasswords): asks where to save, then for Touch ID; `done` gets
// {status, path?}.
extern "C" void bay_shell_export_passwords(const char *profile, void *context, void (*done)(void *, const char *)) {
  [NNCoreServices exportPasswords:Text(profile)
                             path:nil
                       completion:^(NSDictionary *result) {
                         NSString *json = Json(result);
                         dispatch_async(dispatch_get_main_queue(), ^{
                           done(context, json.UTF8String);
                         });
                       }];
}

extern "C" void bay_shell_page_prepare_transfer(const char *transfer_key) {
  // Whichever engine's view has the page parks it.
  [NNCoreWebView prepareTransfer:Text(transfer_key)];
  [BayWebKitPage prepareTransfer:Text(transfer_key)];
}

extern "C" void bay_shell_page_release_transfer(const char *transfer_key) {
  [NNCoreWebView releaseTransfer:Text(transfer_key)];
  [BayWebKitPage releaseTransfer:Text(transfer_key)];
}

extern "C" void bay_shell_release(void *object) {
  if (object) CFRelease(object);
}

// A trackpad tap, as the swipes and the pager give (NNSwipe performHaptic).
extern "C" void bay_shell_haptic(const char *pattern) { [NNSwipe performHaptic:Text(pattern)]; }
