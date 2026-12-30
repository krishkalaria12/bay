// The built-in content blocker: Bay's own (crates/core/bay-adblock, Brave's adblock-rust).
//
// The engine asks it about every web request a page makes (NNCoreRequestFilter: subresources on a background
// sequence, subframe navigations on the main thread) and fails the blocked ones with ERR_BLOCKED_BY_CLIENT, or answers
// them with a stand-in; an allowed one may load without its tracking parameters instead ($removeparam). Scriptlets
// reach each document as it starts, before its own scripts (NNCoreScriptletSource); a document's response may get a
// Content-Security-Policy ($csp, NNCoreContentSecurityPolicySource); a page a page opens may be refused ($popup, type
// "popup"). Cosmetic filters go into each frame
// as a user-origin sheet when its page script says hello (NNCoreWebView), and again for the classes and ids the page
// script finds in it (generic hiding).
//
// The filter lists are uBO's default catalogue (filter_lists.json): each one on or off, downloaded into
// <app support>/Content Blocker/lists and updated when its `! Expires:` says so. The default lists are bundled
// (Resources/FilterLists, packages/chromium/scripts/filter-lists.sh) with a stand-in engine of them already compiled
// (scripts/gpui/build-app.sh), so a new install blocks from its first page. When its lists differ, the
// compiled engine is cached (engine.dat), loads in milliseconds at launch and reads its rules from the mapped file, so
// they aren't dirty memory; it's rebuilt when a list or the selection changes. Settings (on/off, the lists, the hosts
// it's paused on) live in settings.json and apply to every profile, private ones included. All of that is bay-lists'
// (crates/core/bay-lists), which Windows and Linux share; this file downloads, schedules and serves the engine.

#import "NNCoreServices.h"
#import "NNCoreInternal.h"

#include <atomic>
#include <map>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "bay_adblock.h"
#include "bay_blocker_hooks.h"
#include "bay_lists.h"

namespace {

// MARK: The live engine (any thread)

// The engine, settings and request hooks are bay_blocker_hooks.h's, which Windows and Linux share.
using bay_blocker::BodyFilterApplies;
using bay_blocker::BodyFiltered;
using bay_blocker::CnameBlocked;
using bay_blocker::ContentSecurityPolicy;
using bay_blocker::Engine;
using bay_blocker::Filter;
using bay_blocker::HostOf;
using bay_blocker::Live;
using bay_blocker::PausedOn;
using bay_blocker::Publish;
using bay_blocker::RequestHeaderNames;
using bay_blocker::RequestHeadersBlocked;
using bay_blocker::Response;
using bay_blocker::Scriptlets;

// The engine runs scriptlets itself, before a document's own scripts (setScriptletSource:); an older one gets them
// with the frame's cosmetic filters, once its page script says hello.
BOOL gEngineRunsScriptlets = NO;

// MARK: The lists

// The catalogue, the settings, the list files and the cached engine are bay-lists' (crates/core/bay-lists), shared
// with Windows and Linux. This side keeps the work queue, the downloads, the update timer and the live engine.

NSString *Directory() {
  static NSString *directory;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    directory = [[NNCoreHost.dataDirectory stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"Content Blocker"];
  });
  return directory;
}

// JSON the Rust library returned, which it then frees.
id JSONFrom(char *text) {
  if (!text) return nil;
  id value = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytesNoCopy:text length:strlen(text) freeWhenDone:NO] options:0 error:nil];
  bay_string_free(text);
  return value;
}

// A string the Rust library returned, which it then frees.
NSString *_Nullable StringFrom(char *text) {
  NSString *string = text ? @(text) : nil;
  bay_string_free(text);
  return string;
}

NSString *JSONText(id value) {
  NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"null";
}

// Opened on first use; any thread may use it after that.
BayLists *Lists() {
  static BayLists *lists;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    NSString *catalogue = [[NSBundle bundleForClass:NNCoreContentBlocker.class] pathForResource:@"filter_lists" ofType:@"json"];
    lists = bay_lists_open(Directory().fileSystemRepresentation, catalogue.fileSystemRepresentation,
                           JSONText(NSLocale.preferredLanguages).UTF8String);
    if (!bay_lists_catalogue_size(lists)) NSLog(@"[blocker] no filter list catalogue (filter_lists.json)");
  });
  return lists;
}

void SaveSettings() {
  if (!bay_lists_save(Lists())) NSLog(@"[blocker] couldn't save settings.json");
}

NSArray<NSString *> *URLs(NSString *listId) {
  NSArray *urls = JSONFrom(bay_lists_urls(Lists(), listId.UTF8String));
  return [urls isKindOfClass:NSArray.class] ? urls : @[];
}

// MARK: State the main thread keeps about the engine

std::atomic<NSUInteger> gGeneration{0};
std::shared_ptr<Engine> gEngine;

void PublishLive() {
  auto live = std::make_shared<Live>();
  live->engine = gEngine;
  NSDictionary *settings = JSONFrom(bay_lists_live(Lists()));
  live->enabled = [settings[@"enabled"] boolValue];
  for (NSString *host in settings[@"allowed"]) live->allowed.emplace_back(host.UTF8String);
  for (NSString *host in settings[@"pages"]) live->pages.emplace_back(host.UTF8String);
  if ([NNCoreEngine respondsToSelector:@selector(setResponseCookieGate:)])
    [NNCoreEngine setResponseCookieGate:bay_blocker::DiscardsResponseCookies];
  // Only engines with response rules need every response's headers marshalled to the host.
  if ([NNCoreEngine respondsToSelector:@selector(setResponseFilter:)])
    [NNCoreEngine setResponseFilter:live->enabled && live->engine && bay_blocker_has_response_modifiers(live->engine->blocker())
                                        ? Response
                                        : nullptr];
  // The rest are asked about every response or request, so they're only there when a rule can answer.
  const bool filtering = live->enabled && live->engine;
  if ([NNCoreEngine respondsToSelector:@selector(setBodyFilterGate:filter:)]) {
    const bool bodies = filtering && bay_blocker_has_body_modifiers(live->engine->blocker());
    [NNCoreEngine setBodyFilterGate:bodies ? BodyFilterApplies : nullptr filter:bodies ? BodyFiltered : nullptr];
  }
  if ([NNCoreEngine respondsToSelector:@selector(setRequestHeaderNames:filter:)]) {
    const bool headers = filtering && bay_blocker_has_request_header_modifiers(live->engine->blocker());
    [NNCoreEngine setRequestHeaderNames:headers ? RequestHeaderNames : nullptr filter:headers ? RequestHeadersBlocked : nullptr];
  }
  if ([NNCoreEngine respondsToSelector:@selector(setCnameFilter:)])
    [NNCoreEngine setCnameFilter:filtering ? CnameBlocked : nullptr];
  Publish(std::move(live));
  // WebKit pages' rules follow (WebKitContentRules.swift).
  [NSNotificationCenter.defaultCenter postNotificationName:NNCoreContentBlockerChangedNotification object:nil];
}

dispatch_queue_t Work() {
  static dispatch_queue_t queue;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    queue = dispatch_queue_create("bay.content-blocker", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL,
                                                                                                QOS_CLASS_BACKGROUND, 0));
  });
  return queue;
}

// Work() at `qos` rather than its own background class, still in the queue's order. On a busy Mac a background block can
// wait for seconds; until the first engine is live, nothing is blocked.
void WorkAt(qos_class_t qos, dispatch_block_t work) {
  dispatch_async(Work(), dispatch_block_create_with_qos_class(DISPATCH_BLOCK_ENFORCE_QOS_CLASS, qos, 0, work));
}

// The request filter's timing, for the stats.
NSString *Timing() {
  const bay_blocker::Timings &timing = bay_blocker::Timing();
  const uint64_t lookups = timing.lookups.load(std::memory_order_relaxed);
  const double averageMicros = lookups ? timing.nanos.load(std::memory_order_relaxed) / 1000.0 / lookups : 0;
  return JSONText(@{
    @"lookups" : @(lookups),
    @"averageLookupMicros" : @(round(averageMicros * 100) / 100),
    @"maxLookupMicros" : @(round(timing.max_nanos.load(std::memory_order_relaxed) / 10.0) / 100),
  });
}

NSDictionary *StatsDictionary() { return JSONFrom(bay_lists_stats(Lists(), Timing().UTF8String)); }
NSDictionary *StateDictionary() { return JSONFrom(bay_lists_state(Lists(), Timing().UTF8String)); }

void Emit() {
  if (NNCoreHost.eventHandler) NNCoreHost.eventHandler(@"contentBlocker", StatsDictionary());
}

// MARK: Lists on the network

NSURLSession *Session() {
  static NSURLSession *session;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    config.timeoutIntervalForRequest = 60;
    config.requestCachePolicy = NSURLRequestReloadIgnoringLocalCacheData;
    session = [NSURLSession sessionWithConfiguration:config];
  });
  return session;
}

// Downloads a list from its first URL that answers with a list; completion(changed) on Work(): whether its file changed.
void Download(NSString *listId, NSArray<NSString *> *urls, NSUInteger urlIndex, void (^completion)(BOOL changed)) {
  if (urlIndex >= urls.count) return dispatch_async(Work(), ^{ completion(NO); });
  NSURL *url = [NSURL URLWithString:urls[urlIndex]];
  if (!url) return Download(listId, urls, urlIndex + 1, completion);
  [[Session() dataTaskWithURL:url
            completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
              const NSInteger status = [response isKindOfClass:NSHTTPURLResponse.class] ? ((NSHTTPURLResponse *)response).statusCode : 0;
              if (error || status != 200) {
                NSLog(@"[blocker] %@ from %@: %@", listId, url.host, error.localizedDescription ?: [NSString stringWithFormat:@"HTTP %ld", (long)status]);
                return Download(listId, urls, urlIndex + 1, completion);
              }
              dispatch_async(Work(), ^{
                const int32_t stored = bay_lists_store(Directory().fileSystemRepresentation, listId.UTF8String, (const uint8_t *)data.bytes,
                                                       data.length, NSDate.date.timeIntervalSince1970);
                if (stored == -1) {
                  NSLog(@"[blocker] %@ from %@: not a filter list", listId, url.host);
                  return Download(listId, urls, urlIndex + 1, completion);
                }
                completion(stored == 1);
              });
            }] resume];
}

// MARK: Building the engine

// Reports a build, then hands it to the main thread, which makes it the live engine unless a newer selection replaced it
// meanwhile; `then` runs there with whether it did. A failed build (null) leaves the engine there is.
void Apply(BayListsBuilt *_Nullable built, NSUInteger generation, void (^_Nullable then)(BOOL current)) {
  if (built) {
    NSDictionary *report = JSONFrom(bay_lists_built_report(built));
    NSLog(@"[blocker] %@ lists in %.0f ms (%@)", report[@"lists"], [report[@"ms"] doubleValue], report[@"source"]);
    if (![report[@"resources"] boolValue]) NSLog(@"[blocker] missing or invalid bundled scriptlet/redirect resources");
  } else {
    NSLog(@"[blocker] couldn't build the engine");
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    BayBlocker *blocker = nullptr;
    if (generation == gGeneration.load()) blocker = bay_lists_apply(Lists(), built);
    else bay_lists_built_free(built);
    const BOOL current = blocker != nullptr;
    if (current) {
      gEngine = std::make_shared<Engine>(blocker);
      PublishLive();
      Emit();
    }
    if (then) then(current);
  });
}

// Builds from the available files first, then rebuilds once missing lists have downloaded. Bundled rules must
// already block while an optional regional list is downloading. completion(missing) runs on the main thread.
//
// Nothing is blocked until the first engine is live, so that one is hurried: the cached engine, else the app's stand-in,
// else the lists. Check for an exact match only once the stand-in is serving requests.
void Rebuild(BOOL useCache, void (^_Nullable completion)(NSArray<NSString *> *missing)) {
  completion = [completion copy];
  const NSUInteger generation = ++gGeneration;
  const BOOL first = gEngine == nullptr;
  NSString *ids = StringFrom(bay_lists_selected_ids(Lists()));
  NSString *lists = StringFrom(bay_lists_selected(Lists()));
  NSString *resourcePath = NSBundle.mainBundle.resourcePath;
  NSString *bundled = [resourcePath stringByAppendingPathComponent:@"FilterLists"];
  NSString *resources = [resourcePath stringByAppendingPathComponent:@"ContentBlocker/blocker-resources.json"];
  void (^buildAndPublish)(BOOL, NSArray<NSString *> *) = ^(BOOL finished, NSArray<NSString *> *missing) {
    // A newer selection is on its way: this one would be replaced at once. What it couldn't download is still missing.
    if (generation != gGeneration.load()) {
      if (finished && completion) dispatch_async(dispatch_get_main_queue(), ^{ completion(missing); });
      return;
    }
    BayListsBuilt *built = bay_lists_build(Directory().fileSystemRepresentation, lists.UTF8String, resources.fileSystemRepresentation, useCache);
    Apply(built, generation, ^(BOOL) {
      if (finished && completion) completion(missing);
    });
  };
  WorkAt(first ? QOS_CLASS_USER_INITIATED : QOS_CLASS_BACKGROUND, ^{
    NSArray<NSString *> *absent = JSONFrom(bay_lists_seed(Directory().fileSystemRepresentation, bundled.fileSystemRepresentation, ids.UTF8String)) ?: @[];
    void (^build)(BOOL) = ^(BOOL appliedStandIn) {
      const BOOL covered = appliedStandIn && generation == gGeneration.load() &&
          bay_lists_stand_in_matches(Directory().fileSystemRepresentation, bundled.fileSystemRepresentation, lists.UTF8String);
      if (!covered) buildAndPublish(absent.count == 0, @[]);
      else if (!absent.count && completion) dispatch_async(dispatch_get_main_queue(), ^{ completion(@[]); });
      if (!absent.count) return;
      dispatch_group_t group = dispatch_group_create();
      for (NSString *listId in absent) {
        dispatch_group_enter(group);
        Download(listId, URLs(listId), 0, ^(BOOL) { dispatch_group_leave(group); });
      }
      dispatch_group_notify(group, Work(), ^{
        NSArray *missing = JSONFrom(bay_lists_absent(Directory().fileSystemRepresentation, ids.UTF8String)) ?: @[];
        if (covered && [missing isEqual:absent]) {
          if (completion) dispatch_async(dispatch_get_main_queue(), ^{ completion(missing); });
        } else {
          buildAndPublish(YES, missing);
        }
      });
    };
    BayListsBuilt *standIn = first && useCache
        ? bay_lists_stand_in(Directory().fileSystemRepresentation, bundled.fileSystemRepresentation, lists.UTF8String, resources.fileSystemRepresentation)
        : nullptr;
    if (!standIn) return build(NO);
    Apply(standIn, generation, ^(BOOL current) {
      WorkAt(QOS_CLASS_UTILITY, ^{ build(current); });
    });
  });
}

// How many times each list was turned on or off, or added. Main thread only.
std::map<std::string, NSUInteger> gListChanges;

// Rebuilds for a change to one list. Done when the engine has it (a new list downloads first), as uBO answered once its
// lists had reloaded. A list that couldn't be downloaded is turned off again, unless a newer change to it decides.
void RebuildForList(NSString *listId, void (^completion)(BOOL downloaded)) {
  completion = [completion copy];
  const NSUInteger change = ++gListChanges[listId.UTF8String];
  Rebuild(YES, ^(NSArray<NSString *> *missing) {
    const BOOL downloaded = ![missing containsObject:listId];
    if (!downloaded && change == gListChanges[listId.UTF8String]) {
      bay_lists_set_list(Lists(), listId.UTF8String, NO);
      SaveSettings();
      Rebuild(YES, nil);
    }
    completion(downloaded);
  });
}

// Lists past their expiry are fetched again; the engine is rebuilt if any changed.
void UpdateLists() {
  NSString *ids = StringFrom(bay_lists_update_ids(Lists()));
  dispatch_async(Work(), ^{
    NSArray<NSString *> *due =
        JSONFrom(bay_lists_due(Directory().fileSystemRepresentation, ids.UTF8String, NSDate.date.timeIntervalSince1970));
    dispatch_group_t group = dispatch_group_create();
    __block BOOL changed = NO;
    for (NSString *listId in [due isKindOfClass:NSArray.class] ? due : @[]) {
      dispatch_group_enter(group);
      Download(listId, URLs(listId), 0, ^(BOOL listChanged) {
        changed = changed || listChanged;
        dispatch_group_leave(group);
      });
    }
    dispatch_group_notify(group, dispatch_get_main_queue(), ^{
      if (changed) Rebuild(YES, nil);
    });
  });
}

void ScheduleUpdates(double after) {
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(after * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    UpdateLists();
    ScheduleUpdates(bay_lists_update_every_seconds());
  });
}

// MARK: State for the app

void Changed() {
  SaveSettings();
  PublishLive();
  Emit();
}

// MARK: Cosmetic filters

NSString *_Nullable StyleFor(NSArray *selectors) {
  NSMutableString *css = [NSMutableString string];
  // One rule per selector: one the engine can't parse drops only itself.
  for (NSString *selector in selectors)
    if ([selector isKindOfClass:NSString.class] && selector.length && ![selector containsString:@"{"] && ![selector containsString:@"}"])
      [css appendFormat:@"%@{display:none!important}\n", selector];
  return css.length ? css : nil;
}

BOOL IsWeb(NSString *url) { return [url hasPrefix:@"http://"] || [url hasPrefix:@"https://"]; }

// The engine for a web frame's cosmetic filters, and its resources for the frame (bay_blocker_cosmetic); null when the
// blocker is off or paused on the page.
std::shared_ptr<Engine> CosmeticEngine(NSString *frameURL, NSString *pageURL, NSDictionary *_Nullable *resources) {
  if (!IsWeb(frameURL)) return nullptr;
  std::shared_ptr<const Live> live = bay_blocker::Current();
  if (!live->enabled || !live->engine || PausedOn(*live, HostOf(pageURL.UTF8String))) return nullptr;
  NSDictionary *found = JSONFrom(bay_blocker_cosmetic(live->engine->blocker(), frameURL.UTF8String));
  if (![found isKindOfClass:NSDictionary.class]) return nullptr;
  *resources = found;
  return live->engine;
}

}  // namespace

namespace nncore_host {

void PrepareContentBlocker() {
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    if ([NNCoreEngine respondsToSelector:@selector(setFilterHooks:)]) [NNCoreEngine setFilterHooks:&bay_blocker::kFilterHooks];
    if ([NNCoreEngine respondsToSelector:@selector(setRequestFilter:)]) [NNCoreEngine setRequestFilter:Filter];
    else NSLog(@"[blocker] this engine has no request filter: nothing is blocked");
    if ([NNCoreEngine respondsToSelector:@selector(setContentSecurityPolicySource:)])
      [NNCoreEngine setContentSecurityPolicySource:ContentSecurityPolicy];
    if ([NNCoreEngine respondsToSelector:@selector(setScriptletSource:)]) {
      [NNCoreEngine setScriptletSource:Scriptlets];
      gEngineRunsScriptlets = YES;
    }
    // Load the filter list catalogue and the compiled engine off the main thread, so cold launch doesn't wait for them
    // before ChromeMain. Both are quick, and wanted before the first page asks for anything.
    NSString *oldCopies = [[NNCoreHost.dataDirectory stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"Built-in Extensions"];
    WorkAt(QOS_CLASS_USER_INITIATED, ^{
      Lists();
      dispatch_async(dispatch_get_main_queue(), ^{
        PublishLive();
        Rebuild(YES, nil);
        ScheduleUpdates(bay_lists_first_update_seconds());
      });
    });
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_BACKGROUND, 0), ^{
      if ([NSFileManager.defaultManager fileExistsAtPath:oldCopies])
        [NSFileManager.defaultManager removeItemAtPath:oldCopies error:nil];
    });
  });
}

bool ContentBlockerBlocksPage(NSString *url) {
  const char *page = url.UTF8String;
  return page && Filter(page, page, page, "document", "GET", nullptr, nullptr);
}

NSDictionary *ContentBlockerCosmetics(NSString *frameURL, NSString *pageURL) {
  NSDictionary *resources;
  if (!CosmeticEngine(frameURL, pageURL, &resources)) return nil;
  NSMutableDictionary *answer = [NSMutableDictionary dictionary];
  answer[@"css"] = StyleFor([resources[@"hide"] isKindOfClass:NSArray.class] ? resources[@"hide"] : @[]);
  if (!gEngineRunsScriptlets && [resources[@"script"] isKindOfClass:NSString.class] && [resources[@"script"] length])
    answer[@"script"] = resources[@"script"];
  answer[@"generic"] = @(![resources[@"generichide"] boolValue]);
  if ([resources[@"procedural"] isKindOfClass:NSArray.class]) answer[@"procedural"] = resources[@"procedural"];
  return answer;
}

NSString *ContentBlockerGenericStyle(NSString *frameURL, NSString *pageURL, NSArray<NSString *> *classes,
                                     NSArray<NSString *> *ids) {
  NSDictionary *resources;
  std::shared_ptr<Engine> engine = CosmeticEngine(frameURL, pageURL, &resources);
  if (!engine || [resources[@"generichide"] boolValue]) return nil;
  NSDictionary *query = @{@"classes" : classes, @"ids" : ids, @"exceptions" : resources[@"exceptions"] ?: @[]};
  NSData *json = [NSJSONSerialization dataWithJSONObject:query options:0 error:nil];
  if (!json) return nil;
  NSString *text = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
  NSArray *selectors = JSONFrom(bay_blocker_hidden_selectors(engine->blocker(), text.UTF8String));
  return [selectors isKindOfClass:NSArray.class] ? StyleFor(selectors) : nil;
}

}  // namespace nncore_host

NSNotificationName const NNCoreContentBlockerChangedNotification = @"NNCoreContentBlockerChanged";

@implementation NNCoreContentBlocker

+ (NSDictionary<NSString *, id> *)webKitRulesState {
  NSDictionary *live = JSONFrom(bay_lists_live(Lists()));
  return @{
    @"enabled" : @([live[@"enabled"] boolValue]),
    @"paused" : [live[@"allowed"] isKindOfClass:NSArray.class] ? live[@"allowed"] : @[],
  };
}

+ (BOOL)webKitBlocksPage:(NSString *)url method:(NSString *)method {
  const char *page = url.UTF8String;
  const auto &hooks = bay_blocker::kFilterHooks;
  const auto *hop = hooks.prepare(page, page, "document", method.UTF8String, 0);
  if (!hop) return NO;
  const bool blocked = hooks.match(hop, page, nullptr, "document", nullptr, nullptr);
  hooks.release(hop);
  return blocked;
}

+ (void)webKitRulesKeyForSecurity:(BOOL)security completion:(void (^)(NSString *))completion {
  NSString *lists = StringFrom(bay_lists_selected(Lists()));
  completion = [completion copy];
  dispatch_async(Work(), ^{
    NSString *key = StringFrom(bay_lists_webkit_key(Directory().fileSystemRepresentation, lists.UTF8String, nullptr, security));
    // No key: WebKit pages keep the rules they have, rather than compiling some under an empty one.
    if (key) dispatch_async(dispatch_get_main_queue(), ^{ completion(key); });
  });
}

+ (void)webKitRulesForSecurity:(BOOL)security completion:(void (^)(NSArray<NSString *> *_Nullable))completion {
  NSString *lists = StringFrom(bay_lists_selected(Lists()));
  completion = [completion copy];
  dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
    NSString *rules = StringFrom(bay_lists_webkit_rule_chunks(Directory().fileSystemRepresentation, lists.UTF8String, nullptr, security));
    NSArray<NSString *> *chunks = rules && !rules.length ? @[] : [rules componentsSeparatedByString:@"\n"];
    dispatch_async(dispatch_get_main_queue(), ^{ completion(chunks); });
  });
}

+ (void)state:(void (^)(NSDictionary<NSString *, id> *))completion {
  completion(StateDictionary());
}

+ (void)setEnabled:(BOOL)enabled completion:(void (^)(NSString *))completion {
  const bool turnedOn = bay_lists_set_enabled(Lists(), enabled);
  Changed();
  // Back on after a while off: its lists may have gone stale meanwhile.
  if (turnedOn) UpdateLists();
  completion(nil);
}

+ (void)setList:(NSString *)listId enabled:(BOOL)enabled completion:(void (^)(NSString *))completion {
  if (!bay_lists_known(Lists(), listId.UTF8String)) return completion([@"no list " stringByAppendingString:listId ?: @""]);
  const int32_t changed = bay_lists_set_list(Lists(), listId.UTF8String, enabled);
  if (changed <= 0) return completion(changed ? [@"couldn't change list " stringByAppendingString:listId] : nil);
  SaveSettings();
  completion = [completion copy];
  RebuildForList(listId, ^(BOOL downloaded) {
    completion(downloaded ? nil : [@"couldn't download " stringByAppendingString:listId]);
  });
}

+ (void)addListWithURL:(NSString *)url title:(NSString *)title completion:(void (^)(NSString *, NSString *))completion {
  NSString *listId = StringFrom(bay_lists_add_custom(Lists(), url.UTF8String, title.UTF8String));
  if (!listId) return completion(nil, @"not a list address");
  SaveSettings();
  completion = [completion copy];
  RebuildForList(listId, ^(BOOL downloaded) {
    completion(listId, downloaded ? nil : [@"couldn't download " stringByAppendingString:url]);
  });
}

+ (void)removeList:(NSString *)listId completion:(void (^)(NSString *))completion {
  if (!bay_lists_remove_custom(Lists(), listId.UTF8String)) return completion(@"no such list");
  SaveSettings();
  Rebuild(YES, nil);
  completion(nil);
}

+ (NSString *)userFilters {
  return StringFrom(bay_lists_user_filters(Lists())) ?: @"";
}

+ (void)setUserFilters:(NSString *)text completion:(void (^)(NSString *))completion {
  if (!bay_lists_set_user_filters(Lists(), text.UTF8String)) return completion(@"couldn't save your filters");
  SaveSettings();
  completion = [completion copy];
  Rebuild(NO, ^(NSArray<NSString *> *) { completion(nil); });
}

+ (void)isAllowedOnHost:(NSString *)host completion:(void (^)(BOOL))completion {
  completion(bay_lists_is_allowed(Lists(), host.UTF8String));
}

+ (void)setAllowed:(BOOL)allowed onHost:(NSString *)host completion:(void (^)(NSString *))completion {
  // Blocking again on a host ends every pause that covers it ("example.com" for "www.example.com").
  if (!bay_lists_set_allowed(Lists(), host.UTF8String, allowed)) return completion(@"no host");
  Changed();
  completion(nil);
}

+ (void)setPageAllowed:(BOOL)allowed
                onHost:(NSString *)host
              remember:(BOOL)remember
            completion:(void (^)(NSString *))completion {
  if (!bay_lists_set_page_allowed(Lists(), host.UTF8String, allowed, remember)) return completion(@"no host");
  Changed();
  completion(nil);
}

@end
