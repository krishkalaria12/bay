#import "NNSwipe.h"

#import <dlfcn.h>
#import <objc/message.h>
#import <objc/runtime.h>

namespace {

// Dia threshold: 4pt start, 1.5× horizontal, 2× vertical cancel.
constexpr CGFloat kStartDistance = 4;
constexpr CGFloat kStartDominance = 1.5;
constexpr CGFloat kCancelDominance = 2;

// Chromium 154 event layout: keep the ack decoder offsets in sync.
constexpr size_t kInputEventTypeOffset = 40;
constexpr int kGestureScrollBegin = 11;
constexpr int kGestureScrollUpdate = 13;
constexpr size_t kOverscrollBehaviorOffset = 32;
constexpr int kOverscrollBehaviorAuto = 1;

enum class RendererScroll { Idle, AwaitingBegin, AwaitingFirstUpdate, FirstUpdateUnconsumed, FirstUpdateConsumed };
enum class State { Idle, Pending, Tracking, Ignored };

}

@interface NNRendererScrollObserver : NSObject
- (instancetype)initWithOriginal:(nullable NSObject *)original;
@property (nonatomic) RendererScroll scroll;
@property (nonatomic) BOOL overscrolled;
@property (nonatomic) BOOL overscrollAllowed;
@end

@implementation NNRendererScrollObserver {
  NSObject *_original;
}

- (instancetype)initWithOriginal:(NSObject *)original {
  if ((self = [super init])) _original = original;
  return self;
}

- (BOOL)respondsToSelector:(SEL)selector {
  return [super respondsToSelector:selector] || [_original respondsToSelector:selector];
}

- (id)forwardingTargetForSelector:(SEL)selector {
  return [_original respondsToSelector:selector] ? _original : [super forwardingTargetForSelector:selector];
}

- (void)reset {
  _scroll = RendererScroll::AwaitingBegin;
  _overscrolled = NO;
  _overscrollAllowed = NO;
}

- (void)rendererHandledGestureScrollEvent:(const void *)event consumed:(BOOL)consumed {
  if ([_original respondsToSelector:_cmd])
    ((void (*)(id, SEL, const void *, BOOL))objc_msgSend)(_original, _cmd, event, consumed);
  int type = *reinterpret_cast<const int32_t *>(static_cast<const char *>(event) + kInputEventTypeOffset);
  if (type == kGestureScrollBegin) {
    if (_scroll == RendererScroll::AwaitingBegin) _scroll = RendererScroll::AwaitingFirstUpdate;
  } else if (type == kGestureScrollUpdate) {
    if (_scroll == RendererScroll::AwaitingFirstUpdate)
      _scroll = consumed ? RendererScroll::FirstUpdateConsumed : RendererScroll::FirstUpdateUnconsumed;
  }
}

- (void)rendererHandledOverscrollEvent:(const void *)params {
  if ([_original respondsToSelector:_cmd]) ((void (*)(id, SEL, const void *))objc_msgSend)(_original, _cmd, params);
  const char *p = static_cast<const char *>(params);
  int behaviorX = *reinterpret_cast<const int32_t *>(p + kOverscrollBehaviorOffset);
  _overscrolled = YES;
  _overscrollAllowed = behaviorX == kOverscrollBehaviorAuto;
}

// Suppress Chrome history-swiper scrolls or a gesture navigates twice.
- (BOOL)handleEvent:(NSEvent *)event {
  if (event.type == NSEventTypeScrollWheel || ![_original respondsToSelector:_cmd]) return NO;
  return ((BOOL (*)(id, SEL, NSEvent *))objc_msgSend)(_original, _cmd, event);
}

// Chromium may call required responder methods without a selector check.
- (void)touchesBeganWithEvent:(NSEvent *)event {
  if ([_original respondsToSelector:_cmd]) [(id)_original touchesBeganWithEvent:event];
}
- (void)touchesMovedWithEvent:(NSEvent *)event {
  if ([_original respondsToSelector:_cmd]) [(id)_original touchesMovedWithEvent:event];
}
- (void)touchesCancelledWithEvent:(NSEvent *)event {
  if ([_original respondsToSelector:_cmd]) [(id)_original touchesCancelledWithEvent:event];
}
- (void)touchesEndedWithEvent:(NSEvent *)event {
  if ([_original respondsToSelector:_cmd]) [(id)_original touchesEndedWithEvent:event];
}

@end

namespace {

NSHashTable<NSView<NNSwipeTarget> *> *Targets() {
  static NSHashTable *targets = [NSHashTable weakObjectsHashTable];
  return targets;
}

struct Gesture {
  State state = State::Idle;
  __weak NSView<NNSwipeTarget> *target;
  __weak NNRendererScrollObserver *renderer;
  __weak NSView *hit;
  BOOL rendererHit = NO;
  CGFloat dx = 0, dy = 0;
  int direction = 0;
  BOOL available = NO;
  NSTimeInterval times[6] = {};
  CGFloat deltas[6] = {};
  int samples = 0;
};
Gesture gGesture;
id gMonitor;

// The momentum of a swipe tracked over native views is the swipe's own. Passed on, it reaches the scroll view under
// the pointer, whose responsive scrolling then eats every later scroll event on AppKit's event thread until the
// pointer moves (NSScrollingBehaviorConcurrentVBL).
struct OwnedMomentum {
  __weak NSWindow *window;
  NSTimeInterval endedAt = 0;
  BOOL armed = NO, flowing = NO;
};
OwnedMomentum gMomentum;
// macOS starts momentum within a few ms of the lift (13 ms at most in the owner's recorded swipes).
constexpr NSTimeInterval kMomentumStartWait = 0.1;

BOOL IsRenderWidgetView(NSView *view) {
  static Class cls = NSClassFromString(@"RenderWidgetHostViewCocoa");
  return cls && [view isKindOfClass:cls];
}

NNRendererScrollObserver *ObserverFor(NSView *hit) {
  static Ivar ivar = class_getInstanceVariable(NSClassFromString(@"RenderWidgetHostViewCocoa"), "_responderDelegate");
  for (NSView *v = hit; v; v = v.superview) {
    if (!IsRenderWidgetView(v)) continue;
    static const void *kKey = &kKey;
    NNRendererScrollObserver *observer = objc_getAssociatedObject(v, kKey);
    if (!observer) {
      // Without the delegate ivar, leave Chrome's delegate untouched.
      if (!ivar) return nil;
      NSObject *original = object_getIvar(v, ivar);
      observer = [[NNRendererScrollObserver alloc] initWithOriginal:original];
      objc_setAssociatedObject(v, kKey, observer, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
      object_setIvar(v, ivar, observer);
    }
    return observer;
  }
  return nil;
}

BOOL InRenderer(NSView *hit) {
  for (NSView *v = hit; v; v = v.superview)
    if (IsRenderWidgetView(v)) return YES;
  return NO;
}

NSView *HitView(NSWindow *window, NSPoint locationInWindow) {
  NSView *frame = window.contentView.superview ?: window.contentView;
  return [frame hitTest:locationInWindow];
}

NSView<NNSwipeTarget> *TargetAt(NSWindow *window, NSPoint locationInWindow, NSView *hit) {
  if (!hit) return nil;
  NSView<NNSwipeTarget> *best = nil;
  for (NSView<NNSwipeTarget> *target in Targets()) {
    NSView *container = target.superview;
    if (target.window != window || !container || target.isHiddenOrHasHiddenAncestor) continue;
    if (![hit isDescendantOf:container]) continue;
    if (!NSPointInRect([target convertPoint:locationInWindow fromView:nil], target.bounds)) continue;
    if (!best || [container isDescendantOf:best.superview]) best = target;
  }
  return best;
}

BOOL NativeContentScrolls(NSView *hit, NSView *container, int direction) {
  for (NSView *v = hit; v && v != container; v = v.superview) {
    if (![v isKindOfClass:NSScrollView.class]) continue;
    NSScrollView *scroll = (NSScrollView *)v;
    NSRect visible = scroll.contentView.bounds;
    CGFloat width = NSWidth(scroll.documentView.frame);
    if (width <= NSWidth(visible) + 0.5) continue;
    if (direction > 0 ? NSMinX(visible) > 0.5 : NSMaxX(visible) < width - 0.5) return YES;
  }
  return NO;
}

void Emit(NSString *phase, CGFloat velocity) {
  NSView<NNSwipeTarget> *target = gGesture.target;
  if (!target) return;
  [target swipeEvent:@{
    @"phase" : phase,
    @"direction" : gGesture.direction > 0 ? @"back" : @"forward",
    @"distance" : @(gGesture.dx * gGesture.direction),
    @"dy" : @(gGesture.dy),
    @"velocity" : @(velocity * gGesture.direction),
    @"available" : @(gGesture.available),
    @"width" : @(NSWidth(target.bounds)),
  }];
}

void Sample(NSEvent *event) {
  int i = gGesture.samples++ % 6;
  gGesture.times[i] = event.timestamp;
  gGesture.deltas[i] = event.scrollingDeltaX;
}

CGFloat ReleaseVelocity(NSTimeInterval now) {
  int n = MIN(gGesture.samples, 6);
  CGFloat sum = 0;
  NSTimeInterval oldest = now;
  for (int k = 0; k < n; k++) {
    if (now - gGesture.times[k] > 0.1) continue;
    sum += gGesture.deltas[k];
    oldest = MIN(oldest, gGesture.times[k]);
  }
  return now - oldest > 0.004 ? sum / (now - oldest) : 0;
}

void Begin(NSWindow *window, NSPoint location, BOOL ignoreSystemPreference) {
  gGesture = Gesture();
  NSView *hit = HitView(window, location);
  NSView<NNSwipeTarget> *target = TargetAt(window, location, hit);
  if (!target || (!NSEvent.isSwipeTrackingFromScrollEventsEnabled && !ignoreSystemPreference)) {
    gGesture.state = State::Ignored;
    return;
  }
  gGesture.state = State::Pending;
  gGesture.target = target;
  gGesture.hit = hit;
  NNRendererScrollObserver *renderer = ObserverFor(hit);
  [renderer reset];
  gGesture.renderer = renderer;
  gGesture.rendererHit = InRenderer(hit);
}

BOOL Reject() {
  gGesture.state = State::Ignored;
  return NO;
}

BOOL ShouldTrack() {
  CGFloat dx = gGesture.dx, dy = gGesture.dy;
  NSView<NNSwipeTarget> *target = gGesture.target;
  if (fabs(dy) >= kStartDistance && kCancelDominance * fabs(dx) < fabs(dy)) return Reject();
  if (fabs(dx) < kStartDistance || kStartDominance * fabs(dx) < fabs(dy)) return NO;
  int direction = dx > 0 ? 1 : -1;

  NNRendererScrollObserver *renderer = gGesture.renderer;
  if (renderer) {
    switch (renderer.scroll) {
      case RendererScroll::FirstUpdateConsumed:
        return Reject();
      case RendererScroll::FirstUpdateUnconsumed:
        break;
      default:
        return NO;
    }
    if (!renderer.overscrolled) return NO;
    if (!renderer.overscrollAllowed) return Reject();
  } else if (NativeContentScrolls(gGesture.hit, target.superview, direction)) {
    return Reject();
  }

  BOOL available = direction > 0 ? target.canSwipeBack : target.canSwipeForward;
  if (!available && !target.tracksUnavailableDirections) return Reject();
  gGesture.direction = direction;
  gGesture.available = available;
  return YES;
}

// Only the momentum that starts right after the owned swipe's lift, in its window, until that momentum ends.
BOOL SwallowOwnedMomentum(NSEvent *event, NSWindow *window) {
  if (!gMomentum.armed) return NO;
  const NSEventPhase momentum = event.momentumPhase;
  if (!gMomentum.flowing) {
    gMomentum.flowing = window == gMomentum.window && (momentum & NSEventPhaseBegan) &&
                        event.timestamp - gMomentum.endedAt <= kMomentumStartWait;
    if (!gMomentum.flowing) {
      gMomentum = OwnedMomentum();
      return NO;
    }
  } else if (window != gMomentum.window) {
    return NO;
  }
  if (momentum & (NSEventPhaseEnded | NSEventPhaseCancelled)) gMomentum = OwnedMomentum();
  return YES;
}

// Recognizes on the event's deltas, phases and timestamps at an already resolved window and point.
// Returns the event when it stays native scrolling, nil when the swipe consumed it.
NSEvent *HandleScroll(NSEvent *event, NSWindow *window, NSPoint location, BOOL ignoreSystemPreference) {
  NSEventPhase phase = event.phase;
  if ((phase == NSEventPhaseNone && event.momentumPhase == NSEventPhaseNone) || !event.hasPreciseScrollingDeltas)
    return event;

  // Leave begin/end events to Chromium or wheel-phase scrolling stalls.
  if (phase == NSEventPhaseNone) return SwallowOwnedMomentum(event, window) ? nil : event;
  // Fingers down end any momentum.
  gMomentum = OwnedMomentum();
  if (phase & NSEventPhaseMayBegin) return event;
  if (phase & NSEventPhaseBegan) Begin(window, location, ignoreSystemPreference);

  switch (gGesture.state) {
    case State::Idle:
    case State::Ignored:
      return event;
    case State::Pending:
    case State::Tracking:
      break;
  }
  if (!gGesture.target) {
    Reject();
    return event;
  }

  gGesture.dx += event.scrollingDeltaX;
  gGesture.dy += event.scrollingDeltaY;
  Sample(event);

  if (phase & (NSEventPhaseEnded | NSEventPhaseCancelled)) {
    if (gGesture.state != State::Tracking) {
      gGesture.state = State::Idle;
      return event;
    }
    Emit(phase & NSEventPhaseEnded ? @"ended" : @"cancelled", ReleaseVelocity(event.timestamp));
    gGesture.state = State::Idle;
    // A page's renderer saw this gesture begin and keeps its own momentum.
    if (!gGesture.rendererHit) gMomentum = {window, event.timestamp, YES, NO};
    return event;
  }

  if (gGesture.state == State::Pending) {
    if (!ShouldTrack()) return event;
    gGesture.state = State::Tracking;
    Emit(@"began", 0);
    return nil;
  }
  if (!gGesture.target.allowsVerticalMotion && kCancelDominance * fabs(gGesture.dx) < fabs(gGesture.dy)) {
    Emit(@"cancelled", 0);
    gGesture.state = State::Ignored;
    return event;
  }
  Emit(@"changed", ReleaseVelocity(event.timestamp));
  return nil;
}

BOOL HandleDiscreteSwipe(NSWindow *window, NSPoint location, CGFloat deltaX) {
  if (fabs(deltaX) < 0.5) return NO;
  NSView *hit = HitView(window, location);
  NSView<NNSwipeTarget> *target = TargetAt(window, location, hit);
  if (!target) return NO;
  BOOL back = deltaX > 0;
  if (!(back ? target.canSwipeBack : target.canSwipeForward)) return NO;
  [target swipeEvent:@{
    @"phase" : @"swipe",
    @"direction" : back ? @"back" : @"forward",
    @"distance" : @0,
    @"dy" : @0,
    @"velocity" : @0,
    @"available" : @YES,
    @"width" : @(NSWidth(target.bounds)),
  }];
  return YES;
}

void InstallMonitor() {
  if (gMonitor) return;
  gMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskScrollWheel | NSEventMaskSwipe
                                                   handler:^NSEvent *(NSEvent *event) {
                                                     return event.type == NSEventTypeSwipe
                                                                ? (HandleDiscreteSwipe(event.window, event.locationInWindow, event.deltaX) ? nil : event)
                                                                : HandleScroll(event, event.window, event.locationInWindow, NO);
                                                   }];
}

// MARK: DEV simulation

NSPoint LocalPoint(NSWindow *window, NSPoint point) {
  NSView *content = window.contentView;
  return content.isFlipped ? point : NSMakePoint(point.x, NSHeight(content.bounds) - point.y);
}

CGScrollPhase ScrollPhaseOf(NSString *phase) {
  if ([phase isEqualToString:@"began"]) return kCGScrollPhaseBegan;
  if ([phase isEqualToString:@"changed"]) return kCGScrollPhaseChanged;
  if ([phase isEqualToString:@"ended"]) return kCGScrollPhaseEnded;
  if ([phase isEqualToString:@"cancelled"]) return kCGScrollPhaseCancelled;
  if ([phase isEqualToString:@"mayBegin"]) return kCGScrollPhaseMayBegin;
  return (CGScrollPhase)0;
}

NSEvent *SyntheticScroll(NSWindow *window, NSPoint point, NSDictionary *step, uint64_t startNs) {
  NSString *phase = step[@"phase"];
  double dx = [step[@"dx"] doubleValue], dy = [step[@"dy"] doubleValue];
  BOOL wheel = [phase isEqualToString:@"wheel"];
  CGEventRef cg = CGEventCreateScrollWheelEvent2(NULL, wheel ? kCGScrollEventUnitLine : kCGScrollEventUnitPixel, 2, (int32_t)lround(dy), (int32_t)lround(dx), 0);
  if (!cg) return nil;
  CGEventSetIntegerValueField(cg, kCGScrollWheelEventIsContinuous, wheel ? 0 : 1);
  if ([step[@"shift"] boolValue]) CGEventSetFlags(cg, kCGEventFlagMaskShift);
  CGEventSetTimestamp(cg, step[@"timestampMs"] ? startNs + (uint64_t)llround([step[@"timestampMs"] doubleValue] * 1e6)
                                               : clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
  if (step[@"dyLine"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventDeltaAxis1, [step[@"dyLine"] longLongValue]);
  if (step[@"dxLine"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventDeltaAxis2, [step[@"dxLine"] longLongValue]);
  if (!wheel) {
    CGEventSetDoubleValueField(cg, kCGScrollWheelEventFixedPtDeltaAxis1, step[@"dyFixed"] ? [step[@"dyFixed"] doubleValue] : dy);
    CGEventSetDoubleValueField(cg, kCGScrollWheelEventFixedPtDeltaAxis2, step[@"dxFixed"] ? [step[@"dxFixed"] doubleValue] : dx);
  }
  if (step[@"dyPoint"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventPointDeltaAxis1, [step[@"dyPoint"] longLongValue]);
  if (step[@"dxPoint"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventPointDeltaAxis2, [step[@"dxPoint"] longLongValue]);
  if ([phase hasPrefix:@"momentum"]) {
    CGMomentumScrollPhase momentum = [phase isEqualToString:@"momentumBegan"] ? kCGMomentumScrollPhaseBegin
                                     : [phase isEqualToString:@"momentumEnded"] ? kCGMomentumScrollPhaseEnd
                                                                                : kCGMomentumScrollPhaseContinue;
    CGEventSetIntegerValueField(cg, kCGScrollWheelEventMomentumPhase, momentum);
  } else if (!wheel) {
    CGEventSetIntegerValueField(cg, kCGScrollWheelEventScrollPhase, ScrollPhaseOf(phase));
  }
  if (step[@"rawPhase"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventScrollPhase, [step[@"rawPhase"] longLongValue]);
  if (step[@"rawMomentumPhase"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventMomentumPhase, [step[@"rawMomentumPhase"] longLongValue]);
  NSPoint local = LocalPoint(window, point);
  NSPoint screen = [window convertPointToScreen:[window.contentView convertPoint:local toView:nil]];
  CGFloat mainHeight = NSHeight(NSScreen.screens.firstObject.frame);
  CGEventSetLocation(cg, CGPointMake(screen.x, mainHeight - screen.y));
  CGEventSetIntegerValueField(cg, (CGEventField)51, window.windowNumber);
  static auto setWindowLocation = (void (*)(CGEventRef, CGPoint))dlsym(RTLD_DEFAULT, "CGEventSetWindowLocation");
  NSPoint inWindow = [window.contentView convertPoint:local toView:nil];
  if (setWindowLocation) setWindowLocation(cg, CGPointMake(inWindow.x, NSHeight(window.frame) - inWindow.y));
  NSEvent *event = [NSEvent eventWithCGEvent:cg];
  CFRelease(cg);
  return event;
}

}

@implementation NNSwipe

+ (void)performHaptic:(NSString *)pattern {
  NSHapticFeedbackPattern p = [pattern isEqualToString:@"levelChange"] ? NSHapticFeedbackPatternLevelChange
                              : [pattern isEqualToString:@"alignment"]  ? NSHapticFeedbackPatternAlignment
                                                                         : NSHapticFeedbackPatternGeneric;
  NSHapticFeedbackPerformanceTime time = p == NSHapticFeedbackPatternLevelChange ? NSHapticFeedbackPerformanceTimeDefault
                                                                                  : NSHapticFeedbackPerformanceTimeNow;
  [NSHapticFeedbackManager.defaultPerformer performFeedbackPattern:p performanceTime:time];
}

+ (void)addTarget:(NSView<NNSwipeTarget> *)target {
  [Targets() addObject:target];
  InstallMonitor();
}

+ (void)removeTarget:(NSView<NNSwipeTarget> *)target {
  [Targets() removeObject:target];
}

+ (void)simulateInWindow:(NSWindow *)window
                   point:(NSPoint)point
                   steps:(NSArray<NSDictionary<NSString *, id> *> *)steps
  ignoreSystemPreference:(BOOL)ignoreSystemPreference
              completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  const uint64_t startNs = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
  NSPoint local = LocalPoint(window, point);
  NSPoint inWindow = [window.contentView convertPoint:local toView:nil];
  NSView *hit = HitView(window, inWindow);
  NSDictionary *where = @{
    @"hit" : hit ? NSStringFromClass(hit.class) : @"",
    @"target" : TargetAt(window, inWindow, hit) ? @YES : @NO,
    @"window" : @(window.windowNumber),
    @"systemSwipeEnabled" : @(NSEvent.isSwipeTrackingFromScrollEventsEnabled),
  };
  __block NSUInteger index = 0;
  __block void (^next)(void);
  void (^step)(void) = ^{
    if (index >= steps.count) {
      next = nil;
      completion(@{@"where" : where});
      return;
    }
    NSDictionary *s = steps[index++];
    NSString *phase = s[@"phase"];
    if ([phase isEqualToString:@"swipe"]) {
      HandleDiscreteSwipe(window, inWindow, [s[@"dx"] doubleValue]);
    } else {
      NSEvent *event = SyntheticScroll(window, point, s, startNs);
      if ([s[@"dispatch"] isEqualToString:@"app"]) {
        [NSApp sendEvent:event];
      } else {
        NSEvent *out = HandleScroll(event, event.window, event.locationInWindow, ignoreSystemPreference);
        if (out) [window sendEvent:out];
      }
    }
    NSDictionary *following = index < steps.count ? steps[index] : nil;
    int64_t delayNs = following[@"atMs"]
                          ? (int64_t)(startNs + llround([following[@"atMs"] doubleValue] * 1e6)) - (int64_t)clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
                          : (int64_t)llround((s[@"delayMs"] ? [s[@"delayMs"] doubleValue] : 16) * 1e6);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, MAX(delayNs, (int64_t)0)), dispatch_get_main_queue(), next);
  };
  next = step;
  step();
}

@end
