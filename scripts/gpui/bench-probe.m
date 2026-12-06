// Scratch-instance probes shared by GPUI and React Native. No periodic timer runs while measuring idle.
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <mach/mach_time.h>
#include <fcntl.h>
#include <unistd.h>

@interface CATransaction (BayBenchCommit)
+ (void)addCommitHandler:(void (^)(void))block forPhase:(unsigned int)phase;
@end

static NSString *gData;
static dispatch_source_t gWatch;
static mach_timebase_info_data_t gTimebase;
static NSString *gLastToken;
static BOOL gBackground;
static BOOL gArmed;

static double Now(void) { return NSDate.date.timeIntervalSince1970 * 1000; }

static void Record(NSDictionary *value) {
  NSData *json = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  int fd = open([[gData stringByAppendingPathComponent:@"bench-native.jsonl"] fileSystemRepresentation], O_CREAT | O_WRONLY | O_APPEND, 0600);
  if (fd < 0 || !json) { if (fd >= 0) close(fd); return; }
  write(fd, json.bytes, json.length);
  write(fd, "\n", 1);
  close(fd);
}

static NSDictionary *Evidence(void) {
  NSMutableArray *windows = [NSMutableArray array];
  for (NSWindow *window in NSApp.windows) {
    NSRect frame = window.frame;
    BOOL onScreen = NO;
    for (NSScreen *screen in NSScreen.screens) {
      NSRect overlap = NSIntersectionRect(frame, screen.frame);
      if (overlap.size.width >= 300 && overlap.size.height >= 200) onScreen = YES;
    }
    [windows addObject:@{@"number":@(window.windowNumber), @"visible":@(window.visible), @"miniaturized":@(window.miniaturized),
      @"key":@(window.keyWindow), @"main":@(window.mainWindow), @"level":@(window.level), @"alpha":@(window.alphaValue),
      @"x":@(frame.origin.x), @"y":@(frame.origin.y), @"width":@(frame.size.width), @"height":@(frame.size.height),
      @"onScreen":@(onScreen), @"occlusionVisible":@((window.occlusionState & NSWindowOcclusionStateVisible) != 0)}];
  }
  return @{@"pid":@(getpid()), @"frontPid":@(NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier),
    @"active":@(NSRunningApplication.currentApplication.active), @"windows":windows, @"at":@(Now())};
}

__attribute__((constructor)) static void Install(void) {
  const char *data = getenv("BAY_DATA_DIR");
  if (!data || !getenv("BAY_BENCH")) return;
  const char *injected = getenv("DYLD_INSERT_LIBRARIES");
  BOOL offscreenInjected = injected && [[NSString stringWithUTF8String:injected] containsString:@"offscreen"];
  // Helpers start after this constructor; they must not inherit the primary app's injected probes.
  unsetenv("DYLD_INSERT_LIBRARIES");
  gData = [NSString stringWithUTF8String:data];
  const char *expected = getenv("BAY_BENCH_EXECUTABLE");
  NSString *name = expected ? [[NSString stringWithUTF8String:expected] lastPathComponent] : @"";
  if (![NSProcessInfo.processInfo.processName isEqualToString:name]) {
    Record(@{@"kind":@"unexpectedHelperInjection", @"pid":@(getpid())});
    return;
  }
  gBackground = getenv("BAY_BACKGROUND") != NULL;
  const char *switches = getenv("BAY_CHROMIUM_SWITCHES");
  Record(@{@"kind":@"installed", @"pid":@(getpid()), @"injectionCleared":getenv("DYLD_INSERT_LIBRARIES") == NULL ? @YES : @NO,
    @"backgroundEnvPresent":@(gBackground), @"renderHiddenEnvPresent":@(getenv("BAY_DEV_RENDER_HIDDEN") != NULL),
    @"offscreenInjected":@(offscreenInjected), @"chromiumSwitches":switches ? [NSString stringWithUTF8String:switches] : @""});
  mach_timebase_info(&gTimebase);
  [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidActivateApplicationNotification object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) {
    NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
    Record(@{@"kind":@"activation", @"frontPid":@(app.processIdentifier), @"at":@(Now())});
    if (gBackground && app.processIdentifier == getpid()) {
      Record(@{@"kind":@"safety", @"error":@"background benchmark became frontmost"});
      _exit(79);
    }
    if (!gBackground && gArmed && app.processIdentifier != getpid())
      Record(@{@"kind":@"invalid", @"error":@"measured app lost foreground", @"frontPid":@(app.processIdentifier), @"at":@(Now())});
  }];
  [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *note) {
    if (!gBackground && gArmed) Record(@{@"kind":@"invalid", @"error":@"measured app resigned active", @"at":@(Now())});
  }];
  [NSNotificationCenter.defaultCenter addObserverForName:@"RCTContentDidAppearNotification" object:nil queue:nil usingBlock:^(NSNotification *note) {
    [CATransaction addCommitHandler:^{ Record(@{@"kind":@"firstCommitted", @"at":@(Now()), @"evidence":Evidence()}); } forPhase:2];
  }];
  NSString *requests = [gData stringByAppendingPathComponent:@"bench-requests"];
  [NSFileManager.defaultManager createDirectoryAtPath:requests withIntermediateDirectories:YES attributes:nil error:nil];
  NSString *request = [requests stringByAppendingPathComponent:@"request.json"];
  [@"{}" writeToFile:request atomically:NO encoding:NSUTF8StringEncoding error:nil];
  int fd = open(requests.fileSystemRepresentation, O_EVTONLY);
  if (fd < 0) return;
  gWatch = dispatch_source_create(DISPATCH_SOURCE_TYPE_VNODE, fd, DISPATCH_VNODE_WRITE, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0));
  dispatch_source_set_event_handler(gWatch, ^{
    NSData *body = [NSData dataWithContentsOfFile:request];
    NSDictionary *value = body ? [NSJSONSerialization JSONObjectWithData:body options:0 error:nil] : nil;
    NSString *token = value[@"token"];
    if (![token isKindOfClass:NSString.class] || [token isEqualToString:gLastToken]) return;
    gLastToken = token;
    uint64_t start = mach_absolute_time();
    dispatch_async(dispatch_get_main_queue(), ^{
      if ([value[@"activate"] boolValue] && !gBackground) {
        [NSApp activateIgnoringOtherApps:YES];
        for (NSWindow *window in NSApp.windows) {
          if (window.level == NSNormalWindowLevel && !window.miniaturized && window.frame.size.width >= 300) {
            [window makeKeyAndOrderFront:nil];
            break;
          }
        }
      }
      if ([value[@"arm"] boolValue]) gArmed = YES;
      if ([value[@"disarm"] boolValue]) gArmed = NO;
      double ms = (double)(mach_absolute_time() - start) * gTimebase.numer / gTimebase.denom / 1e6;
      BOOL evidence = value[@"evidence"] != nil || value[@"activate"] != nil || value[@"arm"] != nil;
      if (evidence) Record(@{@"kind":@"evidence", @"token":token, @"state":Evidence()});
      else Record(@{@"kind":@"ping", @"token":token, @"queueMs":@(ms)});
    });
  });
  dispatch_source_set_cancel_handler(gWatch, ^{ close(fd); });
  dispatch_resume(gWatch);
}
