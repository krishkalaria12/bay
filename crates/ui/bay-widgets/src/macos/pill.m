// A decoration of the page itself, below GPUI overlays. No additional view or mouse target.
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>

typedef struct {
  float r, g, b, a;
} BayPillColor;

@interface BayLoadingPill : CALayer
@end

@implementation BayLoadingPill
// The default autoresizing mask rounds the frame on every resize, shifting the center and
// stretching a 3.75-point pill as the sidebar slides. Only the position needs to change.
- (void)resizeWithOldSuperlayerSize:(CGSize)size {
  CALayer *page = self.superlayer;
  CGRect bounds = page.bounds;
  CGFloat inset = 1.5 * CGRectGetHeight(self.bounds);
  CGFloat y = page.geometryFlipped ? CGRectGetMinY(bounds) + inset : CGRectGetMaxY(bounds) - inset;
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  self.position = CGPointMake(CGRectGetMidX(bounds), y);
  [CATransaction commit];
}
@end

void *bay_loading_pill_new(void *page, BayPillColor color, const double *widths, size_t count, double height, double seconds) {
  NSView *view = (__bridge NSView *)page;
  CALayer *parent = view.layer;
  if (!parent) return NULL;

  NSMutableArray<NSNumber *> *values = [NSMutableArray arrayWithCapacity:count];
  for (size_t i = 0; i < count; i++) [values addObject:@(widths[i])];
  CAKeyframeAnimation *pulse = [CAKeyframeAnimation animationWithKeyPath:@"bounds.size.width"];
  pulse.values = values;
  pulse.duration = seconds;
  pulse.repeatCount = HUGE_VALF;

  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  CALayer *pill = [BayLoadingPill layer];
  pill.bounds = CGRectMake(0, 0, widths[0], height);
  pill.cornerRadius = height / 2;
  pill.backgroundColor = [NSColor colorWithSRGBRed:color.r green:color.g blue:color.b alpha:color.a].CGColor;
  // Keep the pill above the web content even if the renderer replaces its subviews.
  pill.zPosition = 1;
  [parent addSublayer:pill];
  [pill resizeWithOldSuperlayerSize:CGSizeZero];
  [pill addAnimation:pulse forKey:@"bay.loading"];
  [CATransaction commit];
  return (void *)CFBridgingRetain(pill);
}

void bay_loading_pill_remove(void *raw) {
  CALayer *pill = CFBridgingRelease(raw);
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  [pill removeAllAnimations];
  [pill removeFromSuperlayer];
  [CATransaction commit];
}
