#import <AppKit/AppKit.h>
#import "NNCoreWebView.h"
#include <cmath>

static double Number(id value) {
  double number = [value respondsToSelector:@selector(doubleValue)] ? [value doubleValue] : 0;
  return std::isfinite(number) ? number : 0;
}

// A standalone live clip keeps the original page viewport while its container scales and crops it on the canvas.
@interface BayEaselLiveClip : NSView <NNCoreWebViewDelegate>
@property(nonatomic, strong) NNCoreWebView *page;
@property(nonatomic) NSRect clip;
@property(nonatomic) double scrollY;
@end

@implementation BayEaselLiveClip
- (BOOL)isFlipped { return YES; }
- (void)setFrameSize:(NSSize)size {
  [super setFrameSize:size];
  [self applyCrop];
}
- (void)applyCrop {
  if (_clip.size.width <= 0 || _clip.size.height <= 0) return;
  NSRect crop = _clip;
  crop.origin.y = MAX(0, crop.origin.y - _scrollY);
  self.bounds = crop;
}
- (void)webView:(NNCoreWebView *)view event:(NSString *)name payload:(NSDictionary<NSString *, id> *)payload {
  if ([name isEqualToString:@"ready"] || ([name isEqualToString:@"navigation"] && ![payload[@"isLoading"] boolValue])) {
    NSString *code = [NSString stringWithFormat:@"window.scrollTo(0,%g); post('result', JSON.stringify(window.scrollY));", _clip.origin.y];
    __weak BayEaselLiveClip *weak = self;
    [view evaluate:code completion:^(NSString *answer) {
      BayEaselLiveClip *self = weak;
      if (!self) return;
      double y = answer.doubleValue;
      self.scrollY = y;
      [self applyCrop];
    }];
  }
}
- (void)viewDidHide { [super viewDidHide]; _page.visible = NO; }
- (void)viewDidUnhide { [super viewDidUnhide]; _page.visible = YES; }
- (void)dealloc { [_page closeBrowser]; }
@end

extern "C" void *bay_easel_live_new(const char *json) {
  NSData *data = json ? [@(json) dataUsingEncoding:NSUTF8StringEncoding] : nil;
  NSDictionary *spec = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  NSArray *clip = spec[@"clip"];
  NSString *url = spec[@"url"];
  if (![clip isKindOfClass:NSArray.class] || clip.count != 4 || ![url isKindOfClass:NSString.class]) return nullptr;
  BayEaselLiveClip *view = [[BayEaselLiveClip alloc] initWithFrame:NSZeroRect];
  view.wantsLayer = YES;
  view.layer.masksToBounds = YES;
  view.clip = NSMakeRect(MAX(0, Number(clip[0])), MAX(0, Number(clip[1])), Number(clip[2]), Number(clip[3]));
  if (view.clip.size.width <= 0 || view.clip.size.height <= 0) return nullptr;
  double width = MAX(Number(spec[@"viewportWidth"]), NSMaxX(view.clip));
  double height = MAX(Number(spec[@"viewportHeight"]), view.clip.size.height);
  if (width > 32768 || height > 32768 || NSMaxY(view.clip) > 10000000) return nullptr;
  NNCoreWebView *page = [[NNCoreWebView alloc] initWithFrame:NSMakeRect(0, 0, width, height)];
  page.delegate = view;
  page.profile = [spec[@"profile"] isKindOfClass:NSString.class] ? spec[@"profile"] : @"";
  page.initialURL = url;
  page.standalone = YES;
  page.visible = YES;
  page.autoPictureInPicture = NO;
  if (NSProcessInfo.processInfo.environment[@"BAY_BACKGROUND"]) [page setMuted:YES];
  view.page = page;
  [view addSubview:page];
  return (__bridge_retained void *)view;
}

extern "C" void bay_easel_live_release(void *view) {
  if (view) CFBridgingRelease(view);
}
