// What an app's largest window shows, frame by frame: window-edges <pid> <y>
// Prints "ready", then one line per frame the window server draws: ms, a hash of the whole picture, where the last
// magenta page starts on the row at `y` (a fraction from the top; -1 without one) and the pixels just left of it, in
// hex. Runs until its input closes. The terminal needs macOS's Screen Recording permission.
#import <AppKit/AppKit.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

enum { kBeside = 8, kPageRun = 40 };
static double row_at;

@interface Edges : NSObject <SCStreamOutput>
@end

static BOOL IsPage(const uint8_t *p) { return p[2] > 225 && p[1] < 70 && p[0] > 225; }

static long LastPageStart(const uint8_t *row, long width) {
  long run = 0, start = -1;
  for (long x = 0; x < width; x++) {
    run = IsPage(row + x * 4) ? run + 1 : 0;
    if (run == kPageRun) start = x - kPageRun + 1;
  }
  return start;
}

@implementation Edges
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
  CVPixelBufferRef pixels = CMSampleBufferGetImageBuffer(sample);
  if (!pixels) return; // Nothing new to show.
  if (CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) return;
  const uint8_t *base = CVPixelBufferGetBaseAddress(pixels);
  const long width = CVPixelBufferGetWidth(pixels), height = CVPixelBufferGetHeight(pixels), stride = CVPixelBufferGetBytesPerRow(pixels);
  uint64_t hash = 5381;
  for (long y = 0; y < height; y += 6)
    for (long x = 0; x < width; x += 6) {
      const uint8_t *p = base + y * stride + x * 4;
      hash = hash * 33 + (p[0] | p[1] << 8 | p[2] << 16);
    }
  const uint8_t *row = base + (long)(row_at * height) * stride;
  const long page = LastPageStart(row, width);
  printf("%.2f %llx %ld ", CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample)) * 1000, hash, page);
  for (long x = MAX(0, page - kBeside); x < page; x++) printf("%02x%02x%02x", row[x * 4 + 2], row[x * 4 + 1], row[x * 4]);
  puts("");
  CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
}
@end

static void Fail(NSString *why) {
  fprintf(stderr, "window-edges: %s\n", why.UTF8String);
  exit(1);
}

int main(int argc, char **argv) {
  @autoreleasepool {
    row_at = argc == 3 ? atof(argv[2]) : -1;
    if (!(row_at >= 0 && row_at < 1)) Fail(@"usage: window-edges <pid> <y> (0 <= y < 1)");
    const pid_t pid = atoi(argv[1]);
    [NSApplication sharedApplication];
    setlinebuf(stdout);
    static SCStream *stream;
    static Edges *edges;
    edges = [Edges new];
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:NO
                                                 completionHandler:^(SCShareableContent *content, NSError *error) {
      SCWindow *window;
      for (SCWindow *w in content.windows)
        if (w.owningApplication.processID == pid && (!window || w.frame.size.width * w.frame.size.height > window.frame.size.width * window.frame.size.height))
          window = w;
      if (!window) Fail(error.localizedDescription ?: @"the app has no window");
      SCStreamConfiguration *config = [SCStreamConfiguration new];
      config.width = (size_t)window.frame.size.width * 2;
      config.height = (size_t)window.frame.size.height * 2;
      config.pixelFormat = kCVPixelFormatType_32BGRA;
      config.minimumFrameInterval = CMTimeMake(1, 240);
      config.showsCursor = NO;
      stream = [[SCStream alloc] initWithFilter:[[SCContentFilter alloc] initWithDesktopIndependentWindow:window]
                                  configuration:config delegate:nil];
      NSError *failed;
      if (![stream addStreamOutput:edges type:SCStreamOutputTypeScreen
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
