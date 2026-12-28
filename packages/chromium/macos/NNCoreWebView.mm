// The WebView on NNCore. It hosts one live tab, an NNCoreTab: Chrome's WebContents in the Browser of its window
// and profile, with its page view placed straight in this view.
//
// Where packages/cefPatches adopts popups by id after the fact (OnBeforePopup → JS → a new browser adopts the popup,
// with a 30 s orphan timer and a replay of the navigation), Chrome here has already made the tab with its
// navigation (POST body included): the app gets onOpenWindow with "nncore:<id>", and the WebView it mounts
// takes that live tab.
#import "NNCoreWebView.h"
#import "NNCoreWebViewInternal.h"
#import "NNCoreEngineBridge.h"
#import "NNCorePictureInPicture.h"
#import "NNCoreServices.h"

#import <IOKit/IOKitLib.h>
#import <QuartzCore/QuartzCore.h>
#import <dlfcn.h>
#import <objc/message.h>
#import <objc/runtime.h>

#import "NNCoreNavigationDownloads.h"

#include <climits>
#include <cmath>

namespace {

// BAY_TRACE_VISIBILITY=1: each change of what a WebView shows, for chasing a page Chrome reports hidden.
bool TraceVisibility() {
  static const bool on = getenv("BAY_TRACE_VISIBILITY") != nullptr;
  return on;
}

// How long a page that left the screen keeps painting (leaveScreen): a few frames, under load too.
constexpr CFTimeInterval kLeaveScreenDelay = 0.1;

NSHashTable<NNCoreWebView *> *LiveViews() {
  static NSHashTable *views = [NSHashTable weakObjectsHashTable];
  return views;
}

// Views whose visible or warm prop changed this run-loop turn, and whether the drain is scheduled (schedulePainting).
NSHashTable<NNCoreWebView *> *PendingPainting() {
  static NSHashTable *views = [NSHashTable weakObjectsHashTable];
  return views;
}
bool gPaintingScheduled = false;

// A tab whose view went while the app keeps the tab (prepareTransfer: moved to another window, its pane remounted), by
// its key: until the tab's next view takes it, or the app says the tab is gone (releaseTransfer). No deadline: a view
// can mount seconds later (a window opened under load).
NSMutableDictionary<NSString *, NNCoreTab *> *Parked() {
  static NSMutableDictionary *parked = [NSMutableDictionary dictionary];
  return parked;
}

// By transfer key: the JS reload that parked its tab, until a view takes it (+initialize).
NSMutableDictionary<NSString *, NSNumber *> *ReloadParked() {
  static NSMutableDictionary *parked = [NSMutableDictionary dictionary];
  return parked;
}

NSView *ParkingView() {
  static NSView *view = [[NSView alloc] initWithFrame:NSZeroRect];
  return view;
}

const void *kStagingViewKey = &kStagingViewKey;

// Cached autoplay-blocked state per (profile, origin) for frame "hello" handshakes.
// Invalidated whenever the engine reports a matching siteSettings.changed event.
NSMutableDictionary<NSString *, NSNumber *> *AutoplayBlockCache() {
  static NSMutableDictionary<NSString *, NSNumber *> *cache = [NSMutableDictionary dictionary];
  static bool observing = false;
  if (!observing) {
    observing = true;
    [NNCoreEngineBridge observe:@"siteSettings.changed"
                        handler:^(NSDictionary<NSString *, id> *payload) {
                          NSString *type = [payload[@"type"] isKindOfClass:NSString.class] ? payload[@"type"] : nil;
                          if (type.length && ![type isEqualToString:@"autoplay"]) return;
                          [cache removeAllObjects];
                        }];
  }
  return cache;
}

// Tabs whose views closed (closeBrowser), oldest first. Chrome tears a tab down (its WebContents and tab features)
// on the main thread, which takes hundreds of ms for a page swapped out under memory pressure. Each one waits until
// the app has drawn the window without it, then closes on its own turn, so input and frames run between closes.
NSMutableArray<NNCoreTab *> *ClosingTabs() {
  static NSMutableArray *tabs = [NSMutableArray array];
  return tabs;
}
bool gClosingScheduled = false;
// Long enough for the app to draw and present a frame or two after a close (60 Hz, a slow frame).
constexpr int64_t kCloseDelay = 50 * NSEC_PER_MSEC;
// Between two closes: about a frame, counted after the last close finished.
constexpr int64_t kBetweenCloses = 16 * NSEC_PER_MSEC;

// As CEF's CloseBrowser(true): the app already dropped the tab, so no beforeunload keeps it alive unseen.
void CloseTabNow(NNCoreTab *tab) {
  if (tab.closed) return;
  if ([tab respondsToSelector:@selector(closeNow)]) [tab closeNow];
  else [tab close];
}

void CloseNextTab();

void ScheduleClosingTabs(int64_t delay) {
  if (gClosingScheduled || !ClosingTabs().count) return;
  gClosingScheduled = true;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, delay), dispatch_get_main_queue(), ^{ CloseNextTab(); });
}

void CloseNextTab() {
  gClosingScheduled = false;
  NSMutableArray<NNCoreTab *> *tabs = ClosingTabs();
  if (!tabs.count) return;
  NNCoreTab *tab = tabs.firstObject;
  [tabs removeObjectAtIndex:0];
  if (!tab.closed) {
    // Still the app's close: the tab Chrome makes active after it isn't a switch, however long the queue took.
    [[NNCoreWindowController holding:tab] noteClosing:tab];
    CloseTabNow(tab);
  }
  ScheduleClosingTabs(kBetweenCloses);
}

// Out of sight and silent now, torn down after the app's next frame.
void CloseTabLater(NNCoreTab *tab) {
  if (tab.closed || nncore_host::IsClosingTab(tab)) return;
  if ([tab respondsToSelector:@selector(setMuted:)]) tab.muted = YES;
  [ClosingTabs() addObject:tab];
  ScheduleClosingTabs(kCloseDelay);
}

}  // namespace

namespace nncore_host {

bool IsClosingTab(NNCoreTab *tab) {
  return tab && [ClosingTabs() indexOfObjectIdenticalTo:tab] != NSNotFound;
}

void FinishClosingTabs() {
  NSMutableArray<NNCoreTab *> *tabs = ClosingTabs();
  while (tabs.count) {
    NNCoreTab *tab = tabs.firstObject;
    [tabs removeObjectAtIndex:0];
    CloseTabNow(tab);
  }
}

}  // namespace nncore_host

// Transparent, non-hit-testing container placed behind the active pane to host a newly created foreground tab's
// WebContentsViewCocoa during the ~10-40 ms between Chromium's didInsertTab: and the Rust store mounting its
// NNCoreWebView. Keeps the renderer visible at viewport size with zero visual flash.
@interface NNCoreStagingView : NSView
@end

@implementation NNCoreStagingView
- (NSView *)hitTest:(NSPoint)point {
  return nil;
}
@end

namespace {

bool SamePage(NSString *a, NSString *b) {
  auto strip = [](NSString *url) {
    NSRange hash = [url rangeOfString:@"#"];
    return hash.location == NSNotFound ? url : [url substringToIndex:hash.location];
  };
  return a && b && [strip(a) isEqualToString:strip(b)];
}

// Chrome's renderer debug URLs (blink::IsRendererDebugURL and the GPU ones content handles), as chrome:// or as the
// bay:// the app shows them as.
bool IsRendererDebugURL(NSString *url) {
  NSURLComponents *c = [NSURLComponents componentsWithString:url];
  if (![@[ @"chrome", @"bay" ] containsObject:c.scheme.lowercaseString ?: @""]) return false;
  static NSSet *hosts = [NSSet setWithArray:@[
    @"badcastcrash", @"crash", @"crashdump", @"kill", @"hang", @"shorthang", @"memory-exhaust", @"memory-pressure-critical",
    @"memory-pressure-moderate", @"gpuclean", @"gpucrash", @"gpuhang", @"inducebrowsercrashforrealz",
    @"inducebrowserdcheckforrealz", @"cfi-crash", @"heap-corruption-crash"
  ]];
  return [hosts containsObject:c.host.lowercaseString ?: @""];
}

// Chrome names a page after its URL until the page names itself (NavigationEntryImpl::GetTitleForDisplay: the URL
// without "http(s)://", "www." or a bare host's slash, spaces unescaped). While the page loads that stand-in isn't
// reported: it changed the tab's title once more per load (one more store update for every listener and row), and the
// page's own title follows within a frame or two. A page that never names itself gets it once loaded, as Chrome shows.
NSString *ReportedTitle(NSString *title, NSString *url, BOOL loading) {
  if (!loading || !title.length) return title ?: @"";
  NSURLComponents *c = [NSURLComponents componentsWithString:url];
  NSString *scheme = c.scheme.lowercaseString;
  if ((![scheme isEqualToString:@"http"] && ![scheme isEqualToString:@"https"]) || ![[url substringWithRange:NSMakeRange(scheme.length, MIN(3, url.length - scheme.length))] isEqualToString:@"://"])
    return title;
  NSString *shown = [url substringFromIndex:scheme.length + 3];
  if ([shown.lowercaseString hasPrefix:@"www."]) shown = [shown substringFromIndex:4];
  if ([c.path isEqualToString:@"/"] && !c.query && !c.fragment && [shown hasSuffix:@"/"]) shown = [shown substringToIndex:shown.length - 1];
  shown = [shown stringByReplacingOccurrencesOfString:@"%20" withString:@" "];
  return [title isEqualToString:shown] ? @"" : title;
}

id JSONValue(NSString *json) {
  NSData *data = [json dataUsingEncoding:NSUTF8StringEncoding];
  return data ? [NSJSONSerialization JSONObjectWithData:data options:NSJSONReadingFragmentsAllowed error:nil] : nil;
}

template <typename T>
T *Field(NSDictionary *d, NSString *key) {
  id value = d[key];
  return [value isKindOfClass:[T class]] ? value : nil;
}

NSString *Clip(NSString *s, NSUInteger max) {
  if (s.length <= max) return s;
  return [s substringToIndex:[s rangeOfComposedCharacterSequenceAtIndex:max].location];
}

NSString *Text(NSDictionary *d, NSString *key, NSUInteger max) {
  return Clip(Field<NSString>(d, key), max);
}

// A page's list of names (class names, ids): strings only, each clipped, at most `max` of them.
NSArray<NSString *> *Names(NSDictionary *d, NSString *key, NSUInteger max) {
  NSMutableArray *names = [NSMutableArray array];
  for (id name in Field<NSArray>(d, key))
    if ([name isKindOfClass:NSString.class] && [name length] && names.count < max) [names addObject:Clip(name, 256)];
  return names;
}

bool Flag(NSDictionary *d, NSString *key) {
  return Field<NSNumber>(d, key).boolValue;
}

bool Finite(NSDictionary *d, NSString *key, double *out) {
  NSNumber *n = Field<NSNumber>(d, key);
  if (!n || !std::isfinite(n.doubleValue)) return false;
  *out = n.doubleValue;
  return true;
}

NSString *OriginOf(NSString *url) {
  NSURLComponents *c = [NSURLComponents componentsWithString:url ?: @""];
  if (!c.scheme.length || !c.host.length) return nil;
  return c.port ? [NSString stringWithFormat:@"%@://%@:%@", c.scheme, c.host, c.port] : [NSString stringWithFormat:@"%@://%@", c.scheme, c.host];
}

NSDictionary *NowPlayingState(NSDictionary *d) {
  NSString *state = Field<NSString>(d, @"playbackState");
  if (![@[ @"none", @"paused", @"playing" ] containsObject:state]) state = @"none";
  NSMutableArray *actions = [NSMutableArray array];
  for (id action in Field<NSArray>(d, @"actions"))
    if ([action isKindOfClass:NSString.class] && [action length] <= 64 && actions.count < 32) [actions addObject:action];
  double position = 0, duration = 0, rate = 1, timestamp = 0, behind = 0;
  Finite(d, @"position", &position);
  const bool hasDuration = Finite(d, @"duration", &duration) && duration >= 0;
  Finite(d, @"playbackRate", &rate);
  Finite(d, @"timestamp", &timestamp);
  Finite(d, @"liveBehind", &behind);
  return @{
    @"frame" : Text(d, @"frame", 64) ?: @"",
    @"title" : Text(d, @"title", 1024) ?: @"",
    @"artist" : Text(d, @"artist", 1024) ?: @"",
    @"album" : Text(d, @"album", 1024) ?: @"",
    @"artwork" : Text(d, @"artwork", 1 << 20) ?: NSNull.null,
    @"playbackState" : state,
    @"position" : @(MAX(position, 0)),
    @"duration" : hasDuration ? @(duration) : NSNull.null,
    @"playbackRate" : @(rate),
    @"timestamp" : @(timestamp),
    @"hasVideo" : @(Flag(d, @"hasVideo")),
    @"actions" : actions,
    @"live" : @(Flag(d, @"live")),
    @"liveBehind" : @(MAX(behind, 0)),
  };
}

// The video in Picture in Picture, for the window's speed, subtitles and Live controls (page_script.js › Picture in
// Picture).
NSDictionary *PictureInPictureState(NSDictionary *d) {
  double rate = 1, selected = -1, behind = 0;
  Finite(d, @"rate", &rate);
  Finite(d, @"selected", &selected);
  Finite(d, @"behind", &behind);
  NSMutableArray *tracks = [NSMutableArray array];
  for (id label in Field<NSArray>(d, @"tracks")) {
    if (tracks.count >= 64) break;
    [tracks addObject:[label isKindOfClass:NSString.class] ? Clip(label, 200) : @""];
  }
  return @{
    @"rate" : @(MIN(MAX(rate, 0.0625), 16.0)),
    @"tracks" : tracks,
    @"selected" : @(selected >= 0 && selected < tracks.count ? (NSInteger)selected : -1),
    @"cue" : Text(d, @"cue", 1000) ?: @"",
    @"live" : @(Flag(d, @"live")),
    @"endless" : @(Flag(d, @"endless")),
    @"behind" : @(MAX(behind, 0)),
  };
}

NSDictionary *RectState(NSDictionary *d) {
  NSDictionary *rect = Field<NSDictionary>(d, @"rect");
  double x, y, width, height;
  if (!Finite(rect, @"x", &x) || !Finite(rect, @"y", &y) || !Finite(rect, @"width", &width) || !Finite(rect, @"height", &height))
    return nil;
  return @{@"x" : @(x), @"y" : @(y), @"width" : @(width), @"height" : @(height)};
}

NSDictionary *SelectionState(NSDictionary *d) {
  NSString *text = Text(d, @"text", 4000);
  NSDictionary *rect = RectState(d);
  return text && rect ? @{@"text" : text, @"rect" : rect} : nil;
}

NSDictionary *LinkPreviewState(NSDictionary *d) {
  NSString *url = Text(d, @"url", 8192);
  NSDictionary *rect = RectState(d);
  return url.length && rect ? @{@"url" : url, @"rect" : rect} : nil;
}

// The last events each tab's view sent (names and payloads), for tests (devEvents).
NSMutableDictionary<NSNumber *, NSMutableArray *> *RecentEvents() {
  static NSMutableDictionary *events = [NSMutableDictionary dictionary];
  return events;
}

void NoteEvent(int browserId, NSString *name, NSDictionary *payload) {
#if DEBUG
  NSMutableArray *list = RecentEvents()[@(browserId)];
  if (!list) RecentEvents()[@(browserId)] = list = [NSMutableArray array];
  NSMutableDictionary *brief = [NSMutableDictionary dictionary];
  for (NSString *key in payload) {
    id value = payload[key];
    brief[key] = [value isKindOfClass:NSString.class] && [value length] > 200 ? [value substringToIndex:200] : value;
  }
  [list addObject:@{@"name" : name, @"payload" : brief, @"t" : @(round(CACurrentMediaTime() * 1000))}];
  if (list.count > 80) [list removeObjectAtIndex:0];
#endif
}

// The search engine the app names in its menu ("Search Google for …"), as CEF's NNClient keeps it.
NSString *gSearchEngineName = @"Google";
// The app's screen-share picker (setDisplayMediaPicker): pages' getDisplayMedia asks the app for a source.
BOOL gDisplayMediaPicker = NO;
// BAY_TRACE_PIP=1: the app's side of a real call's Picture in Picture, in the engine's /tmp/nn-pip-trace.log.
BOOL TracingPictureInPicture() {
  static const BOOL tracing = getenv("BAY_TRACE_PIP") != nullptr;
  return tracing;
}

// CEF's SelectionLabel: whitespace collapsed, cut near 50 characters at a word.
NSString *SelectionLabel(NSString *text) {
  NSArray *words = [text componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
  NSString *collapsed = [[words filteredArrayUsingPredicate:[NSPredicate predicateWithFormat:@"length > 0"]]
      componentsJoinedByString:@" "];
  if (collapsed.length <= 50) return collapsed;
  NSRange space = [collapsed rangeOfString:@" " options:NSBackwardsSearch range:NSMakeRange(0, 50)];
  NSUInteger end = space.location != NSNotFound && space.location > 25 ? space.location : 50;
  end = [collapsed rangeOfComposedCharacterSequencesForRange:NSMakeRange(0, end)].length;
  return [[collapsed substringToIndex:end] stringByAppendingString:@"…"];
}

// Chrome's menu model items (ui::MenuModel::ItemType in "type"; an older engine says "separator") as CEF's
// DescribeMenu wrote them for BAY_CONTEXT_MENU_LOG: cef_menu_item_type_t, CefSimpleMenuModelImpl's mapping.
constexpr int kMenuSeparator = 3;

int MenuItemType(NSDictionary *item) {
  if (NSNumber *type = Field<NSNumber>(item, @"type")) return type.intValue;
  return Flag(item, @"separator") ? kMenuSeparator : 0;
}

NSString *MenuTitle(NSString *label);

NSArray *DescribeMenu(NSArray *items) {
  NSMutableArray *out = [NSMutableArray array];
  for (NSDictionary *item in items) {
    if (![item isKindOfClass:NSDictionary.class]) continue;
    static const int kCefTypes[] = {1, 2, 3, 4, 0, 5, 5};  // command, check, radio, separator, button, submenus
    const int type = MenuItemType(item);
    NSMutableDictionary *described = [@{
      @"id" : Field<NSNumber>(item, @"id") ?: @0,
      @"label" : MenuTitle(Field<NSString>(item, @"label") ?: @""),
      @"type" : @(type >= 0 && type < 7 ? kCefTypes[type] : 0),
      @"enabled" : @(Flag(item, @"enabled")),
      @"visible" : @(Field<NSNumber>(item, @"visible") ? Flag(item, @"visible") : YES),
    } mutableCopy];
    if (NSArray *submenu = Field<NSArray>(item, @"submenu")) described[@"submenu"] = DescribeMenu(submenu);
    [out addObject:described];
  }
  return out;
}

// A Chrome menu label as its Mac menus show it (l10n_util::FixUpWindowsStyleLabel): no Windows mnemonics ("&Copy",
// "Emoji && Symbols"), as CEF's background guard logged the NSMenu's titles.
NSString *MenuTitle(NSString *label) {
  NSMutableString *title = [NSMutableString stringWithCapacity:label.length];
  for (NSUInteger i = 0; i < label.length; i++) {
    const unichar c = [label characterAtIndex:i];
    if (c != '&') {
      [title appendFormat:@"%C", c];
    } else if (i + 1 < label.length && [label characterAtIndex:i + 1] == '&') {
      [title appendString:@"&"];
      i++;
    }
  }
  return title;
}

// The first item titled `label`, depth first: its id and its indices down the tree (the engine runs it on the submenu
// model that owns it; ids are only unique within one model).
NSDictionary *FindMenuItem(NSArray *items, NSString *label) {
  for (NSUInteger i = 0; i < items.count; i++) {
    NSDictionary *item = items[i];
    if (![item isKindOfClass:NSDictionary.class]) continue;
    if ([MenuTitle(Field<NSString>(item, @"label") ?: @"") isEqualToString:label]) {
      NSNumber *command = Field<NSNumber>(item, @"id");
      return command ? @{@"command" : command, @"path" : @[ @(i) ]} : nil;
    }
    if (NSDictionary *found = FindMenuItem(Field<NSArray>(item, @"submenu"), label))
      return @{@"command" : found[@"command"], @"path" : [@[ @(i) ] arrayByAddingObjectsFromArray:found[@"path"]]};
  }
  return nil;
}

NSString *JSONString(id value) {
  NSData *data = [NSJSONSerialization dataWithJSONObject:value ?: NSNull.null options:NSJSONWritingFragmentsAllowed error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"null";
}

// The page's reports a view keeps, held on its tab between views (-stashPageReports).
const char kPageReportsKey = 0;

}  // namespace

@interface NNCoreWebView () <NNCoreTabDelegate>
@end

@implementation NNCoreWebView {
  NNCoreTab *_tab;
  // The app's first load (a restored tab's URL), and the URL the app last asked for until a document commits: what a
  // navigation that became a download remembers (NNCoreNavigationDownloads).
  BOOL _loadedOnce;
  BOOL _pendingUserInitiated;
  NSString *_requestedURL;
  BOOL _creating;
  BOOL _closing;
  BOOL _moving;
  NSString *_pendingURL;
  // The URL a new tab opens with: the page's first loadURL asks for it again (ContentCard), and loading it twice
  // would run the page twice.
  NSString *_creatingURL;
  CFTimeInterval _creatingAt;
  NSString *_transferredURL;
  BOOL _muted;
  NSString *_boostStyle;
  NSInteger _tabIndex;
  BOOL _pinned;
  NSView *_devtoolsView;
  BOOL _navigationQueued;
  NSString *_pageTheme;
  NSString *_pageThemeSource;
  NSString *_networkAuthenticationURL;
  NSUInteger _createGeneration;
  NSUInteger _blockedGeneration;
  // Requests the content blocker stopped on this page (onContentBlocked), as CEF's NNClient counts them.
  NSInteger _blockedCount;
  NSString *_lastBlocked;
  BOOL _blockedEmitQueued;
  NSDictionary *_sentNavigation;
  NSString *_lastFavicon;
  CFTimeInterval _sentProgressAt;
  double _sentProgress;
  BOOL _progressQueued;
  // The page script's reports, per frame (as packages/cefPatches's NNClient keeps them).
  NSMutableDictionary<NSString *, NSNumber *> *_mediaFrames;
  NSMutableDictionary<NSString *, NSDictionary *> *_nowPlaying;
  NSString *_nowPlayingFrame;
  NSMutableDictionary<NSString *, NSString *> *_notificationFrames;
  NSMutableDictionary<NSString *, NSDictionary *> *_displayRequests;
  double _pinchScale;
  // The user left a playing video, and the page hasn't had it back since.
  BOOL _autoPictureInPictureActive;
  // Waits for the window to be key (-exitAutoPictureInPicture).
  id _keyObserver;
  // A single retained frame can span more than one swipe. Only the latest departure can release it.
  __weak NNCoreWindowController *_returnWindow;
  NSUInteger _pipDeparture;
  BOOL _changingVideoPip; // An open or close is pending. Its completion checks the latest visibility.
  BOOL _pipClosedBeforeFocus;
  // The page shows the playing video over itself for the return (kCoverPlayer).
  BOOL _liveCover;
  // The page reported a Picture in Picture window open (a video's or its document's), however it opened.
  BOOL _inPictureInPicture;
  // Whether the user saw this page when last asked (-userSightChanged), and the observer of its window's changes.
  BOOL _seenByUser;
  id _sightObserver;
  // The page uses the camera, microphone or screen (CEF's capturing_): auto Picture in Picture takes its document PiP.
  BOOL _capturing;
  // Its renderer died and nothing loaded since (emitNavigation).
  BOOL _crashed;
  // Just left the screen: still painting (visible to Chrome), at alpha 0, for kLeaveScreenDelay.
  BOOL _leaving;
  NSUInteger _leaveGeneration;
  // The app keeps this view's tab when the view goes (prepareTransfer): closing parks it instead.
  BOOL _handingOff;
}

// From the JS thread, as the app learns a tab outlives its view (lib/tabNavigation.ts): the view holding the tab hands it off
// when it goes. On the main queue in call order, so before the unmount that follows and before a window close the app
// asks for after it (WindowManager's close is a main-queue call too).
+ (void)prepareTransfer:(NSString *)transferKey {
  if (!transferKey.length) return;
  NSString *key = [transferKey copy];
  dispatch_async(dispatch_get_main_queue(), ^{
    for (NNCoreWebView *view in LiveViews().allObjects)
      if (view->_tab && [view->_transferKey isEqualToString:key]) view->_handingOff = YES;
  });
}

// The app's tab is gone (closed, asleep, an app page, another profile): a page parked for it closes, and a view still
// holding it closes it when it goes.
+ (void)releaseTransfer:(NSString *)transferKey {
  if (!transferKey.length) return;
  NSString *key = [transferKey copy];
  dispatch_async(dispatch_get_main_queue(), ^{
    for (NNCoreWebView *view in LiveViews().allObjects)
      if ([view->_transferKey isEqualToString:key]) view->_handingOff = NO;
    NNCoreTab *tab = Parked()[key];
    if (!tab) return;
    [Parked() removeObjectForKey:key];
    // As a closed view's tab: a beforeunload prompt nobody sees would keep it (and the hidden window
    // keepTransfersOfWindow: put it in) alive.
    CloseTabLater(tab);
  });
}

// A host reload unmounts every view and mounts them again: each tab's page is parked for its next view, as
// prepareTransfer: parks it, instead of closing and loading again (wasted work, and a second history visit for every
// open page). One the host hasn't shown again within 30 s closes, and an old view torn down later closes its tab as
// usual. The notification may come from any thread, with the teardown queued on the main queue: this goes first.
+ (void)initialize {
  if (self != NNCoreWebView.class) return;
  static NSUInteger reloads = 0;
  [NSNotificationCenter.defaultCenter addObserverForName:@"RCTBridgeWillReloadNotification"
                                                  object:nil
                                                   queue:nil
                                              usingBlock:^(NSNotification *) {
                                                void (^park)(void) = ^{
                                                  NSNumber *reload = @(++reloads);
                                                  NSMapTable<NSString *, NNCoreWebView *> *views = [NSMapTable strongToWeakObjectsMapTable];
                                                  NSMutableDictionary<NSString *, NNCoreTab *> *handed = [NSMutableDictionary dictionary];
                                                  for (NNCoreWebView *view in LiveViews().allObjects) {
                                                    if (!view->_tab || view->_tab.closed || !view->_transferKey.length) continue;
                                                    view->_handingOff = YES;
                                                    [views setObject:view forKey:view->_transferKey];
                                                    handed[view->_transferKey] = view->_tab;
                                                    ReloadParked()[view->_transferKey] = reload;
                                                  }
                                                  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
                                                    [handed enumerateKeysAndObjectsUsingBlock:^(NSString *key, NNCoreTab *tab, BOOL *) {
                                                      // Taken by a view since, or parked again by a later reload.
                                                      if (![ReloadParked()[key] isEqual:reload]) return;
                                                      [ReloadParked() removeObjectForKey:key];
                                                      // An old view not torn down yet closes its tab when it goes.
                                                      if (NNCoreWebView *view = [views objectForKey:key]; view && view->_tab == tab) view->_handingOff = NO;
                                                      if (Parked()[key] != tab) return;
                                                      [Parked() removeObjectForKey:key];
                                                      if ([tab respondsToSelector:@selector(closeNow)]) [tab closeNow];
                                                      else [tab close];
                                                    }];
                                                  });
                                                };
                                                if (NSThread.isMainThread) park();
                                                else dispatch_async(dispatch_get_main_queue(), park);
                                              }];
}

- (instancetype)initWithFrame:(NSRect)frameRect {
  if ((self = [super initWithFrame:frameRect])) {
    _profile = @"";
    _visible = YES;
    _seenByUser = YES;
    _tabIndex = -1;
    self.wantsLayer = YES;
  }
  return self;
}

- (void)dealloc {
  if (_sightObserver) [NSNotificationCenter.defaultCenter removeObserver:_sightObserver];
  [self stopAwaitingKey];
  [self closeBrowser];
}

- (BOOL)isFlipped {
  return YES;
}

- (int)browserId {
  return _tab ? nncore_host::BrowserId(_tab) : 0;
}

- (int)chromeTabId {
  return _tab ? _tab.tabId : 0;
}

- (NNCoreWindowController *)controller {
  return [NNCoreWindowController forNSWindow:self.window];
}

// MARK: The tab

- (void)viewDidMoveToWindow {
  [super viewDidMoveToWindow];
  if (TraceVisibility()) NSLog(@"[nncore-vis] %@ window=%ld tab=%d", _transferKey, (long)self.window.windowNumber, _tab ? (int)_tab.tabId : -1);
  if (_sightObserver) [NSNotificationCenter.defaultCenter removeObserver:_sightObserver];
  _sightObserver = nil;
  [self stopAwaitingKey];
  if (!self.window) return [self cancelFullScreenReturn];
  __weak NNCoreWebView *weakSelf = self;
  _sightObserver = [NSNotificationCenter.defaultCenter addObserverForName:NNCoreWindowSeenDidChange object:self.window queue:nil
                                                               usingBlock:^(NSNotification *) { [weakSelf userSightChanged]; }];
  [self userSightChanged];
  if (_tab) [self adoptIntoWindow];
  else [self ensureTab];
}

- (void)setExtensionHost:(NSString *)extensionHost {
  _extensionHost = [extensionHost copy];
  // Never in a tab strip, as a standalone view.
  if (_extensionHost.length) _standalone = YES;
}

- (void)setAdoptId:(NSString *)adoptId {
  _adoptId = [adoptId copy];
  if (self.window) [self ensureTab];
}

- (void)ensureTab {
  if (_tab || _creating || !self.window || !NNCoreHost.isStarted || !self.controller) return;
  if ([self takeTransferredTab]) return;
  if ([_adoptId hasPrefix:@"nncore:"] || [_adoptId hasPrefix:@"tab:"]) {
    NNCoreTab *offered = [NNCoreTabs takeOffered:_adoptId];
    _adoptId = nil;
    // Never a private tab in a normal view, or the reverse, and a private view takes only Personal's private tabs
    // (its profile): the view loads its URL itself instead.
    const BOOL wantsPrivate = nncore_host::IsIncognito(_profile);
    if (offered && (!offered.profile || offered.profile.offTheRecord != wantsPrivate ||
                    (wantsPrivate && ![offered.profile.name isEqualToString:@"Default"]))) {
      [offered closeNow];
      offered = nil;
    }
    if (offered && !offered.closed) return [self attach:offered];
  }
  // "restore:<closed tab id>" and "clone:<source tab id>": a tab with history (⇧⌘T, Duplicate).
  NSString *kind = nil, *key = nil;
  NSRange colon = _adoptId ? [_adoptId rangeOfString:@":"] : NSMakeRange(NSNotFound, 0);
  if (colon.location != NSNotFound) {
    kind = [_adoptId substringToIndex:colon.location];
    key = [_adoptId substringFromIndex:NSMaxRange(colon)];
  }
  _adoptId = nil;
  _creating = YES;
  // A close (or a new creation) while Chrome is asked makes this one stale.
  const NSUInteger generation = ++_createGeneration;
  __weak NNCoreWebView *weakSelf = self;
  nncore_host::WithProfile(_profile, ^(NNCoreProfile *profile) {
    NNCoreWebView *view = weakSelf;
    if (!view || view->_createGeneration != generation) return;
    view->_creating = NO;
    NNCoreWindowController *controller = view.controller;
    if (!profile || view->_tab || !controller) return;
    // Extension popups and side panels: out of the app window's Browser and strip, as CEF's standalone browsers.
    const BOOL standalone = view->_standalone;
    NSString *url = view->_pendingURL ?: view->_initialURL;
    view->_pendingURL = nil;
    view->_creatingURL = url;
    view->_creatingAt = CACurrentMediaTime();
    // Chrome's own extension view (an engine that has it): bound to this window's Browser, so the page's current
    // window and active tab are this window's and its tab, as for Chrome's popup. Else a tab in a hidden window.
    if (view->_extensionHost.length && url.length &&
        [controller.coreWindow respondsToSelector:@selector(openExtensionView:profile:kind:)]) {
      if (NNCoreTab *tab = [controller.coreWindow openExtensionView:url profile:profile kind:view->_extensionHost])
        return [view attach:tab];
    }
    if (standalone) controller = [NNCoreWindowController standaloneWindowForProfile:profile] ?: controller;
    if (!standalone && [kind isEqualToString:@"clone"] && [view cloneTab:key profile:profile]) return;
    if (!standalone && [kind isEqualToString:@"restore"] && url.length && !nncore_host::IsIncognito(view->_profile) &&
        [controller.coreWindow respondsToSelector:@selector(restoreTab:profile:foreground:)]) {
      // Its back/forward list is the one Chrome's TabRestoreService kept when it closed (closeBrowser tagged it
      // with the tab's id; on disk, so it survives a relaunch). Without one, the page loads. The view stays
      // "creating" meanwhile, so a load asked for in between waits for the tab (attach loads it).
      view->_creating = YES;
      // A tab closed a moment ago is in Chrome's closed tabs once its close has run (closeNow).
      nncore_host::FinishClosingTabs();
      [NNCoreServices call:@"nn_tab_restore_take" profile:view->_profile args:@{@"key" : key}
                completion:^(NSDictionary *result) {
                  NNCoreWebView *later = weakSelf;
                  if (!later || later->_createGeneration != generation) return;
                  later->_creating = NO;
                  NNCoreWindowController *now = later.controller;
                  if (later->_tab || !now) return;
                  NSString *state = [result[@"state"] isKindOfClass:NSString.class] ? result[@"state"] : nil;
                  NNCoreTab *tab = nil;
                  now.hostChanges++;
                  if (state.length) tab = [now.coreWindow restoreTab:state profile:profile foreground:NO];
                  if (!tab) tab = [now.coreWindow openTab:url profile:profile foreground:NO];
                  now.hostChanges--;
                  if (tab) [later attach:tab];
                }];
      return;
    }
    if (url.length && [view skipsNavigationDownload:url userInitiated:view->_pendingUserInitiated]) url = nil;
    controller.hostChanges++;
    NNCoreTab *tab = [controller.coreWindow openTab:url.length ? url : @"about:blank" profile:profile foreground:NO];
    controller.hostChanges--;
    if (tab) [view attach:tab];
    if (tab && url.length) [view focusAfterLoad];
  });
}

// Duplicate: Chrome's copy of the source tab (its back/forward list and current page), for this view.
- (BOOL)cloneTab:(NSString *)sourceKey profile:(NNCoreProfile *)profile {
  NNCoreWindowController *controller = self.controller;
  if (![controller.coreWindow respondsToSelector:@selector(duplicateTab:profile:foreground:)]) return NO;
  NNCoreTab *source = nil;
  for (NNCoreWebView *other in LiveViews())
    if (other != self && [other.transferKey isEqualToString:sourceKey] && other->_tab && !other->_tab.closed) source = other->_tab;
  if (!source || source.profile != profile) return NO;
  NNCoreWindowController *holder = [NNCoreWindowController holding:source];
  _pendingURL = nil;
  controller.hostChanges++;
  holder.hostChanges++;
  NNCoreTab *tab = [controller.coreWindow duplicateTab:source profile:profile foreground:NO];
  holder.hostChanges--;
  controller.hostChanges--;
  if (!tab) return NO;
  [self attach:tab];
  return YES;
}

+ (void)keepTransfersOfWindow:(NSWindow *)window {
  NNCoreWindowController *closing = [NNCoreWindowController forNSWindow:window];
  if (!closing || ![closing.coreWindow respondsToSelector:@selector(adoptTab:)]) return;
  // Moving a window's last tab to another window closes the window at once, while the tab's new view is still to
  // mount: its tab closed with the Browser, and the new view loaded the page afresh (blank for a moment, its history
  // and state gone).
  for (NNCoreWebView *view in LiveViews().allObjects)
    if (view->_handingOff && view->_tab && !view->_tab.closed && [NNCoreWindowController holding:view->_tab] == closing)
      [view closeBrowser];
  for (NNCoreTab *tab in Parked().allValues) {
    if (tab.closed || [NNCoreWindowController holding:tab] != closing || !tab.profile) continue;
    NNCoreWindowController *keeper = [NNCoreWindowController strayWindowForProfile:tab.profile];
    keeper.hostChanges++;
    closing.hostChanges++;
    [keeper.coreWindow adoptTab:tab];
    closing.hostChanges--;
    keeper.hostChanges--;
  }
}

// Only a page of this view's own profile: a tab moved to another profile opens afresh there, and a page parked as
// its view went (ContentCard) mustn't show in a profile the tab moved to meanwhile.
- (BOOL)canTake:(NNCoreTab *)tab {
  NNCoreProfile *profile = tab.profile;
  if (!profile || tab.closed || profile.offTheRecord != nncore_host::IsIncognito(_profile)) return NO;
  return profile.offTheRecord || [nncore_host::ProfileName(profile) isEqualToString:_profile ?: @""];
}

// The tab's page, parked for this view (closeBrowser), or still in the view this one replaces: in the same batch the
// old view goes after this one came. A page this view can't show stays parked until the app releases it (the tab moved
// to another profile: releaseTransfer).
- (BOOL)takeTransferredTab {
  if (!_transferKey.length) return NO;
  NNCoreTab *tab = Parked()[_transferKey];
  if (tab && ![self canTake:tab]) return NO;
  if (tab) [Parked() removeObjectForKey:_transferKey];
  if (!tab) {
    for (NNCoreWebView *other in LiveViews().allObjects) {
      if (other == self || ![other.transferKey isEqualToString:_transferKey] || !other->_tab) continue;
      if (![self canTake:other->_tab]) return NO;
      tab = other->_tab;
      [other detach];
      break;
    }
  }
  if (!tab || tab.closed) return NO;
  [ReloadParked() removeObjectForKey:_transferKey];
  _adoptId = nil;
  _transferredURL = tab.url;
  if (SamePage(_pendingURL, _transferredURL)) _pendingURL = nil;
  [self attach:tab];
  return YES;
}

// The tab's Browser is its window's: a tab this view takes from elsewhere (a popup Chrome opened in another
// window's Browser, a tab moved between windows) moves into this window's Browser for its profile.
- (void)adoptIntoWindow {
  if (_standalone) return;
  NNCoreWindowController *controller = self.controller;
  if (!controller || ![controller.coreWindow respondsToSelector:@selector(adoptTab:)]) return;
  if ([[controller.coreWindow tabsForProfile:_tab.profile] containsObject:_tab]) return;
  NNCoreWindowController *source = [NNCoreWindowController holding:_tab];
  _moving = YES;
  controller.hostChanges++;
  source.hostChanges++;
  [controller.coreWindow adoptTab:_tab];
  source.hostChanges--;
  controller.hostChanges--;
  _moving = NO;
  if (_tabIndex >= 0) [self placeTab];
}

- (void)attach:(NNCoreTab *)tab {
  if (TraceVisibility()) NSLog(@"[nncore-vis] %@ attach tab=%d visible=%d", _transferKey, (int)tab.tabId, _visible);
  [LiveViews() addObject:self];
  _tab = tab;
  tab.delegate = self;
  [NNCoreTabs setView:self forTab:tab];
  [self takePageReports];
  // From where the last view left it: a tab that comes into sight in this one leaves Picture in Picture.
  [self userSightChanged];
  [self adoptIntoWindow];
  if ([NNCoreTabs takeActivation:tab] && !_visible) [self tab:tab requestsActivation:@"page"];
  NSView *page = tab.view;
  NNCoreStagingView *staging = objc_getAssociatedObject(tab, kStagingViewKey);
  const BOOL deferStagedAttach =
      staging && page.superview == staging &&
      (NSWidth(self.bounds) <= 0 || NSHeight(self.bounds) <= 0 || self.isHiddenOrHasHiddenAncestor);
  if (!deferStagedAttach) {
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    if (page.superview != self) {
      if (page.window != self.window) [page removeFromSuperview];
      [self addSubview:page];
    }
    [NNCoreWebView unstageTab:tab];
    if (NSView *devtools = tab.devToolsView) [self devToolsChanged:devtools];
    [self layoutPage];
    [self applyPainting];
    [CATransaction commit];
  } else {
    if (NSView *devtools = tab.devToolsView) [self devToolsChanged:devtools];
  }
  if (_muted && [tab respondsToSelector:@selector(setMuted:)]) tab.muted = YES;
  if (_boostStyle.length && [tab respondsToSelector:@selector(setBoostStyle:)]) [tab setBoostStyle:_boostStyle];
  // Always: a tab another view had may still peek its links.
  if ([tab respondsToSelector:@selector(setPeeksLinks:)]) tab.peeksLinks = _peekLinks;
  if (_pageBackgroundColor && [tab respondsToSelector:@selector(setPageBackgroundColor:)]) tab.pageBackgroundColor = _pageBackgroundColor;
  if (_pendingURL) {
    [self loadNow:_pendingURL userInitiated:_pendingUserInitiated];
    _pendingURL = nil;
  }
  [self emit:@"ready" payload:@{@"browserId" : @(nncore_host::BrowserId(tab)), @"tabId" : @(tab.tabId)}];
  [self emitNavigation];
  // A moved tab's app state starts from nothing (moveTabsInto): what plays is sent again.
  if (_mediaFrames.count) [self emitMedia];
  [self tabDidChangeFavicon:tab];
  if (_tabIndex >= 0) [self placeTab];
  // The strip names the tab by this view's key from now on (re-sent as Chrome's report, cmd null).
  if (NNCoreWindowController *controller = self.controller)
    [NNCoreTabStrip changedInWindow:controller profile:tab.profile cause:NSNull.null];
}

- (void)detach {
  if (!_tab) return;
  [self cancelFullScreenReturn];
  if (TraceVisibility()) NSLog(@"[nncore-vis] %@ detach tab=%d", _transferKey, (int)_tab.tabId);
  if (_tab.delegate == self) _tab.delegate = nil;
  [NNCoreTabs setView:nil forTab:_tab];
  [NNCoreWebView noteShown:_tab];
  [self stashPageReports];
  [NNCoreWebView unstageTab:_tab];
  if (_tab.view.superview == self) [_tab.view removeFromSuperview];
  [self dropDevTools];
  [self resetBlocked:NO];
  _tab = nil;
  _handingOff = NO;
  _leaving = NO;
  _leaveGeneration++;
}

// What the page script and Chrome reported about the page (its theme colour, media, blocked count, a crash…) belongs
// to the tab: a tab moved to another window, or parked while its view remounts, takes it to its next view, which
// sends it again (attach), as packages/cefPatches's Client kept it across views. The page script reports a change only, so
// without it the moved tab lost its colour until the page changed it.
- (void)stashPageReports {
  NSMutableDictionary *reports = [NSMutableDictionary dictionary];
  reports[@"url"] = _tab.url ?: @"";
  reports[@"theme"] = _pageTheme;
  reports[@"themeSource"] = _pageThemeSource;
  reports[@"blocked"] = @(_blockedCount);
  reports[@"lastBlocked"] = _lastBlocked;
  reports[@"media"] = _mediaFrames;
  reports[@"nowPlaying"] = _nowPlaying;
  reports[@"nowPlayingFrame"] = _nowPlayingFrame;
  reports[@"notifications"] = _notificationFrames;
  reports[@"displayRequests"] = _displayRequests;
  reports[@"pinch"] = @(_pinchScale);
  reports[@"capturing"] = @(_capturing);
  reports[@"crashed"] = @(_crashed);
  reports[@"seen"] = @(_seenByUser);
  reports[@"pip"] = @(_inPictureInPicture);
  reports[@"autoPip"] = @(_autoPictureInPictureActive);
  if (!_tab.closed) objc_setAssociatedObject(_tab, &kPageReportsKey, reports, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [self takeReports:nil];
}

- (void)takePageReports {
  NSDictionary *reports = objc_getAssociatedObject(_tab, &kPageReportsKey);
  objc_setAssociatedObject(_tab, &kPageReportsKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  // Unless the tab went to another page meanwhile (no view heard that page's reports).
  [self takeReports:[reports[@"url"] isEqual:_tab.url ?: @""] ? reports : nil];
}

- (void)takeReports:(NSDictionary *)reports {
  _pageTheme = reports[@"theme"];
  _pageThemeSource = reports[@"themeSource"];
  _blockedCount = [reports[@"blocked"] integerValue];
  _lastBlocked = reports[@"lastBlocked"];
  _mediaFrames = reports[@"media"];
  _nowPlaying = reports[@"nowPlaying"];
  _nowPlayingFrame = reports[@"nowPlayingFrame"];
  _notificationFrames = reports[@"notifications"];
  _displayRequests = reports[@"displayRequests"];
  _pinchScale = [reports[@"pinch"] doubleValue];
  _capturing = [reports[@"capturing"] boolValue];
  _crashed = [reports[@"crashed"] boolValue];
  if (reports[@"seen"]) _seenByUser = [reports[@"seen"] boolValue];
  _inPictureInPicture = [reports[@"pip"] boolValue];
  _autoPictureInPictureActive = [reports[@"autoPip"] boolValue];
}

- (void)closeBrowser {
  // A tab still being made for this view is no longer wanted.
  _createGeneration++;
  _creating = NO;
  if (!_tab) return;
  NNCoreTab *tab = _tab;
  if (_handingOff && _transferKey.length && !tab.closed) {
    // The app keeps the tab: its page waits for the tab's next view (takeTransferredTab) or the app's release.
    [self detach];
    [ParkingView() addSubview:tab.view];
    Parked()[_transferKey] = tab;
    return;
  }
  _closing = YES;
  [[NNCoreWindowController holding:tab] noteClosing:tab];
  [self detach];
  CloseTabLater(tab);
}

- (void)placeTab {
  NNCoreWindowController *controller = self.controller;
  if (!_tab || !controller || ![controller.coreWindow respondsToSelector:@selector(placeTab:index:pinned:)]) return;
  controller.hostChanges++;
  [controller.coreWindow placeTab:_tab index:(int)_tabIndex pinned:_pinned];
  controller.hostChanges--;
}

// MARK: From the window

- (void)openedTab:(NNCoreTab *)tab adoptId:(NSString *)adoptId disposition:(NSString *)disposition {
  [self announceOpenedTab:tab adoptId:adoptId disposition:disposition tries:0];
}

// window.open makes its contents before it navigates them: wait (briefly) for the URL it is going to.
- (void)announceOpenedTab:(NNCoreTab *)tab adoptId:(NSString *)adoptId disposition:(NSString *)disposition tries:(int)tries {
  if (tab.closed) return;
  // A staged foreground/new-window tab is already visible at viewport size inside NNCoreStagingView.
  // Yielding briefly lets Chromium's CFRunLoopSource process OnResponseStarted and SendCommitNavigation
  // before GPUI's store sync and redraw run (6 ms for a new window whose open_window_sync takes ~25 ms,
  // 3 ms for a same-window foreground tab so attach + alpha-1 still finishes well ahead of the first paint).
  if (tries == 0 && objc_getAssociatedObject(tab, kStagingViewKey)) {
    __weak NNCoreWebView *weakSelf = self;
    const int64_t yieldMs = [disposition isEqualToString:@"window"] ? 6 : 3;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, yieldMs * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
      [weakSelf announceOpenedTab:tab adoptId:adoptId disposition:disposition tries:1];
    });
    return;
  }
  NSString *url = tab.url;
  if ((!url.length || [url isEqualToString:@"about:blank"]) && tries < 21) {
    __weak NNCoreWebView *weakSelf = self;
    dispatch_block_t retry = ^{
      [weakSelf announceOpenedTab:tab adoptId:adoptId disposition:disposition tries:tries + 1];
    };
    // Chrome often starts navigation in the same task as insertion. Check as
    // soon as that task unwinds, then poll rapidly before backing off to 25 ms.
    if (tries == 0) dispatch_async(dispatch_get_main_queue(), retry);
    else if (tries <= 4) dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_MSEC), dispatch_get_main_queue(), retry);
    else dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 25 * NSEC_PER_MSEC), dispatch_get_main_queue(), retry);
    return;
  }
  NSMutableDictionary *payload = [@{
    @"url" : url ?: @"",
    @"disposition" : disposition,
    @"adoptId" : adoptId,
    @"userGesture" : @YES,
    @"postBody" : @NO,
  } mutableCopy];
  if ([disposition isEqualToString:@"foreground"]) payload[@"point"] = [self pointerPoint];
  [self emit:@"openWindow" payload:payload];
}

- (void)tabRemovedFromWindow:(NNCoreWindow *)window {
  if (_moving || _closing || !_tab) return;
  // A stage 1 engine says when Chrome closes a tab (tabWillClose:); a removal is then a move (an extension's
  // tabs.move to another window), which keeps the tab.
  if (nncore_host::EngineHasTabModel()) return;
  // Chrome closed it (window.close(), an extension): the app closes the tab (onWindowClose).
  [self detach];
  [self emit:@"windowClose" payload:@{}];
}

+ (void)stageTab:(NNCoreTab *)tab inReferenceView:(NNCoreWebView *)referenceView {
  if (!tab || tab.closed || !referenceView || !referenceView.window) return;
  if (objc_getAssociatedObject(tab, kStagingViewKey)) return;
  if (NSWidth(referenceView.bounds) <= 0 || NSHeight(referenceView.bounds) <= 0) return;
  NSView *host = referenceView.superview.superview ?: referenceView.window.contentView;
  NSView *page = tab.view;
  if (!host || !page) return;
  const NSRect frame = [referenceView convertRect:referenceView.bounds toView:host];
  if (NSWidth(frame) <= 0 || NSHeight(frame) <= 0) return;
  NNCoreStagingView *staging = [[NNCoreStagingView alloc] initWithFrame:frame];
  staging.alphaValue = 0;
  staging.clipsToBounds = YES;
  objc_setAssociatedObject(tab, kStagingViewKey, staging, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  [page removeFromSuperview];
  page.frame = staging.bounds;
  page.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  page.hidden = NO;
  [staging addSubview:page];
  NSView *relative = referenceView.superview && referenceView.superview.superview == host ? referenceView.superview : nil;
  if (relative) [host addSubview:staging positioned:NSWindowBelow relativeTo:relative];
  else [host addSubview:staging positioned:NSWindowBelow relativeTo:nil];
  [CATransaction commit];
  __weak NNCoreTab *weakTab = tab;
  __weak NNCoreStagingView *weakStaging = staging;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
    NNCoreTab *t = weakTab;
    NNCoreStagingView *s = weakStaging;
    if (!t || !s || objc_getAssociatedObject(t, kStagingViewKey) != s) return;
    // A view that took the tab but hasn't been shown yet takes the page now, or it would show nothing later.
    [[NNCoreTabs viewForTab:t] attachStagedPageIfReady:YES];
    [NNCoreWebView unstageTab:t];
  });
}

+ (void)unstageTab:(NNCoreTab *)tab {
  if (!tab) return;
  NNCoreStagingView *staging = objc_getAssociatedObject(tab, kStagingViewKey);
  if (!staging) return;
  objc_setAssociatedObject(tab, kStagingViewKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  [staging removeFromSuperview];
}

- (void)attachStagedPageIfReady:(BOOL)force {
  if (!_tab) return;
  NSView *page = _tab.view;
  if (!page || page.superview == self) return;
  NNCoreStagingView *staging = objc_getAssociatedObject(_tab, kStagingViewKey);
  if (!staging || page.superview != staging) return;
  const BOOL ready = NSWidth(self.bounds) > 0 && NSHeight(self.bounds) > 0 && !self.isHiddenOrHasHiddenAncestor;
  if (!force && !ready) return;
  [CATransaction begin];
  [CATransaction setDisableActions:YES];
  // When moving within the same NSWindow, skip removeFromSuperview so AppKit doesn't detach
  // the window (viewWillMoveToWindow:nil -> WebContents::WasHidden) mid-load.
  if (page.window != self.window) [page removeFromSuperview];
  page.frame = self.bounds;
  // Keep the page unhidden when transitioning out of staging while the container is ready (prepare_to_show
  // unhides the container at alpha 0 right before show_pages sets visible = YES).
  page.hidden = force ? !self.paints : NO;
  [self addSubview:page];
  if (_devtoolsView && _devtoolsView.superview == self) {
    [_devtoolsView removeFromSuperview];
    [self addSubview:_devtoolsView positioned:NSWindowBelow relativeTo:page];
  }
  [NNCoreWebView unstageTab:_tab];
  [self layoutPage];
  [CATransaction commit];
}

- (void)prepareForImmediateActivation {
  if (_tab && [_tab respondsToSelector:@selector(setFrozen:)] && _tab.frozen) _tab.frozen = NO;
  if (!_visible && self.window && _tab && _tab.view.superview == self) {
    NSView *container = self.superview;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    if (container && container.hidden) {
      if (NSWidth(self.bounds) <= 0 || NSHeight(self.bounds) <= 0) {
        // Never-shown background tabs still have NSZeroRect until GPUI's next frame.
        // Pre-place at a visible sibling view's container frame (at alpha 0) so Chromium
        // fires WebContents::WasShown() at viewport size on the current vsync frame.
        for (NNCoreWebView *sibling in LiveViews()) {
          if (sibling != self && sibling.window == self.window && sibling.visible &&
              sibling.superview && NSWidth(sibling.bounds) > 0 && NSHeight(sibling.bounds) > 0 &&
              sibling.superview.superview == container.superview) {
            container.frame = sibling.superview.frame;
            self.frame = container.bounds;
            break;
          }
        }
      }
      if (NSWidth(self.bounds) > 0 && NSHeight(self.bounds) > 0) {
        container.alphaValue = 0;
        container.hidden = NO;
      }
    }
    if (_tab.view.hidden) _tab.view.hidden = NO;
    [CATransaction commit];
  }
}

- (void)tabActivatedByChrome:(BOOL)chromes {
  if (TraceVisibility()) NSLog(@"[nncore-vis] %@ chrome-activated tab=%d byChrome=%d", _transferKey, _tab ? (int)_tab.tabId : -1, chromes);
  if (_standalone) return;
  if (chromes) [self prepareForImmediateActivation];
  [self emit:@"tabStrip"
      payload:@{
        @"index" : @(MAX(_tabIndex, 0)),
        @"active" : @YES,
        @"pinned" : @(_pinned),
        @"activated" : @YES,
        @"byApp" : @(!chromes),
      }];
}

- (void)devToolsChanged:(NSView *)devToolsView {
  if (_devtoolsView && _devtoolsView != devToolsView && _devtoolsView.superview == self) [_devtoolsView removeFromSuperview];
  _devtoolsView = devToolsView;
  if (devToolsView && devToolsView.superview != self) {
    [devToolsView removeFromSuperview];
    NSView *page = _tab.view;
    if (page.superview == self) [self addSubview:devToolsView positioned:NSWindowBelow relativeTo:page];
    else [self addSubview:devToolsView];
  }
  [self layoutPage];
}

- (void)dropDevTools {
  if (_devtoolsView.superview == self) [_devtoolsView removeFromSuperview];
  _devtoolsView = nil;
}

// MARK: Layout and painting

- (void)setFrameSize:(NSSize)newSize {
  [super setFrameSize:newSize];
  [self attachStagedPageIfReady:NO];
  [self layoutPage];
}

- (void)viewDidUnhide {
  [super viewDidUnhide];
  [self attachStagedPageIfReady:NO];
}

- (void)layoutPage {
  NSView *page = _tab.view;
  if (!page || page.superview != self) return;
  if (_devtoolsView) {
    NSRect devtools = NSZeroRect, pageFrame = self.bounds;
    [_tab devToolsLayoutForSize:self.bounds.size devTools:&devtools page:&pageFrame];
    _devtoolsView.frame = devtools;
    page.frame = pageFrame;
  } else {
    page.frame = self.bounds;
  }
}

- (BOOL)paints {
  return _visible || _warm || _leaving;
}

- (void)applyPainting {
  [self attachStagedPageIfReady:NO];
  self.alphaValue = _visible || !(_warm || _leaving) ? 1 : 0;
  const BOOL shown = self.paints;
  for (NSView *sub in self.subviews) sub.hidden = !shown;
  if (TraceVisibility())
    NSLog(@"[nncore-vis] %@ paint visible=%d warm=%d tab=%d page=%@ inWindow=%ld hiddenAncestor=%d", _transferKey,
          _visible, _warm, _tab ? (int)_tab.tabId : -1, _tab.view.superview == self ? @"here" : @"elsewhere",
          (long)self.window.windowNumber, _tab.view.isHiddenOrHasHiddenAncestor);
}

- (void)setWarm:(BOOL)warm {
  if (_warm == warm) return;
  _warm = warm;
  [self schedulePainting];
}

// Whether the user sees `tab` (-seenByUser: both panes of a split are seen), for Chrome's automatic Picture in Picture
// and permission prompts, which would otherwise follow Chrome's strip: the app shows pages over its active tab (New Tab,
// another Space) and a split's other pane beside it (engine: nn_host_visibility.h). Shown at once; hidden once that held
// 300 ms (each change restarts the wait), so a switch settles first and a tab moving between views never reads as
// hidden.
+ (void)noteShown:(NNCoreTab *)tab {
  if (![tab respondsToSelector:@selector(noteShownByHost:)]) return;
  static NSMapTable<NNCoreTab *, NSNumber *> *changes = [NSMapTable weakToStrongObjectsMapTable];
  const NSUInteger change = [changes objectForKey:tab].unsignedIntegerValue + 1;
  [changes setObject:@(change) forKey:tab];
  NNCoreWebView *view = [NNCoreTabs viewForTab:tab];
  if (view.seenByUser) return [tab noteShownByHost:YES];
  __weak NNCoreTab *weakTab = tab;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    NNCoreTab *t = weakTab;
    if (!t || [changes objectForKey:t].unsignedIntegerValue != change) return;
    NNCoreWebView *now = [NNCoreTabs viewForTab:t];
    if (!now.seenByUser) [t noteShownByHost:NO];
  });
}

- (void)setVisible:(BOOL)visible {
  if (_visible == visible) return;
  _visible = visible;
  if (!visible) [self cancelFullScreenReturn];
  // Initial setup before the view is attached to a window or tab (bay_shell_page_new sets visible = NO)
  // shouldn't queue drainPainting or disturb a staged tab before show_pages runs.
  if (!_tab && !self.window) return;
  // A page the app stops showing leaves full screen, pointer lock and keyboard lock, as on a tab switch in Chrome: the
  // app can hide one without Chrome's tab strip changing (its New Tab page, another Space). A split pane that only
  // loses focus stays shown and keeps them.
  if (!visible && [_tab respondsToSelector:@selector(exitExclusiveAccess)]) [_tab exitExclusiveAccess];
  // A page painting already (warm, or just left the screen: its view shown, at alpha 0) shows with the rest of the
  // batch: Chrome has nothing to draw first. Deferred to the end of the turn, the next tab of a window a tab was torn
  // off from (kept warm through the drag, ContentCard) missed the commit the torn page's new window made meanwhile,
  // and the window showed an empty card for a few frames. By what's applied, not the warm prop, which the same batch
  // can clear first.
  if (visible && self.alphaValue < 1 && _tab.view.superview == self && !_tab.view.hidden) {
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    self.alphaValue = 1;
    [CATransaction commit];
  }
  [self attachStagedPageIfReady:NO];
  // When showing a page whose container is already hidden/transparent (prepared via prepare_to_show or
  // about to be placed on GPUI's next frame), unhide Chromium's WebContentsViewCocoa synchronously so
  // WebContents::WasShown() fires immediately instead of waiting for kCFRunLoopBeforeWaiting.
  if (visible && _tab && _tab.view.superview == self && _tab.view.hidden &&
      (self.alphaValue < 1 || (self.superview && (self.superview.hidden || self.superview.alphaValue < 1)))) {
    _leaving = NO;
    _leaveGeneration++;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [self applyPainting];
    [CATransaction commit];
  } else {
    [self schedulePainting];
  }
  [self userSightChanged];
}

// The one rule for "the user left this page", which automatic Picture in Picture and Chrome's reading of shown tabs
// follow: the app stopped showing it (a tab switch, its New Tab page, another Space), or its window left the user
// (covered, another app). The window's full-screen transitions never count (+[NNCoreWindowController userSees:]).
- (BOOL)seenByUser {
  return _visible && [NNCoreWindowController userSees:self.window];
}

- (void)userSightChanged {
  if (_tab) [NNCoreWebView noteShown:_tab];
  const BOOL seen = self.seenByUser;
  if (seen == _seenByUser) return;
  _seenByUser = seen;
  [self traceAutoPictureInPicture:seen ? @"app: the user sees the tab" : @"app: the user left the tab"];
  [self updateAutoPictureInPicture];
}

// BAY_TRACE_PIP: the app's view of the tab (its now-playing state, what the page says) and Chrome's auto PiP inputs.
- (void)traceAutoPictureInPicture:(NSString *)what {
  if (!TracingPictureInPicture() || ![_tab respondsToSelector:@selector(tracePictureInPicture:withInputs:)]) return;
  NSDictionary *np = _nowPlaying[_nowPlayingFrame ?: @""];
  [_tab tracePictureInPicture:[NSString stringWithFormat:@"%@ (%@): autoPictureInPicture=%d capturing=%d nowPlaying=%@ actions=%@",
                                                         what, _tab.url, _autoPictureInPicture, _capturing,
                                                         np[@"playbackState"] ?: @"none", JSONString(np[@"actions"] ?: @[])]
                   withInputs:YES];
  NNCoreTab *tab = _tab;
  [_tab evaluate:@"post('result', JSON.stringify({ documentPictureInPicture: 'documentPictureInPicture' in window, "
                  "window: !!window.documentPictureInPicture?.window, videoPip: !!document.pictureInPictureElement, "
                  "brands: navigator.userAgentData?.brands?.map((b) => b.brand + '/' + b.version), visibility: document.visibilityState }))"
      completion:^(NSString *json) { [tab tracePictureInPicture:[@"page: " stringByAppendingString:json ?: @"(no answer)"] withInputs:NO]; }];
}

// A tab switch arrives as one batch of view updates, and showing a page makes Chrome commit the Core Animation
// transaction there and then: the screen got the half-applied batch (the new page's first tiles over the old page,
// the old tab's toolbar) for a frame. The pages change once the batch is done, before the turn's transaction commits
// (Core Animation's commit observer runs at order 2000000): the ones leaving first, then the ones coming in. The
// visible and warm props both go through here, so a page going from warm to visible (a profile swipe) never hides.
- (void)schedulePainting {
  [PendingPainting() addObject:self];
  if (gPaintingScheduled) return;
  gPaintingScheduled = true;
  CFRunLoopObserverRef observer = CFRunLoopObserverCreateWithHandler(nil, kCFRunLoopBeforeWaiting, false, 0, ^(CFRunLoopObserverRef, CFRunLoopActivity) {
    [NNCoreWebView drainPainting];
  });
  CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
  CFRelease(observer);
}

+ (void)drainPainting {
  gPaintingScheduled = false;
  NSArray<NNCoreWebView *> *views = PendingPainting().allObjects;
  [PendingPainting() removeAllObjects];
  for (NNCoreWebView *view in views) {
    if (view->_visible) continue;
    [view leaveScreen];
    [view applyPainting];
  }
  for (NNCoreWebView *view in views)
    if (view->_visible) [view applyPainting];
}

// Hiding Chrome's view tells the page it's hidden, and Chrome drops its layers at once, on its own schedule: the page
// went blank (or kept a few tiles) for a frame before the app's switch to the next tab reached the screen. A page
// leaving the screen goes transparent with the rest of the switch and stays visible to Chrome a few frames more.
- (void)leaveScreen {
  const NSUInteger generation = ++_leaveGeneration;
  NSView *page = _tab.view;
  // Only a page on screen now (not one already hidden, nor a warm one, which keeps painting anyway).
  _leaving = !_visible && !_warm && page.superview == self && !page.hidden && self.alphaValue > 0;
  if (!_leaving) return;
  __weak NNCoreWebView *weakSelf = self;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kLeaveScreenDelay * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    NNCoreWebView *view = weakSelf;
    if (!view || view->_leaveGeneration != generation) return;
    view->_leaving = NO;
    [view schedulePainting];
  });
}

- (void)setFrozen:(BOOL)frozen {
  _frozen = frozen;
  if ([_tab respondsToSelector:@selector(setFrozen:)]) _tab.frozen = frozen;
}

- (void)setPageBackgroundColor:(NSColor *)color {
  _pageBackgroundColor = color;
  if ([_tab respondsToSelector:@selector(setPageBackgroundColor:)]) _tab.pageBackgroundColor = color;
}

// MARK: Events

- (void)emit:(NSString *)name payload:(NSDictionary *)payload {
  // Events reach JS in the order they happened: a held navigation report goes first.
  if (_navigationQueued && ![name isEqualToString:@"navigation"]) [self emitNavigation];
  if (_tab) NoteEvent(nncore_host::BrowserId(_tab), name, payload);
  [self.delegate webView:self event:name payload:payload];
}

+ (NSArray<NSDictionary<NSString *, id> *> *)devEventsForBrowser:(int)browserId {
  return RecentEvents()[@(browserId)] ?: @[];
}

+ (void)setDisplayMediaPicker:(BOOL)enabled {
  gDisplayMediaPicker = enabled;
}

+ (void)setBoosts:(NSArray<NSDictionary<NSString *, id> *> *)boosts {
  if ([NNCoreEngine respondsToSelector:@selector(setBoosts:)]) [NNCoreEngine setBoosts:boosts];
}

+ (void)setAutoPictureInPictureEnabled:(BOOL)enabled {
  if ([NNCoreEngine respondsToSelector:@selector(setAutoPictureInPicture:)]) [NNCoreEngine setAutoPictureInPicture:enabled];
}

+ (void)setSearchEngineName:(NSString *)name {
  gSearchEngineName = name.length ? [name copy] : @"Google";
}

+ (NSInteger)devWindowNumberForBrowser:(int)browserId {
  NNCoreTab *tab = nncore_host::TabWithBrowserId(browserId);
  NNCoreWebView *view = tab ? [NNCoreTabs viewForTab:tab] : nil;
  return view.window.windowNumber;
}

// Tests: a click into the page as the user's. As a mouse down does, its window becomes key (a test instance's key window
// is AppKit's as the app-active seam has it, NNCoreActivation.mm) and the page first responder, taking focus afresh
// even if it had it; Chrome's own focus path runs (GotFocus → OnWebContentsFocused → tabDidGainFocus:), and nothing is
// activated.
+ (BOOL)devFocusPageOfBrowser:(int)browserId {
#if DEBUG
  NNCoreTab *tab = nncore_host::TabWithBrowserId(browserId);
  NSWindow *window = tab.view.window;
  NSView *page = nil;
  for (NSMutableArray<NSView *> *queue = [NSMutableArray arrayWithObject:tab.view ?: [NSView new]]; queue.count && !page;) {
    NSView *v = queue.firstObject;
    [queue removeObjectAtIndex:0];
    if ([NSStringFromClass(v.class) isEqual:@"RenderWidgetHostViewCocoa"]) page = v;
    [queue addObjectsFromArray:v.subviews];
  }
  if (!window || !page) return NO;
  [window makeKeyWindow];
  [window makeFirstResponder:nil];
  return [window makeFirstResponder:page];
#else
  return NO;
#endif
}

- (void)emitNavigation {
  _navigationQueued = NO;
  if (!_tab) return;
  // The page script's colour (its <meta name="theme-color">, else the colour at the top of the page), as packages/cefPatches
  // reports it; Chrome's meta theme-color until the page script has said.
  NSString *theme = _pageTheme ?: ([_tab respondsToSelector:@selector(themeColor)] ? _tab.themeColor : nil);
  NSString *themeSource = _pageTheme ? _pageThemeSource : (theme ? @"meta" : nil);
  NSString *url = _tab.url ?: @"";
  // A renderer debug URL (chrome://crash, kill, hang…) never commits: Chrome runs it in the page's renderer and its
  // pending entry stays visible. As on CEF (the main frame's URL), the tab keeps the page it had, so a reload or the
  // restored session doesn't crash it again.
  if (IsRendererDebugURL(url)) url = _sentNavigation[@"url"] ?: @"";
  NSDictionary *navigation = @{
        @"url" : url,
        @"title" : ReportedTitle(_tab.title, url, _tab.loading),
        @"canGoBack" : @(_tab.canGoBack),
        @"canGoForward" : @(_tab.canGoForward),
        @"isLoading" : @(_tab.loading),
        @"networkAuthentication" : @([_networkAuthenticationURL isEqualToString:url]),
        @"themeColor" : theme ?: NSNull.null,
        @"themeColorSource" : themeSource ?: NSNull.null,
  };
  // The first load after a crash: CEF's dead main frame has no URL, so its first report there says none and the app
  // (ContentCard) takes the reload for a new page and drops the sad tab. The same here, before the real report.
  if (_crashed && _tab.loading) {
    _crashed = NO;
    NSMutableDictionary *gone = [navigation mutableCopy];
    gone[@"url"] = @"";
    _sentNavigation = gone;
    [self emit:@"navigation" payload:gone];
  }
  // As packages/cefPatches (NNClient): a report that changes nothing isn't sent.
  if ([navigation isEqualToDictionary:_sentNavigation]) return;
  // The app drops a tab's icon with its address. A regular tab's comes back from Chrome's store by page; a private
  // tab's is only here, so it is sent again once the new page is in.
  const BOOL isPrivate = nncore_host::IsIncognito(_profile);
  if (isPrivate && !SamePage(url, _sentNavigation[@"url"])) _lastFavicon = nil;
  _sentNavigation = navigation;
  [self emit:@"navigation" payload:navigation];
  if (isPrivate && !_lastFavicon && !_tab.loading) [self tabDidChangeFavicon:_tab];
}

// Title, URL, loading and history change together during a navigation: one report per run-loop turn.
- (void)queueNavigation {
  if (_navigationQueued) return;
  _navigationQueued = YES;
  __weak NNCoreWebView *weakSelf = self;
  dispatch_async(dispatch_get_main_queue(), ^{
    NNCoreWebView *view = weakSelf;
    if (view && view->_navigationQueued) [view emitNavigation];
  });
}

- (void)tabDidChangeTitle:(NNCoreTab *)tab {
  [self queueNavigation];
}

- (void)tabDidChangeURL:(NNCoreTab *)tab {
  [self queueNavigation];
}

- (void)tabDidChangeLoading:(NNCoreTab *)tab {
  // A page starting to load starts its blocked count again, as CEF's at each main-frame navigation request.
  if (tab.loading) [self resetBlocked:YES];
  [self queueNavigation];
}

- (void)resetBlocked:(BOOL)report {
  _blockedGeneration++;
  _blockedEmitQueued = NO;
  const BOOL had = _blockedCount || _lastBlocked;
  _blockedCount = 0;
  _lastBlocked = nil;
  if (report && had) [self emit:@"contentBlocked" payload:@{@"count" : @0, @"url" : @""}];
}

- (void)tabDidChangeNavigationState:(NNCoreTab *)tab {
  [self queueNavigation];
}

- (void)tabDidChangeThemeColor:(NNCoreTab *)tab {
  [self queueNavigation];
}

// The page script's colour was the last document's: Chrome's (the new page's meta theme-color) until the new document's
// script says, and none on a page it doesn't run in (an error page, chrome://). A page back from the back/forward cache
// says again as it shows (page_script.js, pageshow).
- (void)tabDidCommitDocument:(NNCoreTab *)tab {
  _networkAuthenticationURL = nil;
  [self cancelFullScreenReturn];
  _pageTheme = nil;
  _pageThemeSource = nil;
  [self queueNavigation];
}

// Load progress at most 10 times a second; its start and end at once (as packages/cefPatches's NNClient).
- (void)tabDidChangeProgress:(NNCoreTab *)tab {
  const double progress = tab.progress;
  const CFTimeInterval wait = _sentProgressAt + 0.1 - CACurrentMediaTime();
  if (progress <= 0.1 || progress >= 1 || wait <= 0) return [self sendProgress];
  if (_progressQueued) return;
  _progressQueued = YES;
  __weak NNCoreWebView *weakSelf = self;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(wait * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    NNCoreWebView *view = weakSelf;
    if (view && view->_progressQueued) [view sendProgress];
  });
}

- (void)sendProgress {
  _progressQueued = NO;
  if (!_tab || _tab.progress == _sentProgress) return;
  _sentProgress = _tab.progress;
  _sentProgressAt = CACurrentMediaTime();
  [self emit:@"progress" payload:@{@"progress" : @(_sentProgress)}];
}

// A browser page's link to an app page (bay:) opens in its tab as if typed: the app maps it (core/appUrls).
- (void)tab:(NNCoreTab *)tab didRequestAppURL:(NSString *)url userGesture:(BOOL)userGesture {
  [self emit:@"openWindow" payload:@{@"url" : url ?: @"", @"disposition" : @"current", @"userGesture" : @(userGesture)}];
}

- (void)tabDidChangeFavicon:(NNCoreTab *)tab {
  NSImage *image = tab.favicon;
  if (!image) return;
  // A private profile has no favicon store to look an address up in: the app gets the image itself, as from the
  // Windows and Linux host (TabObserver::Favicon), and nothing here keeps it past the session.
  NSString *url = nil;
  if (!nncore_host::IsIncognito(_profile) && [tab respondsToSelector:@selector(faviconURL)]) url = tab.faviconURL;
  if (url.length) [NNCoreFavicons noteImage:image forURL:url profile:_profile];
  else url = [NNCoreFavicons dataURLForImage:image];
  if (!url.length || [url isEqualToString:_lastFavicon]) return;
  _lastFavicon = url;
  [self emit:@"favicon" payload:@{@"url" : url, @"urls" : @[ url ]}];
}

- (void)tab:(NNCoreTab *)tab didFindMatches:(int)count active:(int)active final:(BOOL)final {
  [self emit:@"find" payload:@{@"count" : @(count), @"active" : @(active), @"final" : @(final)}];
}

// The page script's messages from every frame (packages/cefPatches/helper/page_script.js; NNClient::OnPageMessage on CEF).
// The page runs it in its own world, so every field is untrusted.
- (void)tab:(NNCoreTab *)tab didReceivePageMessage:(NSString *)kind json:(NSString *)json frame:(NSString *)frameId main:(BOOL)main {
  id data = JSONValue(json);
  NSDictionary *dict = [data isKindOfClass:NSDictionary.class] ? data : nil;
  frameId = frameId ?: @"";
  if ([kind isEqualToString:@"hello"]) {
    // A new main document: the old page's media and now-playing went with it (CEF's OnLoadStart).
    if (main) [self resetPageMedia];
    // A real document committed (not a new tab's initial about:blank): the app's request didn't become a download.
    if (main && ![(Text(dict, @"url", 8192) ?: @"about:") hasPrefix:@"about:"]) _requestedURL = nil;
    // The frame's settings, as CEF's NNClient answers hello: autoplay blocked for the top page's site.
    NSString *frameURL = Text(dict, @"url", 8192) ?: tab.url;
    // A hint from the injected document-start script can only reveal the system
    // settings button. No renderer-provided address is opened for sign-in.
    if (main && [dict[@"networkAuthentication"] isEqual:@YES] &&
        [frameURL hasPrefix:@"http://"] && [frameURL isEqualToString:tab.url]) {
      _networkAuthenticationURL = [frameURL copy];
      [self queueNavigation];
    }
    NSString *origin = OriginOf(main ? frameURL : tab.url);
    // The content blocker's cosmetic filters for the new document: its site's sheet now, its scriptlets in its main
    // world, and generic hiding for the classes and ids the page script then reports ("cosmetic").
    const BOOL paused = [tab respondsToSelector:@selector(blockingPaused)] && tab.blockingPaused;
    NSDictionary *cosmetic = paused ? nil : nncore_host::ContentBlockerCosmetics(frameURL ?: @"", (main ? frameURL : tab.url) ?: @"");
    if (cosmetic[@"css"] && frameId.length && [tab respondsToSelector:@selector(insertUserStyle:frame:origin:)])
      [tab insertUserStyle:cosmetic[@"css"] frame:frameId origin:frameURL];
    if (cosmetic[@"script"] && frameId.length) [tab executeJavaScript:cosmetic[@"script"] frame:frameId];
    const BOOL genericHiding = [cosmetic[@"generic"] boolValue] && [tab respondsToSelector:@selector(insertUserStyle:frame:origin:)];
    __weak NNCoreWebView *weakSelf = self;
    void (^answer)(BOOL) = ^(BOOL blockAutoplay) {
      NSMutableDictionary *config = [NSMutableDictionary dictionary];
      if (blockAutoplay) config[@"blockAutoplay"] = @YES;
      if (genericHiding) config[@"cosmetic"] = @YES;
      if ([cosmetic[@"procedural"] count]) config[@"procedural"] = cosmetic[@"procedural"];
      // The app's screen-share picker, when the engine can grant the picked source to getUserMedia (CEF's
      // site::AllowDesktopCapture).
      if (gDisplayMediaPicker && [NNCoreEngine respondsToSelector:@selector(allowDesktopCapture:tab:frame:origin:)])
        config[@"displayMediaPicker"] = @YES;
      [weakSelf callFrame:frameId kind:@"config" json:JSONString(config)];
    };
    if (origin && [origin hasPrefix:@"http"]) {
      NSString *profile = _profile ?: @"";
      NSString *cacheProfile = nncore_host::IsIncognito(profile) ? @"" : profile;
      NSString *cacheKey = [NSString stringWithFormat:@"%@\n%@", cacheProfile, origin];
      NSMutableDictionary<NSString *, NSNumber *> *cache = AutoplayBlockCache();
      if (NSNumber *cached = cache[cacheKey]) {
        answer(cached.boolValue);
      } else {
        [NNCoreServices call:@"nn_site_settings_get" profile:profile
                        args:@{@"origin" : origin, @"type" : @"autoplay"}
                  completion:^(NSDictionary *result) {
          NSDictionary *settings = [result[@"settings"] isKindOfClass:NSDictionary.class] ? result[@"settings"] : @{};
          NSDictionary *autoplay = [settings[@"autoplay"] isKindOfClass:NSDictionary.class] ? settings[@"autoplay"] : nil;
          const BOOL blocked = [autoplay[@"value"] isEqual:@"block"];
          if (!result[@"error"]) {
            if (cache.count >= 256) [cache removeAllObjects];
            cache[cacheKey] = @(blocked);
          }
          answer(blocked);
        }];
      }
    } else {
      answer(NO);
    }
  } else if ([kind isEqualToString:@"cosmetic"] && dict && frameId.length) {
    if ([tab respondsToSelector:@selector(blockingPaused)] && tab.blockingPaused) return;
    // Classes and ids new in a frame's document (page_script.js › Content blocker): the generic rules that hide them.
    NSString *frameURL = Text(dict, @"url", 8192);
    if (frameURL.length && [tab respondsToSelector:@selector(insertUserStyle:frame:origin:)]) {
      NSString *css = nncore_host::ContentBlockerGenericStyle(frameURL, (main ? frameURL : tab.url) ?: @"",
                                                              Names(dict, @"classes", 4000), Names(dict, @"ids", 4000));
      if (css) [tab insertUserStyle:css frame:frameId origin:frameURL];
    }
  } else if ([kind isEqualToString:@"selection"] && main) {
    [self emit:@"pageMessage" payload:@{@"kind" : @"selection", @"data" : SelectionState(dict) ?: NSNull.null}];
  } else if ([kind isEqualToString:@"peekLink"]) {
    [self openLinkInPeek:Field<NSString>(dict, @"url")];
  } else if ([kind isEqualToString:@"splitLink"]) {
    // Alt+Shift-click on a link (page_script.js); the app opens it in a split.
    NSString *url = Field<NSString>(dict, @"url");
    if ([url hasPrefix:@"https://"] || [url hasPrefix:@"http://"]) [self emit:@"splitLink" payload:@{@"url" : url}];
  } else if ([kind isEqualToString:@"linkPreview"] && main) {
    // A link held under the pointer with Shift (page_script.js › Link previews).
    [self emit:@"pageMessage" payload:@{@"kind" : @"linkPreview", @"data" : LinkPreviewState(dict) ?: NSNull.null}];
  } else if ([kind isEqualToString:@"devMode"] && main && dict) {
    // Developer Mode's inspector, which the app put in the page (bay-app scripts/inspectorScript.ts).
    [self emit:@"pageMessage" payload:@{@"kind" : @"devMode", @"data" : dict}];
  } else if (([kind isEqualToString:@"reading"] || [kind isEqualToString:@"pageInteractions"]) && main && dict) {
    [self emit:@"pageMessage" payload:@{@"kind" : kind, @"data" : dict}];
  } else if (([kind isEqualToString:@"capture"] || [kind isEqualToString:@"captureGesture"]) && main && dict) {
    // Capture's selection, which the app put in the page (bay-runtime capture), and ⌘⇧ with a drag
    // starting it (page_script.js › Capture).
    [self emit:@"pageMessage" payload:@{@"kind" : kind, @"data" : dict}];
  } else if ([kind isEqualToString:@"boost"] && main && dict) {
    // Boosts' element picker, which the app put in the page (bay-runtime assets/pickerScript.ts).
    [self emit:@"pageMessage" payload:@{@"kind" : @"boost", @"data" : dict}];
  } else if ([kind isEqualToString:@"scroll"] && main) {
    // The page's scroll direction, for the toolbar that hides while scrolling (page_script.js › Scroll direction).
    NSString *state = Text(dict, @"state", 8);
    if ([@[ @"down", @"up", @"top" ] containsObject:state ?: @""])
      [self emit:@"pageMessage" payload:@{@"kind" : @"scroll", @"data" : @{@"state" : state}}];
  } else if ([kind isEqualToString:@"httpForbidden"] && main && dict) {
    // A hint for a user action only. Never navigate to an address supplied by a script.
    NSString *url = tab.url;
    if (url.length && [url isEqualToString:Text(dict, @"url", 8192)])
      [self emit:@"httpForbidden" payload:@{@"url" : url}];
  } else if ([kind isEqualToString:@"drm"] && dict) {
    // Protected video Chromium can't play (page_script.js › Protected video): the app offers WebKit.
    [self emit:@"pageMessage" payload:@{@"kind" : @"drm", @"data" : @{@"keySystem" : Text(dict, @"keySystem", 64) ?: @"", @"main" : @(main)}}];
  } else if ([kind isEqualToString:@"media"] && dict) {
    NSString *mediaFrame = Text(dict, @"frame", 64);
    if (!mediaFrame) return;
    if (!_mediaFrames) _mediaFrames = [NSMutableDictionary dictionary];
    NSString *key = [NSString stringWithFormat:@"%@:%@", frameId, mediaFrame];
    if (_mediaFrames.count >= 256 && !_mediaFrames[key]) return;
    _mediaFrames[key] = @(Flag(dict, @"playing"));
    [self emitMedia];
  } else if ([kind isEqualToString:@"nowPlaying"]) {
    if (!_nowPlaying) _nowPlaying = [NSMutableDictionary dictionary];
    if (dict) _nowPlaying[frameId] = NowPlayingState(dict);
    else [_nowPlaying removeObjectForKey:frameId];
    _nowPlayingFrame = dict ? frameId : _nowPlaying.allKeys.firstObject;
    for (NSString *f in _nowPlaying)
      if ([_nowPlaying[f][@"playbackState"] isEqual:@"playing"]) _nowPlayingFrame = f;
    NSMutableDictionary *state = [_nowPlaying[_nowPlayingFrame ?: @""] mutableCopy];
    [state removeObjectForKey:@"frame"];
    [self emit:@"nowPlaying" payload:@{@"state" : state ?: NSNull.null}];
  } else if ([kind isEqualToString:@"theme"]) {
    if (!main || !dict) return;
    NSString *color = [dict[@"color"] isKindOfClass:NSString.class] ? Text(dict, @"color", 64) : nil;
    NSString *source = [dict[@"source"] isKindOfClass:NSString.class] ? Text(dict, @"source", 32) : nil;
    _pageTheme = color;
    _pageThemeSource = source;
    [self queueNavigation];
  } else if ([kind isEqualToString:@"pinch"] && main && dict) {
    double scale;
    if (!Finite(dict, @"scale", &scale) || scale <= 0) return;
    _pinchScale = MIN(scale, 100);
    [self emitZoom];
  } else if ([kind isEqualToString:@"pipTrace"]) {
    if (TracingPictureInPicture() && [_tab respondsToSelector:@selector(tracePictureInPicture:withInputs:)])
      [_tab tracePictureInPicture:[NSString stringWithFormat:@"page (%@): %@", main ? @"main frame" : @"subframe", JSONString(dict ?: @{})]
                       withInputs:NO];
  } else if ([kind isEqualToString:@"pip"] && dict) {
    NSNumber *active = [dict[@"active"] isKindOfClass:NSNumber.class] ? dict[@"active"] : nil;
    NSString *pipKind = [dict[@"kind"] isEqual:@"document"] ? @"document" : @"video";
    if (!active) return;
    _inPictureInPicture = active.boolValue;
    if (!_inPictureInPicture && !_returnWindow) _autoPictureInPictureActive = NO;
    [self emit:@"pictureInPicture" payload:@{@"kind" : pipKind, @"active" : active}];
    // Chrome's video window, styled and handled as on CEF (NNCorePictureInPicture).
    if ([pipKind isEqual:@"video"]) nncore_pip::VideoChanged(self, [NSURL URLWithString:tab.url ?: @""].host ?: @"", frameId, active.boolValue);
  } else if ([kind isEqualToString:@"pipState"] && dict) {
    nncore_pip::StateChanged(self, frameId, PictureInPictureState(dict));
  } else if ([kind isEqualToString:@"notification"] && dict) {
    NSString *nid = Text(dict, @"id", 128);
    NSString *origin = OriginOf(tab.url);
    if (!nid.length || !Text(dict, @"title", 1024) || !origin) return;
    if (!_notificationFrames || _notificationFrames.count > 500) _notificationFrames = [NSMutableDictionary dictionary];
    _notificationFrames[nid] = frameId;
    [self emit:@"notification"
        payload:@{
          @"id" : nid,
          @"title" : Text(dict, @"title", 1024),
          @"body" : Text(dict, @"body", 4096) ?: @"",
          @"icon" : Text(dict, @"icon", 1 << 20) ?: NSNull.null,
          @"tag" : Text(dict, @"tag", 1024) ?: @"",
          @"silent" : @(Flag(dict, @"silent")),
          @"requireInteraction" : @(Flag(dict, @"requireInteraction")),
          @"origin" : origin,
          @"browserId" : @(nncore_host::BrowserId(tab)),
          @"isMainFrame" : @(main),
        }];
  } else if ([kind isEqualToString:@"notificationClose"] && dict) {
    NSString *nid = Text(dict, @"id", 128);
    if (!nid.length) return;
    [_notificationFrames removeObjectForKey:nid];
    [self emit:@"notificationClose" payload:@{@"id" : nid}];
  } else if ([kind isEqualToString:@"displayMedia"] && dict) {
    double pageId;
    if (!Finite(dict, @"id", &pageId) || pageId < 1 || pageId > INT_MAX || pageId != floor(pageId)) return;
    if (!_displayRequests) _displayRequests = [NSMutableDictionary dictionary];
    if (_displayRequests.count >= 16) return;
    NSString *requestId = NSUUID.UUID.UUIDString;
    _displayRequests[requestId] = @{@"frame" : frameId, @"id" : @((int)pageId), @"audio" : @(Flag(dict, @"audio"))};
    [self emit:@"displayMediaRequest"
        payload:@{@"id" : requestId, @"origin" : OriginOf(tab.url) ?: @"", @"audio" : @(Flag(dict, @"audio")), @"sources" : NNCoreHost.displayMediaSources}];
  }
}

// Engines without per-frame messages: main-frame posts only.
- (void)tab:(NNCoreTab *)tab didReceivePageMessage:(NSString *)kind json:(NSString *)json {
  [self tab:tab didReceivePageMessage:kind json:json frame:@"" main:YES];
}

- (void)callFrame:(NSString *)frameId kind:(NSString *)kind json:(NSString *)json {
  if (frameId.length && [_tab respondsToSelector:@selector(callFrame:kind:json:)]) [_tab callFrame:frameId kind:kind json:json];
  else if ([_tab respondsToSelector:@selector(callPage:json:)]) [_tab callPage:kind json:json];
}

- (void)emitMedia {
  BOOL playing = NO;
  for (NSNumber *p in _mediaFrames.allValues) playing |= p.boolValue;
  // As packages/cefPatches's EmitMedia: playing is the page script's (a muted tab's video still "plays"; Chrome's audibility
  // lags a pause by its hold time), muted is Chrome's own state.
  const BOOL muted = [_tab respondsToSelector:@selector(muted)] ? _tab.muted : _muted;
  [self emit:@"media" payload:@{@"playing" : @(playing), @"muted" : @(muted)}];
}

- (void)emitZoom {
  const double zoom = [_tab respondsToSelector:@selector(zoomFactor)] ? _tab.zoomFactor : 1;
  [self emit:@"zoom"
      payload:@{
        @"zoom" : @(round(zoom * 100) / 100),
        @"host" : [NSURL URLWithString:_tab.url ?: @""].host.lowercaseString ?: @"",
        @"isDefault" : @(fabs(zoom - 1) < 0.001),
        @"pinchScale" : @(_pinchScale ?: 1),
      }];
}

- (void)tabDidChangeZoom:(NNCoreTab *)tab {
  [self emitZoom];
}

- (void)tabDidChangeSecurity:(NNCoreTab *)tab {
  if (NSDictionary *info = tab.securityInfo) [self emit:@"security" payload:info];
}

- (void)tabWillClose:(NNCoreTab *)tab {
  if (_closing || tab != _tab) return;
  [self detach];
  [self emit:@"windowClose" payload:@{}];
}

// The page's media state starts again (a new main document, a crash), as packages/cefPatches's OnLoadStart and
// OnRenderProcessTerminated: nothing plays and nothing is now playing until the page says so.
- (void)resetPageMedia {
  const BOOL hadMedia = _mediaFrames.count > 0, hadNowPlaying = _nowPlaying.count > 0;
  [_mediaFrames removeAllObjects];
  [_nowPlaying removeAllObjects];
  _nowPlayingFrame = nil;
  if (hadMedia) [self emitMedia];
  if (hadNowPlaying) [self emit:@"nowPlaying" payload:@{@"state" : NSNull.null}];
}

- (void)tab:(NNCoreTab *)tab rendererGone:(NSString *)status code:(int)code {
  [self tab:tab rendererGone:status code:code retryURL:@""];
}

- (void)tab:(NNCoreTab *)tab rendererGone:(NSString *)status code:(int)code retryURL:(NSString *)url {
  _crashed = YES;
  [self cancelFullScreenReturn];
  [self resetPageMedia];
  [self emit:@"crashed" payload:@{@"status" : @(code), @"reason" : status ?: @"unknown", @"code" : @(code), @"retryUrl" : url ?: @""}];
}

- (void)tab:(NNCoreTab *)tab didFailLoad:(NSString *)url code:(int)code description:(NSString *)text {
  // ERR_BLOCKED_BY_CLIENT from Bay's blocker, not an extension's: the app covers the error page with its own.
  const BOOL blockedPage = code == -20 && url && nncore_host::ContentBlockerBlocksPage(url);
  [self emit:@"loadError" payload:@{@"url" : url ?: @"", @"code" : @(code), @"text" : text ?: @"", @"blockedPage" : @(blockedPage)}];
}

- (void)tab:(NNCoreTab *)tab didChangeStatusText:(NSString *)text {
  [self emit:@"status" payload:@{@"text" : text ?: @""}];
}

- (void)openLinkInPeek:(NSString *)url {
  if (![url hasPrefix:@"https://"] && ![url hasPrefix:@"http://"]) return;
  NSMutableDictionary *payload = [@{@"url" : url, @"explicit" : @YES} mutableCopy];
  payload[@"point"] = [self pointerPoint];
  [self emit:@"peekLink" payload:payload];
}

- (void)tab:(NNCoreTab *)tab wantsPeekOfURL:(NSString *)url {
  NSMutableDictionary *payload = [@{@"url" : url ?: @""} mutableCopy];
  payload[@"point"] = [self pointerPoint];
  [self emit:@"peekLink" payload:payload];
}

// Where the pointer is, when over the page: in the window's content, from its top left (as JS measures in the window),
// for a peek to open out of the link just clicked. nil off the page.
- (NSDictionary *)pointerPoint {
  NSView *content = self.window.contentView;
  if (!content) return nil;
  NSPoint inWindow = self.window.mouseLocationOutsideOfEventStream;
  if (!NSPointInRect([self convertPoint:inWindow fromView:nil], self.bounds)) return nil;
  NSPoint p = [content convertPoint:inWindow fromView:nil];
  return @{@"x" : @(p.x), @"y" : @(content.isFlipped ? p.y : NSHeight(content.bounds) - p.y)};
}

- (void)tabDidGainFocus:(NNCoreTab *)tab {
  [self emit:@"focus" payload:@{}];
}

- (void)tabDidChangeAudio:(NNCoreTab *)tab {
  [self emitMedia];
}

// MARK: Commands

- (void)loadURL:(NSString *)url {
  [self loadURL:url userInitiated:NO];
}

- (void)loadURL:(NSString *)url userInitiated:(BOOL)userInitiated {
  if (!url.length) return;
  NSString *transferred = _transferredURL;
  _transferredURL = nil;
  NSString *creating = _creatingURL;
  _creatingURL = nil;
  if (_tab && SamePage(url, transferred)) return;
  // Only the page's own first request, which follows the view's creation at once.
  if ((_tab || _creating) && [url isEqualToString:creating] && CACurrentMediaTime() - _creatingAt < 2) return;
  if (_tab) return [self loadNow:url userInitiated:userInitiated];
  _pendingURL = url;
  _pendingUserInitiated = userInitiated;
  if (self.window) [self ensureTab];
}

- (void)loadNow:(NSString *)url userInitiated:(BOOL)userInitiated {
  if ([self skipsNavigationDownload:url userInitiated:userInitiated]) return;
  if ([_tab respondsToSelector:@selector(loadURL:userInitiated:)]) [_tab loadURL:url userInitiated:userInitiated];
  else [_tab loadURL:url];
  [self focusAfterLoad];
}

// The page on screen takes keyboard focus after a load the app asked for, as on CEF (LoadURL and a new browser's
// first navigation call OnSetFocus(FOCUS_SOURCE_NAVIGATION), which NNClient allows only for a visible view): typing
// goes to the page, and Chrome's page focus (autofill on a click, find…) holds in a window that isn't key.
- (void)focusAfterLoad {
  if (!_suppressFocusAfterLoad && _visible && _tab) [self focusPage];
}

// A restored or reopened tab whose first page was a download stays empty instead of downloading it again (CEF's
// OnBeforeBrowse); the user asking for it again downloads it. Notes the request otherwise.
- (BOOL)skipsNavigationDownload:(NSString *)url userInitiated:(BOOL)userInitiated {
  const BOOL first = !_loadedOnce;
  _loadedOnce = YES;
  _pendingUserInitiated = NO;
  if (first && !userInitiated && nncore_host::WasNavigationDownload(url, _profile)) {
    // After the tab it opens instead is attached (a new view's tab is made right after this).
    __weak NNCoreWebView *weakSelf = self;
    NSDictionary *payload = @{@"url" : url ?: @"", @"committedUrl" : @"", @"skipped" : @YES};
    dispatch_async(dispatch_get_main_queue(), ^{ [weakSelf emit:@"downloadNavigation" payload:payload]; });
    return YES;
  }
  _requestedURL = url;
  return NO;
}

- (void)loadOpenedURL:(NSInteger)openedId url:(NSString *)url {
  // NNCore never keeps navigations for later ("open:<id>" is CEF's): load the URL.
  [self loadURL:url userInitiated:NO];
}

- (void)goBack {
  [_tab goBack];
}

- (void)goForward {
  [_tab goForward];
}

- (void)goToHistoryOffset:(NSInteger)offset {
  if ([_tab respondsToSelector:@selector(goToOffset:)]) [_tab goToOffset:(int)offset];
  else if (offset == -1) [_tab goBack];
  else if (offset == 1) [_tab goForward];
}

- (void)reload {
  [_tab reload];
}

- (void)reloadIgnoringCache {
  if ([_tab respondsToSelector:@selector(reloadIgnoringCache)]) [_tab reloadIgnoringCache];
  else [_tab reload];
}

- (void)stopLoading {
  [_tab stop];
}

- (void)focusPage {
  [_tab focus];
}

- (void)setMuted:(BOOL)muted {
  _muted = muted;
  if ([_tab respondsToSelector:@selector(setMuted:)]) _tab.muted = muted;
}

- (NSNumber *)blockingRepairForOrigin:(NSString *)origin pause:(NSNumber *)pause {
  if (![_tab respondsToSelector:@selector(blockingRepairForOrigin:pause:)]) return nil;
  return [_tab blockingRepairForOrigin:origin pause:pause];
}

- (void)setBoostStyle:(NSString *)css {
  _boostStyle = css.copy;
  if ([_tab respondsToSelector:@selector(setBoostStyle:)]) [_tab setBoostStyle:css];
}

- (void)setPeekLinks:(BOOL)peekLinks {
  _peekLinks = peekLinks;
  if ([_tab respondsToSelector:@selector(setPeeksLinks:)]) _tab.peeksLinks = peekLinks;
}

- (void)setZoomFactor:(double)factor {
  if ([_tab respondsToSelector:@selector(setZoomFactor:)]) _tab.zoomFactor = factor;
}

- (void)zoomStep:(NSInteger)direction {
  if ([_tab respondsToSelector:@selector(zoomStep:)]) [_tab zoomStep:(int)direction];
}

- (void)find:(NSString *)text forward:(BOOL)forward findNext:(BOOL)findNext {
  [_tab find:text forward:forward];
}

- (void)stopFinding:(BOOL)clearSelection {
  [_tab stopFinding];
}

- (void)print {
  [self runChromeCommand:35003];  // IDC_PRINT
}

- (void)runChromeCommand:(int)command {
  if ([_tab respondsToSelector:@selector(executeChromeCommand:)]) [_tab executeChromeCommand:command];
}

- (void)showDevTools {
  [_tab showDevTools];
}

- (void)showDevToolsPanel:(NSString *)panel {
  // As packages/cefPatches's: Chrome's own commands, so a second ⌥⌘I closes DevTools and ⌥⌘J/⌥⌘C open their panel.
  const int command = [panel isEqualToString:@"console"]   ? 40005  // IDC_DEV_TOOLS_CONSOLE
                      : [panel isEqualToString:@"inspect"] ? 40023  // IDC_DEV_TOOLS_INSPECT
                      : [panel isEqualToString:@"toggle"]  ? 40237  // IDC_DEV_TOOLS_TOGGLE
                                                           : 0;
  if (command && [_tab respondsToSelector:@selector(executeChromeCommand:)]) [self runChromeCommand:command];
  else [_tab showDevTools];
}

- (void)runPageCommand:(NSString *)name {
  const int command = [name isEqualToString:@"savePage"]        ? 35004   // IDC_SAVE_PAGE
                      : [name isEqualToString:@"systemPrint"]   ? 35007   // IDC_BASIC_PRINT
                      : [name isEqualToString:@"caretBrowsing"] ? 40260   // IDC_CARET_BROWSING_TOGGLE
                                                                : 0;
  if (command) [self runChromeCommand:command];
}

- (void)executeJavaScript:(NSString *)code {
  if ([_tab respondsToSelector:@selector(executeJavaScript:)]) [_tab executeJavaScript:code];
}

- (void)evaluate:(NSString *)code completion:(void (^)(NSString *))completion {
  if (![_tab respondsToSelector:@selector(evaluate:completion:)]) return completion(nil);
  [_tab evaluate:code completion:completion];
}

// The page as painted (packages/cefPatches's capturePicture, for the dragged tab's picture): a JPEG of the viewport and the
// view's frame in its window from the top-left; nil after a second (a hung or unpainted page).
- (void)capturePicture:(double)scale completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  NSWindow *window = self.window;
  if (!_tab || !window || self.hidden) return completion(nil);
  NSRect inWindow = [self convertRect:self.bounds toView:nil];
  CGFloat top = NSHeight(window.contentView.frame);
  NSArray *frame = @[ @(NSMinX(inWindow)), @(top - NSMaxY(inWindow)), @(NSWidth(inWindow)), @(NSHeight(inWindow)) ];
  if ([_tab respondsToSelector:@selector(capturePagePicture:completion:)]) {
    [_tab capturePagePicture:scale completion:^(NSString *data) {
      completion(data ? @{@"data" : data, @"frame" : frame} : nil);
    }];
    return;
  }
  // Older engines only offer a full-size DevTools screenshot.
  if (![_tab respondsToSelector:@selector(devToolsCall:params:completion:)]) return completion(nil);
  __block BOOL answered = NO;
  void (^answer)(NSDictionary *) = ^(NSDictionary *result) {
    if (answered) return;
    answered = YES;
    completion(result);
  };
  NSDictionary *params = @{@"format" : @"jpeg", @"quality" : @(scale < 0.5 ? 55 : 75), @"optimizeForSpeed" : @YES};
  void (^done)(NSDictionary *, NSString *) = ^(NSDictionary *shot, NSString *error) {
    NSString *data = shot[@"data"];
    answer([data isKindOfClass:NSString.class] ? @{@"data" : data, @"frame" : frame} : nil);
  };
  // With a deadline the engine forgets the call (and detaches its DevTools client): a hung page keeps Chrome's hang
  // reporting, which ignores pages a debugger is attached to.
  SEL timed = NSSelectorFromString(@"devToolsCall:params:timeout:completion:");
  if ([_tab respondsToSelector:timed])
    ((void (*)(id, SEL, NSString *, NSDictionary *, NSTimeInterval, id))objc_msgSend)(_tab, timed, @"Page.captureScreenshot", params, 1.0, done);
  else
    [_tab devToolsCall:@"Page.captureScreenshot" params:params completion:done];
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{ answer(nil); });
}

// The page's viewport as a lossless PNG at its device scale, for Developer Mode's screenshot (base64); nil after 3 s.
- (void)captureScreenshot:(void (^)(NSString *))completion {
  SEL timed = NSSelectorFromString(@"devToolsCall:params:timeout:completion:");
  if (!_tab || !self.window || self.hidden || ![_tab respondsToSelector:timed]) return completion(nil);
  void (^done)(NSDictionary *, NSString *) = ^(NSDictionary *shot, NSString *error) {
    NSString *data = shot[@"data"];
    completion([data isKindOfClass:NSString.class] ? data : nil);
  };
  ((void (*)(id, SEL, NSString *, NSDictionary *, NSTimeInterval, id))objc_msgSend)(_tab, timed, @"Page.captureScreenshot", @{@"format" : @"png"}, 3.0, done);
}

// A capture's PNG, written off the main thread to the temporary folder's Bay Captures (a day's worth kept): its path
// and size in pixels, on the main thread; nil when it isn't an image.
static void SaveCapture(NSString *base64, void (^completion)(NSDictionary *)) {
  dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
    NSData *png = [[NSData alloc] initWithBase64EncodedString:base64 options:0];
    NSBitmapImageRep *rep = png ? [NSBitmapImageRep imageRepWithData:png] : nil;
    NSFileManager *files = NSFileManager.defaultManager;
    NSURL *dir = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:@"Bay Captures"] isDirectory:YES];
    [files createDirectoryAtURL:dir withIntermediateDirectories:YES attributes:nil error:nil];
    NSDate *dayAgo = [NSDate dateWithTimeIntervalSinceNow:-86400];
    for (NSURL *old in [files contentsOfDirectoryAtURL:dir includingPropertiesForKeys:@[ NSURLContentModificationDateKey ] options:0 error:nil]) {
      NSDate *modified = nil;
      [old getResourceValue:&modified forKey:NSURLContentModificationDateKey error:nil];
      if (modified && [modified compare:dayAgo] == NSOrderedAscending) [files removeItemAtURL:old error:nil];
    }
    NSURL *file = [dir URLByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:@"png"]];
    NSDictionary *result = rep && rep.pixelsWide > 0 && [png writeToURL:file atomically:YES]
                               ? @{@"path" : file.path, @"width" : @(rep.pixelsWide), @"height" : @(rep.pixelsHigh)}
                               : nil;
    dispatch_async(dispatch_get_main_queue(), ^{ completion(result); });
  });
}

// Capture (bay-runtime capture): `clip` (x, y, width, height in CSS px from the document's top-left; past
// the viewport with `beyond`), else the whole page with `fullPage`, else the viewport. A PNG at the page's pixels
// (`pixelRatio`, the screen's times the zoom), scaled down past what Chrome can paint in one go. Its file, nil after 20 s.
- (void)captureImage:(NSDictionary<NSString *, id> *)options completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  SEL timed = NSSelectorFromString(@"devToolsCall:params:timeout:completion:");
  if (!_tab || !self.window || self.hidden || ![_tab respondsToSelector:timed]) return completion(nil);
  NNCoreTab *tab = _tab;
  void (^call)(NSString *, NSDictionary *, NSTimeInterval, void (^)(NSDictionary *, NSString *)) =
      ^(NSString *method, NSDictionary *params, NSTimeInterval timeout, void (^done)(NSDictionary *, NSString *)) {
        ((void (*)(id, SEL, NSString *, NSDictionary *, NSTimeInterval, id))objc_msgSend)(tab, timed, method, params, timeout, done);
      };
  const double pixelRatio = MAX(1.0, [options[@"pixelRatio"] isKindOfClass:NSNumber.class] ? [options[@"pixelRatio"] doubleValue] : 2.0);
  void (^shoot)(NSDictionary *, BOOL) = ^(NSDictionary *clip, BOOL beyond) {
    NSMutableDictionary *params = [@{@"format" : @"png"} mutableCopy];
    if (clip) {
      const double width = [clip[@"width"] doubleValue], height = [clip[@"height"] doubleValue];
      if (!(width >= 1 && height >= 1)) return completion(nil);
      // Chrome paints at most a GPU texture's side (16384 px) in one go.
      const double scale = MIN(1.0, 16000.0 / (MAX(width, height) * pixelRatio));
      params[@"clip"] = @{@"x" : clip[@"x"] ?: @0, @"y" : clip[@"y"] ?: @0, @"width" : @(width), @"height" : @(height), @"scale" : @(scale)};
      if (beyond) params[@"captureBeyondViewport"] = @YES;
    }
    call(@"Page.captureScreenshot", params, 20.0, ^(NSDictionary *shot, NSString *error) {
      NSString *data = shot[@"data"];
      if ([data isKindOfClass:NSString.class] && data.length) SaveCapture(data, completion);
      else completion(nil);
    });
  };
  NSArray *clip = [options[@"clip"] isKindOfClass:NSArray.class] ? options[@"clip"] : nil;
  if (clip.count == 4) {
    for (id n in clip)
      if (![n isKindOfClass:NSNumber.class]) return completion(nil);
    return shoot(@{@"x" : clip[0], @"y" : clip[1], @"width" : clip[2], @"height" : clip[3]}, [options[@"beyond"] boolValue]);
  }
  if (![options[@"fullPage"] boolValue]) return shoot(nil, NO);
  call(@"Page.getLayoutMetrics", @{}, 3.0, ^(NSDictionary *metrics, NSString *error) {
    NSDictionary *size = [metrics[@"cssContentSize"] isKindOfClass:NSDictionary.class] ? metrics[@"cssContentSize"] : nil;
    if (!size) return completion(nil);
    shoot(@{@"x" : @0, @"y" : @0, @"width" : size[@"width"] ?: @0, @"height" : size[@"height"] ?: @0}, YES);
  });
}

- (void)navigationEntries:(void (^)(NSArray<NSDictionary<NSString *, id> *> *))completion {
  completion([_tab respondsToSelector:@selector(navigationEntries)] ? _tab.navigationEntries : @[]);
}

- (void)downloadFavicon:(NSString *)url name:(NSString *)name completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  [NNCoreFavicons fetch:url profile:_profile name:name completion:completion];
}

- (void)downloadImage:(NSString *)url maxPixels:(NSInteger)maxPixels completion:(void (^)(NSDictionary<NSString *, id> *))completion {
  [NNCoreFavicons fetch:url profile:_profile name:nil completion:completion];
}

- (void)mediaCommand:(NSString *)action seconds:(double)seconds {
  if ([action isEqualToString:@"parkPreview"]) {
    if ([_tab respondsToSelector:@selector(parkPreview)]) [_tab parkPreview];
    return;
  }
  [self callFrame:_nowPlayingFrame ?: @"" kind:@"media" json:JSONString(@{@"action" : action ?: @"", @"seconds" : @(seconds)})];
}

// The live video over the page until it is back in full screen. A swipe shows the Space before the page can have its
// video back, and Chrome's own placeholder ("Playing in picture-in-picture") takes a while to fade once it has. The page
// keeps painting while its video is in Picture in Picture, so it draws the frames itself, where the player had them:
// each one while the user can see the page, one a second while they can't. Answers whether the cover has painted.
static NSString *const kCoverPlayer = @R"JS(
  const key = Symbol.for('bay.pipFullscreen'), coverKey = Symbol.for('bay.pipCover');
  const element = document.fullscreenElement;
  if (!element) return post('result', 'false');
  // Kept from before Chrome can open a document PiP on its own (noteShown:).
  document[key] = element;
  document[coverKey]?.remove();
  const area = v => v.clientWidth * v.clientHeight;
  const video = [element, ...element.querySelectorAll('video')]
    .filter(v => v instanceof HTMLVideoElement && v.readyState >= 2 && v.videoWidth && !v.paused)
    .sort((a, b) => area(b) - area(a))[0];
  if (!video || !video.requestVideoFrameCallback) return post('result', 'false');

  const at = video.getBoundingClientRect(), look = getComputedStyle(video);
  const host = document.createElement('div'), canvas = document.createElement('canvas');
  const style = (e, css) => { e.style.cssText = css.replaceAll(';', '!important;'); };
  style(host, 'all:initial;display:block;position:fixed;inset:0;width:auto;height:auto;margin:0;padding:0;border:0;' +
    'overflow:hidden;background:#000;pointer-events:none;');
  style(canvas, `all:initial;display:block;position:absolute;left:${at.left}px;top:${at.top}px;width:${at.width}px;` +
    `height:${at.height}px;object-fit:${look.objectFit};object-position:${look.objectPosition};`);
  host.popover = 'manual';
  host.ariaHidden = 'true';
  host.append(canvas);
  const context = canvas.getContext('2d', { alpha: false });
  const draw = () => {
    if (video.readyState < 2 || !video.videoWidth) return;
    const scale = Math.min(1, Math.max(at.width * devicePixelRatio / video.videoWidth, at.height * devicePixelRatio / video.videoHeight));
    const width = Math.round(video.videoWidth * scale), height = Math.round(video.videoHeight * scale);
    if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
    context.drawImage(video, 0, 0, width, height);
  };
  let frame = 0, timer = 0;
  const stop = () => { clearTimeout(timer); video.cancelVideoFrameCallback(frame); };
  const play = () => {
    stop();
    draw();
    if (document.hidden) timer = setTimeout(play, 1000);
    else frame = video.requestVideoFrameCallback(play);
  };
  const cover = {
    // The player is back in full screen, its Picture in Picture closed at `closed`: covers it until Chrome's placeholder
    // has faded (300 ms), or the player leaves full screen again (Escape).
    finish(closed) {
      // Not quite opaque: a player with nothing of it to be seen isn't drawn, and shows an old frame first once uncovered.
      host.style.setProperty('opacity', '0.99', 'important');
      // Above the element that has just gone full screen.
      host.hidePopover();
      host.showPopover();
      // The event for going full screen can still be on its way, so not any event will do.
      document.addEventListener('fullscreenchange', left);
      setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(cover.remove)), Math.max(0, 400 - (performance.now() - closed)));
    },
    remove() {
      stop();
      document.removeEventListener('visibilitychange', play);
      document.removeEventListener('fullscreenchange', left);
      host.remove();
      if (document[coverKey] === cover) delete document[coverKey];
    },
  };
  const left = () => { if (document.fullscreenElement !== element) cover.remove(); };
  document[coverKey] = cover;
  try {
    document.documentElement.append(host);
    host.showPopover();
    play();
  } catch {
    cover.remove();
    return post('result', 'false');
  }
  document.addEventListener('visibilitychange', play);
  requestAnimationFrame(() => requestAnimationFrame(() => post('result', String(host.isConnected))));
)JS";

- (void)coverPlayer {
  _liveCover = NO;
  if (![_tab respondsToSelector:@selector(evaluate:completion:)]) return;
  const NSUInteger departure = _pipDeparture;
  __weak NNCoreWebView *weakSelf = self;
  [_tab evaluate:kCoverPlayer completion:^(NSString *json) {
    NNCoreWebView *view = weakSelf;
    if (!view || !view->_returnWindow || view->_pipDeparture != departure || ![json isEqualToString:@"true"]) return;
    view->_liveCover = YES;
    [view->_returnWindow pageCoversFullScreenReturn:view->_tab];
  }];
}

- (void)cancelFullScreenReturn {
  NNCoreWindowController *controller = _returnWindow;
  if (!controller) return;
  _returnWindow = nil;
  ++_pipDeparture;
  _changingVideoPip = NO;
  _pipClosedBeforeFocus = NO;
  [self stopAwaitingKey];
  [self executeJavaScript:@"delete document[Symbol.for('bay.pipFullscreen')]; document[Symbol.for('bay.pipCover')]?.remove();"];
  [controller endFullScreenReturn:_tab];
}

- (void)requestPictureInPicture:(void (^)(BOOL))completion {
  if (![_tab respondsToSelector:@selector(evaluate:completion:)]) return completion(NO);
  [self evaluateWithGesture:@"(async () => {"
                  "  const videos = [...document.querySelectorAll('video')].filter(v => v.readyState > 0 && !v.disablePictureInPicture);"
                  "  videos.sort((a, b) => (b.paused ? 0 : 1) - (a.paused ? 0 : 1) || b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight);"
                  "  if (!videos.length) return post('result', 'false');"
                  "  if (document.pictureInPictureElement === videos[0]) return post('result', 'true');"
                  "  try { await videos[0].requestPictureInPicture(); post('result', 'true'); } catch { post('result', 'false'); }"
                  "})()"
      completion:^(NSString *json) { completion([json isEqualToString:@"true"]); }];
}

// Picture in Picture needs the user activation a click would give (CEF's EvaluateWithGesture).
- (void)evaluateWithGesture:(NSString *)code completion:(void (^)(NSString *))completion {
  if ([_tab respondsToSelector:@selector(evaluate:userGesture:completion:)]) return [_tab evaluate:code userGesture:YES completion:completion];
  [_tab evaluate:code completion:completion];
}

- (BOOL)wantsAutoPictureInPicture:(BOOL *)document {
  if (!_autoPictureInPicture) return NO;
  NSDictionary *np = _nowPlaying[_nowPlayingFrame ?: @""];
  const BOOL playingVideo = [np[@"hasVideo"] boolValue] && [np[@"playbackState"] isEqual:@"playing"];
  // A page that handles Media Session's "enterpictureinpicture" (a call, a player with its own PiP) opens its own
  // document Picture in Picture, as on CEF (WantsDocumentPictureInPicture).
  const BOOL handles = [np[@"actions"] isKindOfClass:NSArray.class] && [np[@"actions"] containsObject:@"enterpictureinpicture"];
  const BOOL wantsDocument = handles && (_capturing || [np[@"playbackState"] isEqual:@"playing"]);
  if (document) *document = wantsDocument;
  return wantsDocument || playingVideo;
}

// Auto Picture in Picture (Arc's): a playing video goes into PiP when the user leaves it (-seenByUser). A page the user
// sees again only takes back a window this departure opened. A manual or scroll window has its own lifetime.
- (void)updateAutoPictureInPicture {
  if (!_tab) return;
  if (_changingVideoPip && _returnWindow) return;
  if (_seenByUser) {
    if (_autoPictureInPictureActive) [self exitAutoPictureInPicture];
    else [self cancelFullScreenReturn]; // Back before the capture finished.
    return;
  }
  const NSUInteger departure = ++_pipDeparture;
  _changingVideoPip = NO;
  [self stopAwaitingKey];
  if (_returnWindow && _pipClosedBeforeFocus) {
    // The user reversed the swipe. Keep the same full-screen element and live cover for the next return.
    _pipClosedBeforeFocus = NO;
    if (!_inPictureInPicture && [self wantsAutoPictureInPicture:nullptr]) [self openAutoPictureInPicture:NO];
    return;
  }
  if (_inPictureInPicture) return;
  BOOL wantsDocument;
  if (![self wantsAutoPictureInPicture:&wantsDocument]) return;

  // A tab switch can open PiP too, but only a page still shown in the departing window gets full screen back.
  // Opening PiP changes the page layout. Never let it race the compositor copy of the full-screen player.
  NNCoreWindowController *controller = _visible ? self.controller : nil;
  dispatch_group_t capture = [controller beginFullScreenReturn:_tab];
  if (capture) {
    _returnWindow = controller;
    [self coverPlayer];
  }
  if (!capture && !wantsDocument) return [self openAutoPictureInPicture:NO];
  // Chrome may call a site's handler for a call. Allow for noteShown:'s 300 ms delay before checking who owns PiP.
  // A second requestWindow would immediately close the first one.
  dispatch_group_t ready = capture ?: dispatch_group_create();
  if (wantsDocument) {
    dispatch_group_enter(ready);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 450 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ dispatch_group_leave(ready); });
  }
  __weak NNCoreWebView *weakSelf = self;
  NNCoreTab *tab = _tab;
  dispatch_group_notify(ready, dispatch_get_main_queue(), ^{
    NNCoreWebView *view = weakSelf;
    if (!view || view->_tab != tab || view->_seenByUser || view->_pipDeparture != departure) return;
    if (!view->_autoPictureInPicture) return [view cancelFullScreenReturn];
    [view openAutoPictureInPicture:wantsDocument];
  });
}

- (void)openAutoPictureInPicture:(BOOL)wantsDocument {
  _autoPictureInPictureActive = YES;
  if (wantsDocument && [_tab respondsToSelector:@selector(autoPictureInPictureIsChromes)] && _tab.autoPictureInPictureIsChromes) {
    [self traceAutoPictureInPicture:@"app: auto PiP left to Chrome"];
    return;
  }
  const NSUInteger departure = _pipDeparture;
  __weak NNCoreWebView *weakSelf = self;
  if (wantsDocument) {
    [self traceAutoPictureInPicture:@"app: auto PiP by the app (the page's handler)"];
    // The page's handler needs a user activation: a gesture first, then the action.
    [self evaluateWithGesture:@"post('result', '0')" completion:^(NSString *) {
      NNCoreWebView *view = weakSelf;
      if (view && !view->_seenByUser && view->_autoPictureInPictureActive && view->_pipDeparture == departure)
        [view mediaCommand:@"enterpictureinpicture" seconds:0];
    }];
  } else {
    [self traceAutoPictureInPicture:@"app: auto PiP by the app (the video)"];
    // The user may be back before the window opens: it closes again then.
    _changingVideoPip = YES;
    [self requestPictureInPicture:^(BOOL ok) {
      NNCoreWebView *view = weakSelf;
      if (!view || view->_pipDeparture != departure) return;
      view->_changingVideoPip = NO;
      if (!ok) {
        view->_autoPictureInPictureActive = NO;
        return [view cancelFullScreenReturn];
      }
      if (view->_seenByUser && view->_autoPictureInPictureActive) [view exitAutoPictureInPicture];
    }];
  }
}

// A swipe exposes the Space before it can take focus. The live cover can already show the video, so close its
// floating window now. Restoring the full-screen element and closing a site's document PiP still wait for focus.
- (void)closeVideoPipBeforeFocus {
  const NSUInteger departure = _pipDeparture;
  _changingVideoPip = YES;
  __weak NNCoreWebView *weakSelf = self;
  [self evaluate:@"(async () => {"
                  "  if (!document.pictureInPictureElement) return post('result', 'false');"
                  "  try { await document.exitPictureInPicture(); post('result', 'true'); }"
                  "  catch { post('result', 'false'); }"
                  "})()"
      completion:^(NSString *json) {
        NNCoreWebView *view = weakSelf;
        if (!view || view->_pipDeparture != departure || !view->_returnWindow) return;
        view->_changingVideoPip = NO;
        view->_pipClosedBeforeFocus = [json isEqualToString:@"true"];
        if (!view->_seenByUser) {
          if (view->_pipClosedBeforeFocus) [view updateAutoPictureInPicture];
        } else if (view.window.isKeyWindow) {
          [view exitAutoPictureInPicture];
        } else {
          [view awaitKey];
        }
      }];
}

- (void)exitAutoPictureInPicture {
  const NSUInteger departure = _pipDeparture;
  if (_returnWindow && !self.window.isKeyWindow) return [self closeVideoPipBeforeFocus];
  const BOOL interrupted = [_returnWindow needsFullScreenRestore:_tab];
  const BOOL closedBeforeFocus = _pipClosedBeforeFocus;
  _pipClosedBeforeFocus = NO;
  _autoPictureInPictureActive = NO;
  [self stopAwaitingKey];
  __weak NNCoreWebView *weakSelf = self;
  [self evaluateWithGesture:[NSString stringWithFormat:@"(async () => {"
                  // A new PiP opened after the early close belongs to the user or page.
                  "  if (!%@) {"
                  "    if (document.pictureInPictureElement) await document.exitPictureInPicture().catch(() => {});"
                  "    window.documentPictureInPicture && documentPictureInPicture.window && documentPictureInPicture.window.close();"
                  "  }"
                  "  const key = Symbol.for('bay.pipFullscreen'), element = document[key];"
                  "  const cover = document[Symbol.for('bay.pipCover')], closed = performance.now();"
                  "  if (!%@ || !element) return post('result', 'null');"
                  // A site's handler can decline PiP. Release the pending return so Escape still works immediately.
                  "  if (document.fullscreenElement && !%@) return post('result', 'unchanged');"
                  // Document PiP can release Chrome's full-screen owner while Blink keeps the element.
                  // Requesting that same element again is a no-op until Blink exits as well.
                  "  try {"
                  "    if (document.fullscreenElement === element) await document.exitFullscreen();"
                  "    if (document[key] !== element) return post('result', 'null');"
                  "    delete document[key];"
                  "    if (!element.isConnected || document.fullscreenElement) { cover?.remove(); return post('result', 'false'); }"
                  "    await element.requestFullscreen();"
                  "  } catch { delete document[key]; cover?.remove(); return post('result', 'false'); }"
                  "  cover?.finish(closed);"
                  "  requestAnimationFrame(() => requestAnimationFrame(() => post('result', String(document.fullscreenElement === element))));"
                  "})()", closedBeforeFocus ? @"true" : @"false", _returnWindow ? @"true" : @"false", interrupted ? @"true" : @"false"]
      completion:^(NSString *json) {
        NNCoreWebView *view = weakSelf;
        if (!view || !view->_returnWindow || view->_pipDeparture != departure) return;
        if ([json isEqualToString:@"unchanged"]) return [view cancelFullScreenReturn];
        if ([json isEqualToString:@"true"] || [json isEqualToString:@"false"]) {
          [view emit:@"fullscreenReturn" payload:@{@"restored" : @([json isEqualToString:@"true"]), @"live" : @(view->_liveCover),
                                                   @"pipClosedBeforeFocus" : @(closedBeforeFocus)}];
          [view->_returnWindow endFullScreenReturn:view->_tab];
          view->_returnWindow = nil;
        }
      }];
}

- (void)awaitKey {
  if (_keyObserver || !self.window) return;
  const NSUInteger departure = _pipDeparture;
  __weak NNCoreWebView *weakSelf = self;
  _keyObserver = [NSNotificationCenter.defaultCenter addObserverForName:NSWindowDidBecomeKeyNotification object:self.window queue:nil
                                                             usingBlock:^(NSNotification *) {
    // After Chrome has heard of it and given the page the focus.
    dispatch_async(dispatch_get_main_queue(), ^{
      NNCoreWebView *view = weakSelf;
      if (view && view->_pipDeparture == departure && view->_seenByUser && view->_returnWindow && view.window.isKeyWindow)
        [view exitAutoPictureInPicture];
    });
  }];
}

- (void)stopAwaitingKey {
  if (_keyObserver) [NSNotificationCenter.defaultCenter removeObserver:_keyObserver];
  _keyObserver = nil;
}

// Back to Tab from our PiP menu: the video's own frame leaves Picture in Picture (CEF kept the CefFrame).
- (void)exitPictureInPictureInFrame:(NSString *)frameId {
  if (frameId.length && [_tab respondsToSelector:@selector(executeJavaScript:frame:)])
    [_tab executeJavaScript:@"document.pictureInPictureElement && document.exitPictureInPicture()" frame:frameId];
  else
    [self exitPictureInPicture];
}

- (void)pictureInPictureAction:(NSString *)action value:(double)value inFrame:(NSString *)frameId {
  [self callFrame:frameId ?: @"" kind:@"pip" json:JSONString(@{@"action" : action, @"value" : @(value)})];
}

- (void)exitPictureInPicture {
  [self executeJavaScript:@"document.pictureInPictureElement && document.exitPictureInPicture();"
                           "window.documentPictureInPicture && documentPictureInPicture.window && documentPictureInPicture.window.close()"];
}

- (void)securityInfo:(void (^)(NSDictionary<NSString *, id> *))completion {
  if ([_tab respondsToSelector:@selector(securityInfo)] && _tab.securityInfo) return completion(_tab.securityInfo);
  NSString *url = _tab.url ?: @"";
  NSString *scheme = [NSURL URLWithString:url].scheme.lowercaseString;
  NSString *level = [scheme isEqualToString:@"https"] ? @"secure" : [scheme isEqualToString:@"http"] ? @"insecure" : @"local";
  completion(@{@"level" : level, @"url" : url, @"origin" : NSNull.null});
}

- (void)openBlockedPopup:(NSString *)popupId always:(BOOL)always {
  if ([_tab respondsToSelector:@selector(openBlockedPopup:always:)]) [_tab openBlockedPopup:popupId always:always];
}

// Requests the content blocker stopped (ERR_BLOCKED_BY_CLIENT), new since the last report: the page's total at most
// every 150 ms, as CEF's NNClient::NoteBlocked.
- (void)tab:(NNCoreTab *)tab didBlockRequests:(int)count lastURL:(NSString *)url {
  if (tab != _tab) return;
  _blockedCount += count;
  _lastBlocked = url;
  if (_blockedEmitQueued) return;
  _blockedEmitQueued = YES;
  __weak NNCoreWebView *weakSelf = self;
  const NSUInteger generation = _blockedGeneration;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 150 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
    NNCoreWebView *view = weakSelf;
    // Reset (a new page, the tab gone or replaced) since: not this page's count any more.
    if (!view || view->_blockedGeneration != generation || !view->_tab) return;
    view->_blockedEmitQueued = NO;
    [view emit:@"contentBlocked" payload:@{@"count" : @(view->_blockedCount), @"url" : view->_lastBlocked ?: @""}];
  });
}

- (void)tab:(NNCoreTab *)tab didBlockPopup:(NSDictionary<NSString *, NSString *> *)popup {
  [self emit:@"popupBlocked" payload:popup];
}

- (void)clearSiteData:(void (^)(NSDictionary<NSString *, id> *))completion {
  NNCoreTab *tab = _tab;
  NSString *origin = OriginOf(tab.url);
  NNCoreProfile *profile = tab.profile;
  if (!origin || !profile || profile.destroyed) return completion(@{@"cookies" : @NO, @"storage" : @NO});
  if (!profile.offTheRecord) return [NNCoreServices clearSiteData:_profile origin:origin completion:completion];
  // Engine services resolve disk profiles. The page's DevTools connection keeps this in its private partition.
  if (![tab respondsToSelector:@selector(devToolsCall:params:timeout:completion:)])
    return completion(@{@"cookies" : @NO, @"storage" : @NO});
  [tab devToolsCall:@"Storage.clearDataForOrigin" params:@{@"origin" : origin, @"storageTypes" : @"all"} timeout:3
      completion:^(NSDictionary *result, NSString *error) {
        BOOL cleared = result && !error;
        completion(@{@"cookies" : cleared ? @0 : @NO, @"storage" : @(cleared)});
      }];
}

- (void)clearSiteDataAndCache:(void (^)(NSDictionary<NSString *, id> *))completion {
  NNCoreProfile *profile = _tab.profile;
  if (!profile || profile.destroyed) return completion(@{@"cookies" : @NO, @"storage" : @NO, @"cache" : @NO});
  [self clearSiteData:^(NSDictionary *result) {
    if (![result[@"storage"] boolValue]) return completion(result);
    if (profile.destroyed) {
      NSMutableDictionary *answer = [result mutableCopy];
      answer[@"cache"] = @NO;
      return completion(answer);
    }
    // The tab's actual profile, including off-the-record, rather than the service bridge's regular-profile alias.
    [profile clearBrowsingData:@[@"cache"] since:nil whenDone:^(NSArray<NSString *> *failed) {
      NSMutableDictionary *answer = [result mutableCopy];
      answer[@"cache"] = @(failed.count == 0);
      completion(answer);
    }];
  }];
}

- (void)resolvePasswordPrompt:(NSString *)action username:(NSString *)username password:(NSString *)password {
  [_tab resolvePasswordPrompt:action username:username password:password];
}

- (void)resolveAutofillPrompt:(NSInteger)promptId action:(NSString *)action {
  if ([_tab respondsToSelector:@selector(resolveAutofillPrompt:action:)]) [_tab resolveAutofillPrompt:promptId action:action];
}

- (void)setTabStripIndex:(NSInteger)index pinned:(BOOL)pinned {
  _tabIndex = index;
  _pinned = pinned;
  if (_tab) [NNCoreTabStrip setPinned:pinned tab:_tab];
  [self placeTab];
}

- (NSString *)executeExtensionAction:(NSString *)extensionId {
  return [_tab respondsToSelector:@selector(executeExtensionAction:)] ? [_tab executeExtensionAction:extensionId] : nil;
}

- (void)resolveDisplayMedia:(NSString *)requestId sourceId:(NSString *)sourceId {
  NSDictionary *request = requestId ? _displayRequests[requestId] : nil;
  if (!request) return;
  [_displayRequests removeObjectForKey:requestId];
  // The picked source, granted to that frame's next desktop getUserMedia (once, within 15 s).
  if (sourceId.length && _tab && [NNCoreEngine respondsToSelector:@selector(allowDesktopCapture:tab:frame:origin:)])
    [NNCoreEngine allowDesktopCapture:sourceId
                                  tab:_tab
                                frame:[request[@"frame"] length] ? request[@"frame"] : nil
                               origin:nil];
  [self callFrame:request[@"frame"] kind:@"displayMedia"
             json:JSONString(@{@"id" : request[@"id"], @"sourceId" : sourceId.length ? sourceId : NSNull.null})];
}

- (NSString *)mediaCaptureSourceId {
  return [_tab respondsToSelector:@selector(mediaCaptureSourceId)] ? _tab.mediaCaptureSourceId : nil;
}

- (void)tab:(NNCoreTab *)tab navigationBecameDownload:(NSString *)url {
  nncore_host::NoteNavigationDownload(url, _profile);
  if (_requestedURL && ![_requestedURL isEqualToString:url]) nncore_host::NoteNavigationDownload(_requestedURL, _profile);
  _requestedURL = nil;
  [self emit:@"downloadNavigation" payload:@{@"url" : url ?: @"", @"committedUrl" : tab.url ?: @"", @"skipped" : @NO}];
}

// The page's menu is Chrome's; the app adds "Search <engine> for …" after Copy, as CEF did, and runs it itself
// (onCommand "search", the app's engine and opening rules, with the keys held).
- (NSArray<NSDictionary<NSString *, NSString *> *> *)tab:(NNCoreTab *)tab
                           contextMenuItemsForSelection:(NSString *)text {
  return @[ @{
    @"id" : @"search",
    @"title" : [NSString stringWithFormat:@"Search %@ for “%@”", gSearchEngineName, SelectionLabel(text)],
    @"replaces" : @"search",
  } ];
}

- (void)tab:(NNCoreTab *)tab
    contextMenuCommand:(NSString *)itemId
                  text:(NSString *)selection
             modifiers:(NSDictionary<NSString *, NSNumber *> *)modifiers {
  if ([itemId isEqualToString:@"peekLink"]) [self openLinkInPeek:selection];
  if ([itemId isEqualToString:@"search"])
    [self emit:@"command" payload:@{@"command" : @"search", @"text" : selection ?: @"", @"modifiers" : modifiers ?: @{}}];
}

// The autofill suggestions Chrome showed for the page (tests: in the dev event log).
- (void)tab:(NNCoreTab *)tab didShowAutofillSuggestions:(NSArray<NSDictionary<NSString *, NSString *> *> *)items {
  NoteEvent(nncore_host::BrowserId(tab), @"autofillSuggestions", @{@"items" : items ?: @[]});
}

// Background mode (or BAY_CONTEXT_MENU_LOG): the menu Chrome would have shown, not shown. In the dev event log
// (devEvents), and as packages/cefPatches has it: a line in activation.log, or with BAY_CONTEXT_MENU_LOG the menu
// dumped there and the item its ".pick" file names run (Client::RunContextMenu).
- (void)tab:(NNCoreTab *)tab didShowContextMenu:(NSArray<NSDictionary *> *)items {
  [self tab:tab runContextMenu:@{@"items" : items ?: @[]}];
}

- (NSDictionary<NSString *, id> *)tab:(NNCoreTab *)tab runContextMenu:(NSDictionary<NSString *, id> *)menu {
  NSArray *items = Field<NSArray>(menu, @"items") ?: @[];
  NoteEvent(nncore_host::BrowserId(tab), @"contextMenu", @{@"items" : items});
  static const char *log = getenv("BAY_CONTEXT_MENU_LOG");
  if (!log) {
    // CEF's background guard logs the NSMenu it didn't pop up: its titled items, top level.
    if (nncore_host::Background()) {
      NSMutableArray<NSString *> *titles = [NSMutableArray array];
      for (NSDictionary *item in items)
        if (MenuItemType(item) != kMenuSeparator && Field<NSString>(item, @"label").length) [titles addObject:MenuTitle(item[@"label"])];
      nncore_host::LogActivation([NSString stringWithFormat:@"context menu (not shown): %@", [titles componentsJoinedByString:@" | "]]);
    }
    return nil;
  }
  NSString *path = @(log), *pickPath = [path stringByAppendingString:@".pick"];
  NSDictionary *dump = @{
    @"url" : Field<NSString>(menu, @"url") ?: tab.url ?: @"",
    @"link" : Field<NSString>(menu, @"link") ?: @"",
    @"items" : DescribeMenu(items),
  };
  [JSONString(dump) writeToFile:path atomically:YES encoding:NSUTF8StringEncoding error:nil];
  NSString *pick = [NSString stringWithContentsOfFile:pickPath encoding:NSUTF8StringEncoding error:nil];
  [NSFileManager.defaultManager removeItemAtPath:pickPath error:nil];
  pick = [pick stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
  // "<label>\t<flags>" picks it as if with those keys held (cef_event_flags_t, the same bits as Chrome's ui::EventFlags).
  NSArray<NSString *> *parts = [pick componentsSeparatedByString:@"\t"];
  NSDictionary *found = pick.length ? FindMenuItem(items, parts[0]) : nil;
  if (!found) return nil;
  return @{@"command" : found[@"command"], @"path" : found[@"path"], @"flags" : @(parts.count > 1 ? parts[1].intValue : 0)};
}

// Chrome's own picture-in-picture windows: a document's is reported here only (a video's state comes from the page
// script, as on CEF).
- (void)tab:(NNCoreTab *)tab didChangePictureInPicture:(NSDictionary<NSString *, id> *)state {
  if (![state[@"kind"] isEqual:@"document"]) return;
  _inPictureInPicture = [state[@"active"] boolValue];
  if (!_inPictureInPicture && !_returnWindow) _autoPictureInPictureActive = NO;
  [self emit:@"pictureInPicture" payload:@{@"kind" : @"document", @"active" : @([state[@"active"] boolValue])}];
}

- (void)tab:(NNCoreTab *)tab requestsActivation:(NSString *)reason {
  // Unfreeze and pre-unhide at alpha 0 synchronously on the activation call stack (e.g. Target.activateTarget)
  // so Chromium fires WebContents::WasShown() on the current vsync frame rather than a frame later after the
  // Rust store round-trip. GPUI's next frame brings the container to alpha 1 cleanly with no visual flash.
  if (_tab == tab) [self prepareForImmediateActivation];
  else if (tab && [tab respondsToSelector:@selector(setFrozen:)] && tab.frozen) tab.frozen = NO;
  [self emit:@"activateRequest" payload:@{@"reason" : reason ?: @"page"}];
}

- (void)notificationAction:(NSString *)notificationId action:(NSString *)action {
  NSString *frame = notificationId ? _notificationFrames[notificationId] : nil;
  if (!frame) return;
  if (![action isEqualToString:@"click"]) [_notificationFrames removeObjectForKey:notificationId];
  [self callFrame:frame kind:@"notification" json:JSONString(@{@"id" : notificationId, @"action" : action ?: @""})];
}

- (void)resolveUnresponsive:(BOOL)terminate {
  if ([_tab respondsToSelector:@selector(resolveUnresponsive:)]) [_tab resolveUnresponsive:terminate];
}

// What the discard did, for the app to record only that: "discarded" (Chrome discarded the page now: its renderer goes,
// the tab and its history stay, and it loads again when shown), "already", "refused" (Chrome wouldn't, or no page yet),
// or "unsupported" for unload: NNCore keeps a regular profile (and its tabs) loaded, and a private one goes with its
// windows, so no tab is ever closed to let a profile go (CEF closed the browser).
- (NSString *)discard:(BOOL)unload {
  if (unload) return @"unsupported";
  if (![_tab respondsToSelector:@selector(discard)]) return @"refused";
  if (_tab.discarded) return @"already";
  return [_tab discard] && _tab.discarded ? @"discarded" : @"refused";
}

- (BOOL)discarded {
  return [_tab respondsToSelector:@selector(discarded)] && _tab.discarded;
}

- (void)tabDidChangeDiscarded:(NNCoreTab *)tab {
  // As CEF's onDiscarded: the page's URL, to load again when it shows. Loading again (shown or navigated), the tab is
  // ready again, as CEF said.
  if (tab.discarded) [self emit:@"discarded" payload:@{@"url" : tab.url ?: @""}];
  else [self emit:@"ready" payload:@{@"browserId" : @(nncore_host::BrowserId(tab)), @"tabId" : @(tab.tabId)}];
}

- (void)tabBecameUnresponsive:(NNCoreTab *)tab {
  [self emit:@"unresponsive" payload:@{}];
}

- (void)tabBecameResponsive:(NNCoreTab *)tab {
  [self emit:@"responsive" payload:@{}];
}

- (void)tab:(NNCoreTab *)tab didChangeMediaAccess:(NSDictionary<NSString *, NSNumber *> *)access {
  _capturing = [access[@"camera"] boolValue] || [access[@"microphone"] boolValue] || [access[@"screen"] boolValue];
  [self emit:@"mediaAccess" payload:access ?: @{}];
}

- (void)tab:(NNCoreTab *)tab externalAppRequest:(NSDictionary<NSString *, id> *)request {
  [self emit:@"externalApp" payload:request ?: @{}];
}

// MARK: ⌘-scroll zoom (packages/cefPatches's NNZoom, the same rules)

namespace {

// Set by devScrollZoom: the device a synthetic scroll claims to come from, and the ⌘-scrolls that zoomed.
int gDevTrackpad = -1;
NSUInteger gZoomScrolls = 0;
// Why the monitor let a devScrollZoom step through (nil: it never saw the step).
NSString *gDevZoomMiss = nil;
bool gGestureTrackpad = false;

// Scroll events look the same from a trackpad and a Magic Mouse; the HID service that sent one doesn't. The sender
// is an AppleMultitouchDevice whose parent driver says which: AppleMultitouchTrackpadHIDEventDriver for built-in
// trackpads and Magic Trackpads, AppleMultitouchMouseHIDEventDriver for a Magic Mouse (measured on the owner's
// MacBook, macOS 27: the sender's own class never names the device). Momentum events have no sender.
BOOL FromTrackpad(NSEvent *event) {
  if (gDevTrackpad >= 0) return gDevTrackpad;
  static auto copyHIDEvent = (CFTypeRef (*)(CGEventRef))dlsym(RTLD_DEFAULT, "CGEventCopyIOHIDEvent");
  static auto senderOf = (uint64_t (*)(CFTypeRef))dlsym(RTLD_DEFAULT, "IOHIDEventGetSenderID");
  CGEventRef cg = event.CGEvent;
  CFTypeRef hid = copyHIDEvent && senderOf && cg ? copyHIDEvent(cg) : nullptr;
  if (!hid) return NO;
  uint64_t sender = senderOf(hid);
  CFRelease(hid);
  if (!sender) return NO;
  static NSMutableDictionary<NSNumber *, NSNumber *> *trackpads = [NSMutableDictionary dictionary];
  if (NSNumber *known = trackpads[@(sender)]) return known.boolValue;
  BOOL trackpad = NO;
  io_registry_entry_t entry = IOServiceGetMatchingService(kIOMainPortDefault, IORegistryEntryIDMatching(sender));
  // The sender and up to three of its ancestors; the first event driver among them decides.
  for (int depth = 0; entry && depth < 4; depth++) {
    io_name_t name;
    if (IOObjectGetClass(entry, name) == KERN_SUCCESS) {
      if (strstr(name, "Trackpad")) trackpad = YES;
      if (trackpad || strstr(name, "EventDriver")) break;
    }
    io_registry_entry_t parent = 0;
    if (IORegistryEntryGetParentEntry(entry, kIOServicePlane, &parent) != KERN_SUCCESS) parent = 0;
    IOObjectRelease(entry);
    entry = parent;
  }
  if (entry) IOObjectRelease(entry);
  trackpads[@(sender)] = @(trackpad);
  return trackpad;
}

// A trackpad pinches to zoom; ⌘ with two fingers is a thumb resting on the key while scrolling (zoom::CommandScrollZooms).
bool CommandScrollZooms(NSEvent *event, bool trackpad) {
  if (event.phase & (NSEventPhaseBegan | NSEventPhaseMayBegin)) gGestureTrackpad = trackpad;
  else if (event.phase == NSEventPhaseNone && event.momentumPhase == NSEventPhaseNone) gGestureTrackpad = false;
  else gGestureTrackpad = gGestureTrackpad || trackpad;
  return (event.modifierFlags & NSEventModifierFlagCommand) && !gGestureTrackpad;
}

}  // namespace

+ (void)installScrollZoom {
  static id monitor, touchMonitor;
  if (monitor) return;
  static double accumulated = 0;
  static NSUInteger touching = 0;
  static NSTimeInterval touchedAt = 0;
  touchMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskGesture handler:^NSEvent *(NSEvent *event) {
    touching = [event touchesMatchingPhase:NSTouchPhaseTouching inView:nil].count;
    touchedAt = event.timestamp;
    return event;
  }];
  monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskScrollWheel handler:^NSEvent *(NSEvent *event) {
    // Two fingers down is a trackpad too (a Magic Mouse scrolls with one), when AppKit reports touches.
    BOOL fingers = (event.phase & (NSEventPhaseBegan | NSEventPhaseMayBegin)) && touching >= 2 && event.timestamp - touchedAt < 0.5;
    BOOL trackpad = event.phase != NSEventPhaseNone && (fingers || FromTrackpad(event));
    if (gDevTrackpad >= 0) gDevZoomMiss = @"not a zoom (a trackpad gesture, or no ⌘)";
    if (!CommandScrollZooms(event, trackpad)) return event;
    NSWindow *window = event.window;
    NSPoint point = event.locationInWindow;
    if (!window) {
      // No window: the location is on the screen (packages/cefPatches's NNZoom does the same).
      NSPoint screen = event.locationInWindow;
      for (NSWindow *w in NSApp.orderedWindows)
        if (w.isVisible && !w.ignoresMouseEvents && NSPointInRect(screen, w.frame)) {
          window = w;
          break;
        }
      point = [window convertPointFromScreen:screen];
    }
    NSView *content = window.contentView;
    NSView *hit = content ? [content hitTest:[content.superview convertPoint:point fromView:nil]] : nil;
    while (hit && ![hit isKindOfClass:NNCoreWebView.class]) hit = hit.superview;
    NNCoreWebView *view = (NNCoreWebView *)hit;
    if (gDevTrackpad >= 0 && (!view || !view->_tab))
      gDevZoomMiss = [NSString stringWithFormat:@"not over a page: window %ld %@, hit %@", (long)window.windowNumber,
                                                NSStringFromPoint(point), [content hitTest:[content.superview convertPoint:point fromView:nil]]];
    // Over the sidebar, the toolbar or another window: not a page's to zoom.
    if (!view || !view->_tab) return event;
    if (event.phase == NSEventPhaseBegan) accumulated = 0;
    accumulated += event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 30;
    gZoomScrolls++;
    if (fabs(accumulated) >= 30) {
      [view zoomStep:accumulated > 0 ? 1 : -1];
      accumulated = 0;
    }
    return nil;
  }];
}

// DEV: ⌘-scroll events over the visible page through the app's event dispatch, as packages/cefPatches's.
// Each step is {phase: "wheel" | "mayBegin" | "began" | "changed" | "ended" | "momentum", dy, trackpad}; the result
// says, per step, whether the scroll zoomed the page instead of scrolling it.
+ (NSArray<NSNumber *> *)devScrollZoom:(NSArray<NSDictionary<NSString *, id> *> *)steps browser:(int)browserId {
  NNCoreWebView *view = nil;
  // The page asked for (a run has several windows: the last visible view needn't be the check's).
  for (NNCoreWebView *v in LiveViews())
    if (v.window.isVisible && !v.isHiddenOrHasHiddenAncestor && v->_tab && v->_visible &&
        (!browserId || nncore_host::BrowserId(v->_tab) == browserId))
      view = v;
  if (!view) return @[];
  NSWindow *window = view.window;
  // A point of the page no app overlay covers (a toast, a bar, a prompt left from before): the first of a grid over
  // the page whose hit test lands in it.
  const NSRect b = view.bounds;
  NSView *content = window.contentView;
  NSPoint inWindow = [view convertPoint:NSMakePoint(NSMidX(b), NSMidY(b)) toView:nil];
  BOOL uncovered = NO;
  for (int i = 1; i < 8; i++)
    for (int j = 1; j < 8; j++) {
      const NSPoint candidate = [view convertPoint:NSMakePoint(NSMinX(b) + NSWidth(b) * j / 8, NSMinY(b) + NSHeight(b) * i / 8) toView:nil];
      NSView *hit = [content hitTest:[content.superview convertPoint:candidate fromView:nil]];
      while (hit && hit != view) hit = hit.superview;
      if (hit) {
        inWindow = candidate;
        uncovered = YES;
        i = j = 8;
      }
    }
  if (!uncovered)
    NSLog(@"[scroll-zoom] the page is covered everywhere: %@ over its centre",
          [content hitTest:[content.superview convertPoint:inWindow fromView:nil]]);
  NSPoint screen = [window convertPointToScreen:inWindow];
  static auto setWindowLocation = (void (*)(CGEventRef, CGPoint))dlsym(RTLD_DEFAULT, "CGEventSetWindowLocation");
  NSMutableArray *zoomed = [NSMutableArray array];
  for (NSDictionary *step in steps) {
    NSString *phase = step[@"phase"];
    BOOL wheel = [phase isEqualToString:@"wheel"];
    int32_t dy = (int32_t)[step[@"dy"] intValue];
    CGEventRef cg = CGEventCreateScrollWheelEvent2(NULL, wheel ? kCGScrollEventUnitLine : kCGScrollEventUnitPixel, 1, dy, 0, 0);
    CGEventSetFlags(cg, kCGEventFlagMaskCommand);
    CGEventSetIntegerValueField(cg, kCGScrollWheelEventIsContinuous, !wheel);
    if (!wheel) CGEventSetDoubleValueField(cg, kCGScrollWheelEventFixedPtDeltaAxis1, dy);
    if ([phase isEqualToString:@"momentum"]) CGEventSetIntegerValueField(cg, kCGScrollWheelEventMomentumPhase, kCGMomentumScrollPhaseContinue);
    else if (!wheel)
      CGEventSetIntegerValueField(cg, kCGScrollWheelEventScrollPhase,
                                  [phase isEqualToString:@"mayBegin"] ? kCGScrollPhaseMayBegin
                                  : [phase isEqualToString:@"began"]  ? kCGScrollPhaseBegan
                                  : [phase isEqualToString:@"ended"]  ? kCGScrollPhaseEnded
                                                                      : kCGScrollPhaseChanged);
    CGEventSetLocation(cg, CGPointMake(screen.x, NSHeight(NSScreen.screens.firstObject.frame) - screen.y));
    CGEventSetIntegerValueField(cg, (CGEventField)51, window.windowNumber);
    if (setWindowLocation) setWindowLocation(cg, CGPointMake(inWindow.x, NSHeight(window.frame) - inWindow.y));
    NSEvent *event = [NSEvent eventWithCGEvent:cg];
    CFRelease(cg);
    gDevTrackpad = [step[@"trackpad"] boolValue];
    NSUInteger before = gZoomScrolls;
    gDevZoomMiss = nil;
    [NSApp sendEvent:event];
    gDevTrackpad = -1;
    [zoomed addObject:@(gZoomScrolls > before)];
    // A wheel step should always zoom: say why one didn't (the acceptance run quotes it).
    if (wheel && gZoomScrolls == before)
      NSLog(@"[scroll-zoom] a ⌘-wheel step didn't zoom: %@", gDevZoomMiss ?: @"the zoom monitor never saw it");
  }
  return zoomed;
}

@end

// MARK: - Tabs

namespace {

NSMapTable<NNCoreTab *, NNCoreWebView *> *Views() {
  static NSMapTable *views = [NSMapTable weakToWeakObjectsMapTable];
  return views;
}

NSMutableDictionary<NSString *, NNCoreTab *> *Offered() {
  static NSMutableDictionary *offered = [NSMutableDictionary dictionary];
  return offered;
}

NSHashTable<NNCoreTab *> *Activated() {
  static NSHashTable *activated = [NSHashTable weakObjectsHashTable];
  return activated;
}

// A tab Chrome opened that the app never adopts (it chose to open the URL fresh, in a private window, say).
constexpr int64_t kOfferSeconds = 30;

}  // namespace

namespace nncore_host {
void ForgetBrowserId(NNCoreTab *tab);
}

@implementation NNCoreTabs

+ (void)setView:(NNCoreWebView *)view forTab:(NNCoreTab *)tab {
  if (view) [Views() setObject:view forKey:tab];
  else [Views() removeObjectForKey:tab];
}

+ (NNCoreWebView *)viewForTab:(NNCoreTab *)tab {
  return [Views() objectForKey:tab];
}

+ (NSString *)offerTab:(NNCoreTab *)tab {
  return [self offerTab:tab prefix:@"nncore"];
}

+ (NSString *)offerTab:(NNCoreTab *)tab prefix:(NSString *)prefix {
  NSString *adoptId = [NSString stringWithFormat:@"%@:%d", prefix, nncore_host::BrowserId(tab)];
  Offered()[adoptId] = tab;
  __weak NNCoreTab *weakTab = tab;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, kOfferSeconds * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
    NNCoreTab *t = weakTab;
    if (!t || Offered()[adoptId] != t) return;
    [Offered() removeObjectForKey:adoptId];
    if (![NNCoreTabs viewForTab:t]) [t close];
  });
  return adoptId;
}

+ (NNCoreTab *)takeOffered:(NSString *)adoptId {
  NNCoreTab *tab = Offered()[adoptId];
  if (tab) [Offered() removeObjectForKey:adoptId];
  return tab;
}

+ (void)noteActivation:(NNCoreTab *)tab {
  if ([Offered() allKeysForObject:tab].count) [Activated() addObject:tab];
}

+ (BOOL)takeActivation:(NNCoreTab *)tab {
  if (![Activated() containsObject:tab]) return NO;
  [Activated() removeObject:tab];
  return YES;
}

+ (void)forget:(NNCoreTab *)tab {
  [Views() removeObjectForKey:tab];
  [Activated() removeObject:tab];
  for (NSString *key in [Offered() allKeysForObject:tab]) [Offered() removeObjectForKey:key];
  nncore_host::ForgetBrowserId(tab);
}

@end

namespace nncore_host {

bool EngineHasTabModel() {
  static const bool has = [NNCoreWindow instancesRespondToSelector:@selector(adoptTab:)];
  return has;
}

namespace {
const void *kBrowserIdKey = &kBrowserIdKey;
NSMapTable<NSNumber *, NNCoreTab *> *TabsById() {
  static NSMapTable *tabs = [NSMapTable strongToWeakObjectsMapTable];
  return tabs;
}
}  // namespace

int BrowserId(NNCoreTab *tab) {
  static int next = 0;
  NSNumber *id_ = objc_getAssociatedObject(tab, kBrowserIdKey);
  if (!id_) {
    id_ = @(++next);
    objc_setAssociatedObject(tab, kBrowserIdKey, id_, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    [TabsById() setObject:tab forKey:id_];
  }
  return id_.intValue;
}

NNCoreTab *TabWithBrowserId(int browserId) {
  return [TabsById() objectForKey:@(browserId)];
}

void ForgetBrowserId(NNCoreTab *tab) {
  if (!tab) return;
  if (NSNumber *id_ = objc_getAssociatedObject(tab, kBrowserIdKey)) {
    [TabsById() removeObjectForKey:id_];
  }
}

}  // namespace nncore_host
