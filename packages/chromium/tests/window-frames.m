// What a window shows, frame by frame, whether or not it is on screen: window-frames <window id> <x>,<y>…
// Prints "ready", then one line per frame the window server draws: ms r,g,b… for the points (fractions of the window
// from its top left). Runs until its input closes. The terminal needs macOS's Screen Recording permission.
#import <AppKit/AppKit.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

@interface Frames : NSObject <SCStreamOutput>
@property(copy) NSArray<NSValue *> *points;
@end

@implementation Frames
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
  CVPixelBufferRef pixels = CMSampleBufferGetImageBuffer(sample);
  if (!pixels) return; // Nothing new to show.
  if (CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) return;
  const uint8_t *base = CVPixelBufferGetBaseAddress(pixels);
  const size_t width = CVPixelBufferGetWidth(pixels), height = CVPixelBufferGetHeight(pixels), row = CVPixelBufferGetBytesPerRow(pixels);
  NSMutableString *line = [NSMutableString stringWithFormat:@"%.0f", CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample)) * 1000];
  for (NSValue *point in self.points) {
    NSPoint at = point.pointValue;
    size_t x = (size_t)(at.x * width), y = (size_t)(at.y * height);
    if (!base || x >= width || y >= height) {
      CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
      return;
    }
    const uint8_t *p = base + y * row + x * 4;
    [line appendFormat:@" %d,%d,%d", p[2], p[1], p[0]];
  }
  CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
  puts(line.UTF8String);
}
@end

static void Fail(NSString *why) {
  fprintf(stderr, "window-frames: %s\n", why.UTF8String);
  exit(1);
}

int main(int argc, char **argv) {
  @autoreleasepool {
    NSString *usage = @"usage: window-frames <window id> <x>,<y>… (0 <= x,y < 1)";
    if (argc < 3) Fail(usage);
    NSMutableArray<NSValue *> *points = [NSMutableArray array];
    for (int i = 2; i < argc; i++) {
      double x, y;
      char trailing;
      if (sscanf(argv[i], "%lf,%lf%c", &x, &y, &trailing) != 2 || !(x >= 0 && x < 1 && y >= 0 && y < 1))
        Fail(usage);
      [points addObject:[NSValue valueWithPoint:NSMakePoint(x, y)]];
    }
    [NSApplication sharedApplication];
    setlinebuf(stdout);
    const CGWindowID wanted = (CGWindowID)atoi(argv[1]);
    static SCStream *stream;
    static Frames *frames;
    frames = [Frames new];
    frames.points = points;
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:NO
                                                 completionHandler:^(SCShareableContent *content, NSError *error) {
      SCWindow *window;
      for (SCWindow *w in content.windows)
        if (w.windowID == wanted) window = w;
      if (!window) Fail(error.localizedDescription ?: @"no such window");
      SCStreamConfiguration *config = [SCStreamConfiguration new];
      config.width = (size_t)window.frame.size.width / 2;
      config.height = (size_t)window.frame.size.height / 2;
      config.pixelFormat = kCVPixelFormatType_32BGRA;
      config.minimumFrameInterval = CMTimeMake(1, 120);
      config.showsCursor = NO;
      stream = [[SCStream alloc] initWithFilter:[[SCContentFilter alloc] initWithDesktopIndependentWindow:window]
                                  configuration:config delegate:nil];
      NSError *failed;
      if (![stream addStreamOutput:frames type:SCStreamOutputTypeScreen
                sampleHandlerQueue:dispatch_queue_create("frames", DISPATCH_QUEUE_SERIAL) error:&failed]) Fail(failed.localizedDescription);
      [stream startCaptureWithCompletionHandler:^(NSError *e) {
        if (e) Fail(e.localizedDescription);
        puts("ready");
      }];
    }];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{
      while (getchar() != EOF) {}
      exit(0);
    });
    [NSApp run];
  }
}
