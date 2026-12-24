// Loaded only in the offscreen GPUI fixture. The app's dev actions simulate macOS Space notifications,
// while the page and its PiP window use the real Chromium implementation.
#import "../macos/NNChromeWindow.h"
#import "../macos/NNCoreWebView.h"

@interface NNCoreWebView (FullscreenTest)
- (void)evaluateWithGesture:(NSString *)code completion:(void (^)(NSString *))completion;
@end

static NNCoreWebView *Player(NSView *root) {
  if ([root isKindOfClass:NSClassFromString(@"NNCoreWebView")] && ((NNCoreWebView *)root).visible) return (NNCoreWebView *)root;
  for (NSView *child in root.subviews) {
    NNCoreWebView *page = Player(child);
    if (page) return page;
  }
  return nil;
}

static void Step(NSString *folder) {
  NSString *path = [folder stringByAppendingPathComponent:@"action"];
  NSString *action = [NSString stringWithContentsOfFile:path encoding:NSUTF8StringEncoding error:nil];
  if (!action) return;
  static __weak NSWindow *window;
  if (!window) window = NSApp.keyWindow;
  NNCoreWebView *page = Player(window.contentView);
  if (!page || NSWidth(page.bounds) < 100) return;
  [NSFileManager.defaultManager removeItemAtPath:path error:nil];
  Class host = NSClassFromString(@"NNChromeWindowHost");
  NSString *reply = @"ok";
  if ([action isEqual:@"play"]) {
    [host devAction:@"fakeActiveClicks" window:window];
    // GPUI authorizes page focus for the duration of the window's mouse-down.
    NSPoint at = [page convertPoint:NSMakePoint(NSMidX(page.bounds), NSMidY(page.bounds)) toView:nil];
    for (NSNumber *type in @[ @(NSEventTypeLeftMouseDown), @(NSEventTypeLeftMouseUp) ])
      [window sendEvent:[NSEvent mouseEventWithType:type.integerValue location:at modifierFlags:0
                                         timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:window.windowNumber
                                           context:nil eventNumber:0 clickCount:1 pressure:1]];
    [page evaluateWithGesture:@"movie.play(); movie.requestFullscreen(); post('result', '0')" completion:^(NSString *json) {}];
  } else if ([action isEqual:@"leave"]) {
    // Scratch profiles normally disable automatic PiP.
    page.autoPictureInPicture = YES;
    [host devAction:@"fakeAppActive:0" window:window];
    [host devAction:@"fakeOcclusion:occluded" window:window];
  } else if ([action isEqual:@"return"]) {
    // A document PiP can be key in the background fixture. Return focus to the browser.
    [window makeKeyWindow];
    [host devAction:@"fakeAppActive:1" window:window];
  } else if ([action isEqual:@"state"]) {
    reply = [host devAction:@"fullScreen" window:window];
  } else if ([action isEqual:@"window"]) {
    reply = @(window.windowNumber).stringValue;
  } else if ([action isEqual:@"frame"]) {
    // The video is green, the inline page magenta. The still must be above the entire window.
    reply = @"missing";
    for (NSView *v = page.superview; v; v = v.superview) {
      NSImageView *cover = (NSImageView *)v.subviews.lastObject;
      if (![cover isKindOfClass:NSImageView.class] || !cover.image || !NSEqualRects(v.bounds, cover.frame)) continue;
      NSBitmapImageRep *frame = [NSBitmapImageRep imageRepWithData:cover.image.TIFFRepresentation];
      NSColor *color = [frame colorAtX:frame.pixelsWide / 2 y:frame.pixelsHigh / 2];
      reply = color.description;
      if (color.greenComponent > MAX(color.redComponent, color.blueComponent) + 0.3) reply = @"video";
    }
  } else {
    reply = [host devAction:action window:window];
  }
  [reply writeToFile:[folder stringByAppendingPathComponent:@"answer"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
}

__attribute__((constructor)) static void Install(void) {
  if (!getenv("BAY_BACKGROUND") || !getenv("BAY_DATA_DIR")) return;
  NSString *folder = @(getenv("BAY_DATA_DIR"));
  dispatch_async(dispatch_get_main_queue(), ^{
    [NSTimer scheduledTimerWithTimeInterval:0.025 repeats:YES block:^(NSTimer *timer) { Step(folder); }];
  });
}
