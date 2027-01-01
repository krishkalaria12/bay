// Exercise the production blocker with temporary storage and controlled, offline downloads.
#import <Foundation/Foundation.h>
#import <objc/runtime.h>
#include "../macos/NNCoreContentBlocker.mm"
#include "../../../engine/shared/src/bay/filter/nn_scriptlet_filter.h"

static NSString *testRoot;
static NSBundle *testBundle;
static NSMutableArray<NSURLProtocol *> *pending;

@implementation NNCoreHost
+ (NSString *)dataDirectory { return [testRoot stringByAppendingPathComponent:@"Chromium"]; }
+ (void (^)(NSString *, NSDictionary<NSString *, id> *))eventHandler { return nil; }
@end
static NNCoreResponseCookieGate gCookieGate;
static NNCoreResponseFilter gResponseFilter;
static NNCoreBodyFilterGate gBodyGate;
static NNCoreBodyFilter gBodyFilter;
static NNCoreRequestHeaderNames gHeaderNames;
static NNCoreRequestHeaderFilter gHeaderFilter;
static NNCoreCnameFilter gCnameFilter;
static nncore::ScriptletFilter gScriptletFilter;
@implementation NNCoreEngine
+ (void)setScriptletFilter:(NSData *)bits {
  if (bits.length == gScriptletFilter.bits.size()) {
    [bits getBytes:gScriptletFilter.bits.data() length:bits.length];
  }
  gScriptletFilter.valid = bits != nil;
}
+ (void)setRequestFilter:(NNCoreRequestFilter)filter {}
+ (void)setResponseCookieGate:(NNCoreResponseCookieGate)gate { gCookieGate = gate; }
+ (void)setResponseFilter:(NNCoreResponseFilter)filter { gResponseFilter = filter; }
+ (void)setBodyFilterGate:(NNCoreBodyFilterGate)gate filter:(NNCoreBodyFilter)filter {
  gBodyGate = gate;
  gBodyFilter = filter;
}
+ (void)setRequestHeaderNames:(NNCoreRequestHeaderNames)names filter:(NNCoreRequestHeaderFilter)filter {
  gHeaderNames = names;
  gHeaderFilter = filter;
}
+ (void)setCnameFilter:(NNCoreCnameFilter)filter { gCnameFilter = filter; }
@end

@interface BlockerTestProtocol : NSURLProtocol
@end
@implementation BlockerTestProtocol
+ (BOOL)canInitWithRequest:(NSURLRequest *)request { return YES; }
+ (NSURLRequest *)canonicalRequestForRequest:(NSURLRequest *)request { return request; }
- (void)startLoading { @synchronized (pending) { [pending addObject:self]; } }
- (void)stopLoading {}
@end

@interface NSURLSessionConfiguration (BlockerTest)
+ (NSURLSessionConfiguration *)blockerTestConfiguration;
@end
@implementation NSURLSessionConfiguration (BlockerTest)
+ (NSURLSessionConfiguration *)blockerTestConfiguration {
  NSURLSessionConfiguration *config = [self blockerTestConfiguration];
  config.protocolClasses = @[BlockerTestProtocol.class];
  return config;
}
@end

static NSBundle *BundleForTest(id, SEL, ...) { return testBundle; }
static void Require(BOOL success, const char *message) {
  if (!success) { fprintf(stderr, "FAIL: %s\n", message); exit(1); }
}
static void Until(BOOL (^condition)(void), const char *message) {
  NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:5];
  while (!condition() && deadline.timeIntervalSinceNow > 0)
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
  Require(condition(), message);
}
static NSURLProtocol *Request(NSString *path, BOOL take) {
  @synchronized (pending) {
    for (NSURLProtocol *request in pending.copy) {
      if (![request.request.URL.path isEqualToString:path]) continue;
      if (take) [pending removeObject:request];
      return request;
    }
  }
  return nil;
}
static NSUInteger RequestCount(NSString *path) {
  @synchronized (pending) {
    NSUInteger count = 0;
    for (NSURLProtocol *request in pending)
      if ([request.request.URL.path isEqualToString:path]) count++;
    return count;
  }
}
static void Respond(NSString *path, NSString *text) {
  NSURLProtocol *request = Request(path, YES);
  Require(request != nil, "expected pending download");
  if (!text) {
    [request.client URLProtocol:request didFailWithError:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorNotConnectedToInternet userInfo:nil]];
    return;
  }
  NSHTTPURLResponse *response = [[NSHTTPURLResponse alloc] initWithURL:request.request.URL statusCode:200 HTTPVersion:@"HTTP/1.1" headerFields:nil];
  [request.client URLProtocol:request didReceiveResponse:response cacheStoragePolicy:NSURLCacheStorageNotAllowed];
  [request.client URLProtocol:request didLoadData:[text dataUsingEncoding:NSUTF8StringEncoding]];
  [request.client URLProtocolDidFinishLoading:request];
}
static BOOL Blocks(const char *url, const char *top = "https://site.example/") {
  return Filter(url, "https://site.example/", top, "image", "GET", nullptr, nullptr);
}
static BOOL PreparedBlocks(const char *url, const char *type, const char *top) {
  const auto &hooks = bay_blocker::kFilterHooks;
  const auto *hop = hooks.prepare(url, url, type, "GET", 0);
  Require(hop != nullptr, "a request was prepared");
  BOOL blocked = hooks.match(hop, url, top, type, nullptr, nullptr);
  hooks.release(hop);
  return blocked;
}
static BOOL Selected(NSString *listId) { return [JSONFrom(bay_lists_selected_ids(Lists())) containsObject:listId]; }
static NSDictionary *SavedSettings() {
  NSData *data = [NSData dataWithContentsOfFile:[Directory() stringByAppendingPathComponent:@"settings.json"]];
  return data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
}
static BOOL StoresAsList(NSData *data) {
  NSString *probe = [testRoot stringByAppendingPathComponent:@"probe"];
  return bay_lists_store(probe.fileSystemRepresentation, "probe", (const uint8_t *)data.bytes, data.length, 0) != -1;
}
static void Setup() {
  NSString *resources = [testRoot stringByAppendingPathComponent:@"Fixture.bundle/Contents/Resources"];
  [NSFileManager.defaultManager createDirectoryAtPath:[resources stringByAppendingPathComponent:@"FilterLists"] withIntermediateDirectories:YES attributes:nil error:nil];
  [@{@"CFBundleIdentifier": @"bay.content-blocker.tests", @"CFBundlePackageType": @"BNDL"} writeToFile:[testRoot stringByAppendingPathComponent:@"Fixture.bundle/Contents/Info.plist"] atomically:YES];
  NSArray *lists = @[
    @{@"id": @"easylist", @"defaultOn": @YES, @"urls": @[@"https://fixture.test/easylist"]},
    @{@"id": @"curben-phishing", @"category": @"security", @"defaultOn": @YES, @"urls": @[@"https://fixture.test/phishing"]},
    @{@"id": @"urlhaus-1", @"category": @"security", @"defaultOn": @YES, @"urls": @[@"https://fixture.test/malware"]},
    @{@"id": @"FRA-0", @"lang": @"fr", @"urls": @[@"https://fixture.test/french"]},
    @{@"id": @"DEU-0", @"lang": @"de", @"urls": @[@"https://fixture.test/german"]}
  ];
  NSData *catalogue = [NSJSONSerialization dataWithJSONObject:@{@"lists": lists} options:0 error:nil];
  [catalogue writeToFile:[resources stringByAppendingPathComponent:@"filter_lists.json"] atomically:YES];
  [@"||ads.example^\n##aside.ad\n##.slot\nsite.example##.local\n! Expires: 4 days\n" writeToFile:[resources stringByAppendingPathComponent:@"FilterLists/easylist.txt"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
  [@"phish.example\n" writeToFile:[resources stringByAppendingPathComponent:@"FilterLists/curben-phishing.txt"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
  [@"||shared.example/malware^$all\n" writeToFile:[resources stringByAppendingPathComponent:@"FilterLists/urlhaus-1.txt"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
  [NSFileManager.defaultManager createDirectoryAtPath:[resources stringByAppendingPathComponent:@"ContentBlocker"] withIntermediateDirectories:YES attributes:nil error:nil];
  [@"[]" writeToFile:[resources stringByAppendingPathComponent:@"ContentBlocker/blocker-resources.json"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
  // A stand-in engine as scripts/gpui/build-app.sh makes one, with a rule of its own to tell it by.
  NSString *made = [testRoot stringByAppendingPathComponent:@"stand-in"];
  const char *rule = "||stand-in.example^\n! Expires: 4 days\n";
  Require(bay_lists_store(made.fileSystemRepresentation, "easylist", (const uint8_t *)rule, strlen(rule), 0) == 1, "the stand-in's list is stored");
  bay_lists_built_free(bay_lists_build(made.fileSystemRepresentation, "[{\"id\":\"easylist\"}]", nullptr, false));
  NSString *key = [NSString stringWithContentsOfFile:[made stringByAppendingPathComponent:@"engine.key"] encoding:NSUTF8StringEncoding error:nil];
  [NSFileManager.defaultManager copyItemAtPath:[made stringByAppendingPathComponent:@"engine.dat"] toPath:[resources stringByAppendingPathComponent:@"FilterLists/engine.dat"] error:nil];
  [JSONText(@{@"format": [key componentsSeparatedByString:@"\n"].firstObject, @"lists": @[@"easylist"]})
      writeToFile:[resources stringByAppendingPathComponent:@"FilterLists/engine.json"] atomically:YES encoding:NSUTF8StringEncoding error:nil];
  testBundle = [NSBundle bundleWithPath:[testRoot stringByAppendingPathComponent:@"Fixture.bundle"]];
  method_setImplementation(class_getClassMethod(NSBundle.class, @selector(mainBundle)), (IMP)BundleForTest);
  method_setImplementation(class_getClassMethod(NSBundle.class, @selector(bundleForClass:)), (IMP)BundleForTest);
  method_exchangeImplementations(class_getClassMethod(NSURLSessionConfiguration.class, @selector(ephemeralSessionConfiguration)), class_getClassMethod(NSURLSessionConfiguration.class, @selector(blockerTestConfiguration)));
  pending = [NSMutableArray array];
  // easylist is on by default; the regional lists follow the machine's languages, so pick them here.
  Require(bay_lists_set_list(Lists(), "FRA-0", true) >= 0 && bay_lists_set_list(Lists(), "DEU-0", false) >= 0,
          "the fixture catalogue loads");
}

// Relaunch from a bundle containing the same lists the fixture just compiled.
static void CheckExactBundle() {
  NSString *bundle = [testBundle.resourcePath stringByAppendingPathComponent:@"FilterLists"];
  NSFileManager *files = NSFileManager.defaultManager;
  NSString *cache = [Directory() stringByAppendingPathComponent:@"engine.dat"];
  NSString *key = [Directory() stringByAppendingPathComponent:@"engine.key"];
  NSString *format = [[NSString stringWithContentsOfFile:key encoding:NSUTF8StringEncoding error:nil]
      componentsSeparatedByString:@"\n"].firstObject;
  NSArray *selected = JSONFrom(bay_lists_selected(Lists()));
  NSDictionary *manifest = @{@"format": format, @"lists": [selected valueForKey:@"id"], @"hosts": [selected valueForKey:@"hosts"]};
  Require([JSONText(manifest) writeToFile:[bundle stringByAppendingPathComponent:@"engine.json"]
                                atomically:YES encoding:NSUTF8StringEncoding error:nil], "bundle manifest staged");
  Require([files copyItemAtPath:[Directory() stringByAppendingPathComponent:@"lists/FRA-0.txt"]
                         toPath:[bundle stringByAppendingPathComponent:@"FRA-0.txt"] error:nil], "regional input staged");
  NSString *engine = [bundle stringByAppendingPathComponent:@"engine.dat"];
  Require([files removeItemAtPath:engine error:nil] && [files moveItemAtPath:cache toPath:engine error:nil] &&
          [files removeItemAtPath:key error:nil], "bundle engine staged without a profile cache");
  gEngine.reset();
  __block BOOL done = NO;
  __block NSUInteger publications = 0;
  id watch = [NSNotificationCenter.defaultCenter addObserverForName:NNCoreContentBlockerChangedNotification
      object:nil queue:nil usingBlock:^(NSNotification *) { ++publications; }];
  Rebuild(YES, ^(NSArray *missing) { Require(!missing.count, "all bundled"); done = YES; });
  Until(^BOOL { return done; }, "exact bundle completes");
  [NSNotificationCenter.defaultCenter removeObserver:watch];
  Require(publications == 1 && ![files fileExistsAtPath:cache], "an identical bundle needs no second build or engine write");
  Require(Blocks("https://ads.example/pixel"), "the default list stays active");
  Require(Blocks("https://regional.example/pixel"), "the downloaded regional list stays active");
  Require(!Blocks("https://stand-in.example/pixel"), "the old stand-in rule is absent");
  puts("PASS: exact bundled rules stay live without a second engine");
}

int main(int argc, char **argv) {
  @autoreleasepool {
    Require(argc == 2, "temporary test directory required");
    testRoot = @(argv[1]);
    Setup();
    __block BOOL initialDone = NO;
    // Which rules each engine that went live had.
    NSMutableArray<NSString *> *engines = [NSMutableArray array];
    id watch = [NSNotificationCenter.defaultCenter addObserverForName:NNCoreContentBlockerChangedNotification object:nil queue:nil usingBlock:^(NSNotification *) {
      [engines addObject:Blocks("https://stand-in.example/pixel") ? @"stand-in" : Blocks("https://ads.example/pixel") ? @"lists" : @"none"];
    }];
    Rebuild(YES, ^(NSArray *missing) { Require(missing.count == 0, "downloaded list is available"); initialDone = YES; });
    Until(^BOOL { return engines.count >= 2 && Request(@"/french", NO) != nil; }, "bundled rules ready while regional download stalls");
    [NSNotificationCenter.defaultCenter removeObserver:watch];
    Require([engines isEqual:@[@"stand-in", @"lists"]], "the stand-in blocks first, then the lists' own engine");
    NSDictionary *stats = StatsDictionary();
    Require([stats[@"readyFrom"] isEqual:@"standIn"] && [stats[@"readyMs"] isKindOfClass:NSNumber.class], "the stats say how blocking started");
    Require(!initialDone && Blocks("https://ads.example/pixel"), "bundled list blocks before regional download completes");
    NSString *child = @"https://child.site.example/";
    auto styles = [&] { return nncore_host::ContentBlockerCosmetics(child, child); };
    auto batch = [&] { return nncore_host::ContentBlockerGenericStyle(child, child, @[@"slot", @"regional"], @[]); };
    NSDictionary *frame = styles();
    Require([frame[@"css"] containsString:@"aside.ad{"] && [frame[@"css"] containsString:@".local{"],
            "shared and site styles reach the frame together");
    Require(!nncore_host::ContentBlockerCosmetics(@"about:blank", child), "non-web frames skip cosmetics");
    Respond(@"/french", @"||regional.example^\nsite.example#@#aside.ad\nsite.example#@#.slot\n##.regional\n! Expires: 4 days\n");
    Until(^BOOL { return initialDone && Blocks("https://regional.example/pixel"); }, "downloaded regional rules apply");
    Require([batch() isEqualToString:@".regional{display:none!important}\n"], "a batch uses the new list and its exceptions");
    Require([styles()[@"css"] isEqualToString:@".local{display:none!important}\n"], "an exception removes a shared rule");
    Require([frame[@"css"] containsString:@"aside.ad{"], "the copied style survives engine replacement");
    puts("PASS: the app's stand-in engine blocks until the lists have compiled");
    puts("PASS: bundled rules load before missing regional lists; downloaded rules are added");
    CheckExactBundle();

    [NNCoreContentBlocker setAllowed:YES onHost:@"site.example" completion:^(NSString *error) { Require(!error, "pause succeeds"); }];
    Require(!styles() && !batch(), "a paused site gets no cosmetic rules");
    Require(!Blocks("https://ads.example/pixel", "https://child.site.example/"), "pause covers subdomains");
    Require(Blocks("https://phish.example/pixel", "https://child.site.example/"), "a site pause keeps phishing protection");
    Require(PreparedBlocks("https://shared.example/malware", "subdocument", "https://site.example/"), "a paused site keeps malware checks");
    [NNCoreContentBlocker setAllowed:NO onHost:@"child.site.example" completion:^(NSString *error) { Require(!error, "resume succeeds"); }];
    Require(Blocks("https://ads.example/pixel"), "resuming a child removes its covering pause");
    [NNCoreContentBlocker setAllowed:YES onHost:@"phish.example" completion:^(NSString *error) { Require(!error, "site pause succeeds"); }];
    Require(nncore_host::ContentBlockerBlocksPage(@"https://phish.example/"), "a pause on the destination cannot skip its warning");
    [NNCoreContentBlocker setAllowed:NO onHost:@"phish.example" completion:^(NSString *error) { Require(!error, "site pause ends"); }];
    Require(!PreparedBlocks("https://ads.example/", "document", nullptr), "a tab pause skips ordinary rules");
    Require(PreparedBlocks("https://phish.example/", "document", nullptr), "a tab pause keeps phishing checks");
    Require(PreparedBlocks("https://shared.example/malware", "script", nullptr), "a tab pause keeps malware checks");
    Require(!PreparedBlocks("https://shared.example/public", "script", nullptr), "URL rules leave unrelated paths alone");
    [NNCoreContentBlocker setEnabled:NO completion:^(NSString *error) { Require(!error, "disable succeeds"); }];
    Require(!styles() && !batch(), "turning off skips both cosmetic lookups");
    Require(!Blocks("https://ads.example/pixel"), "disabled blocker allows requests");
    Require(nncore_host::ContentBlockerBlocksPage(@"https://phish.example/"), "disabling ad blocking keeps phishing warnings");
    Require([NNCoreContentBlocker webKitBlocksPage:@"https://phish.example/" method:@"GET"], "WebKit checks the same security lists");
    Require(![NNCoreContentBlocker webKitBlocksPage:@"https://ads.example/" method:@"GET"], "WebKit's warning excludes ordinary rules");
    Require(PreparedBlocks("https://shared.example/malware", "document", "https://shared.example/"), "malware checks survive global off");
    [NNCoreContentBlocker setPageAllowed:YES onHost:@"phish.example" remember:NO completion:^(NSString *error) { Require(!error, "override succeeds"); }];
    Require(!nncore_host::ContentBlockerBlocksPage(@"https://phish.example/"), "Visit Anyway still works with ad blocking off");
    Require(![NNCoreContentBlocker webKitBlocksPage:@"https://phish.example/" method:@"GET"], "WebKit honors Visit Anyway");
    Require(!PreparedBlocks("https://phish.example/", "document", nullptr), "Visit Anyway still works during a tab pause");
    Require(Blocks("https://phish.example/pixel"), "Visit Anyway does not exempt subresources");
    [NNCoreContentBlocker setPageAllowed:NO onHost:@"phish.example" remember:NO completion:^(NSString *error) { Require(!error, "override ends"); }];
    __block BOOL deselected = NO;
    [NNCoreContentBlocker setList:@"curben-phishing" enabled:NO completion:^(NSString *error) { Require(!error, "phishing turns off"); deselected = YES; }];
    Until(^BOOL { return deselected; }, "security list change applied");
    Require(!nncore_host::ContentBlockerBlocksPage(@"https://phish.example/"), "explicit security opt-out works");
    Require(nncore_host::ContentBlockerBlocksPage(@"https://shared.example/malware"), "other selected security lists remain active");
    [NNCoreContentBlocker setEnabled:YES completion:^(NSString *error) { Require(!error, "enable succeeds"); }];
    Require(Blocks("https://ads.example/pixel"), "re-enabling restores existing rules immediately");
    puts("PASS: pause, resume and enabled state control live requests");

    __block BOOL oldDone = NO, disabledDone = NO, newDone = NO;
    [NNCoreContentBlocker setList:@"DEU-0" enabled:YES completion:^(NSString *) { oldDone = YES; }];
    Until(^BOOL { return Request(@"/german", NO) != nil; }, "first regional download pending");
    [NNCoreContentBlocker setList:@"DEU-0" enabled:NO completion:^(NSString *error) { Require(!error, "list disable succeeds"); disabledDone = YES; }];
    Until(^BOOL { return disabledDone; }, "new selection applied");
    [NNCoreContentBlocker setList:@"DEU-0" enabled:YES completion:^(NSString *error) { Require(!error, "new list enable succeeds"); newDone = YES; }];
    Until(^BOOL { return RequestCount(@"/german") == 2; }, "replacement download pending");
    Respond(@"/german", nil);
    Until(^BOOL { return oldDone; }, "stale failed selection completes");
    Require(Selected(@"DEU-0"), "stale failure cannot disable a newer selection");
    Until(^BOOL { return Request(@"/german", NO) != nil; }, "replacement download remains pending");
    Respond(@"/german", @"||german.example^\n! Expires: 4 days\n");
    Until(^BOOL { return newDone && Blocks("https://german.example/pixel"); }, "newer download applies after stale failure");
    puts("PASS: an older failed download cannot overwrite a newer list selection");

    // A list that can't be downloaded says so, also when another list changed while it was tried.
    __block NSString *slowList = nil, *slowError = nil;
    __block BOOL otherDone = NO;
    [NNCoreContentBlocker addListWithURL:@"https://fixture.test/slow" title:@"Slow" completion:^(NSString *listId, NSString *error) {
      slowList = listId;
      slowError = error;
    }];
    Until(^BOOL { return Request(@"/slow", NO) != nil; }, "custom list download pending");
    [NNCoreContentBlocker setList:@"FRA-0" enabled:NO completion:^(NSString *error) { Require(!error, "another list turns off"); otherDone = YES; }];
    while (RequestCount(@"/slow")) Respond(@"/slow", nil);
    Until(^BOOL {
      while (RequestCount(@"/slow")) Respond(@"/slow", nil);
      return slowList && otherDone;
    }, "both changes finish");
    Require(slowError && !Selected(slowList), "a custom list that couldn't be downloaded is turned off again");
    Require(!Selected(@"FRA-0"), "and the other list's change stays");
    puts("PASS: overlapping list changes each report their own download");

    __block BOOL failedDone = NO;
    Apply(nullptr, gGeneration.load(), ^(BOOL current) { Require(!current, "a failed build isn't applied"); failedDone = YES; });
    Until(^BOOL { return failedDone; }, "a failed build finishes");
    Require(Blocks("https://german.example/pixel"), "a failed build leaves the engine there is");
    puts("PASS: a build that fails keeps the rules in force");

    // A download is a list by its bytes: a decoded prefix can end inside a multibyte character, as Croatian and
    // Vietnamese lists' first 512 bytes do.
    NSMutableData *list = [[@"! Title: " dataUsingEncoding:NSUTF8StringEncoding] mutableCopy];
    while (list.length < 511) [list appendBytes:"a" length:1];
    [list appendData:[@"Lọc quảng cáo\n||ads.example^\n" dataUsingEncoding:NSUTF8StringEncoding]];
    Require(StoresAsList(list), "a list whose first 512 bytes end inside a character is a list");
    Require(!StoresAsList([@"\xef\xbb\xbf  <!doctype html><p>error page</p>" dataUsingEncoding:NSUTF8StringEncoding]),
            "an HTML error page isn't a list");
    puts("PASS: downloads are recognised as lists by their bytes");

    // Rewrites ($removeparam) and scriptlets, from the live engine.
    const char *rules = "$removeparam=fbclid\nnews.example##+js(bay-probe)\n";
    BayBlocker *blocker = bay_blocker_new(&rules, nullptr, 1);
    Require(bay_blocker_use_resources(blocker, "[{\"name\":\"bay-probe.js\",\"kind\":{\"mime\":\"application/javascript\"},"
                                               "\"content\":\"Y29uc29sZS5sb2coMSk=\"}]"),
            "scriptlet resources load");
    gEngine = std::make_shared<Engine>(blocker);
    PublishLive();
    Require(gScriptletFilter.valid && !gScriptletFilter.MayInject("clean.example"), "a clean host skips IPC");
    Require(gScriptletFilter.MayInject("a.news.example"), "a parent rule needs the exact query");
    const char *tracked = "https://news.example/story?id=1&fbclid=abc";
    char *rewrite = nullptr;
    Require(!Filter(tracked, tracked, tracked, "document", "GET", &rewrite, nullptr), "a tracked document isn't blocked");
    Require(rewrite && !strcmp(rewrite, "https://news.example/story?id=1"), "it loads without its tracking parameter");
    free(rewrite);
    char *script = Scriptlets("https://news.example/story", "https://news.example");
    Require(script && strstr(script, "console.log(1)"), "a document gets its site's scriptlets");
    free(script);
    NSString *news = @"https://news.example/story";
    gEngineRunsScriptlets = NO;
    Require([nncore_host::ContentBlockerCosmetics(news, news)[@"script"] containsString:@"console.log(1)"],
            "older engines get scriptlets with the frame");
    gEngineRunsScriptlets = YES;
    Require(!nncore_host::ContentBlockerCosmetics(news, news)[@"script"], "modern engines skip duplicate scriptlets");
    [NNCoreContentBlocker setAllowed:YES onHost:@"news.example" completion:^(NSString *error) { Require(!error, "pause succeeds"); }];
    rewrite = nullptr;
    Filter(tracked, tracked, tracked, "document", "GET", &rewrite, nullptr);
    Require(!rewrite && !Scriptlets("https://news.example/story", "https://news.example"), "a paused site gets neither");
    puts("PASS: allowed documents lose tracking parameters and get scriptlets, except where paused");

    // Popups and $csp, from the live engine.
    const char *policies = "||pop.example^$popup\n||policy.example^$doc,csp=worker-src 'none'\n";
    gEngine = std::make_shared<Engine>(bay_blocker_new(&policies, nullptr, 1));
    PublishLive();
    Require(!gScriptletFilter.MayInject("news.example"), "rebuilding replaces the scriptlet filter");
    nncore::ScriptletFilter probe;
    std::string hosts = "video.*##+js(bay-probe)\n";
    for (size_t n = 1; n <= 48; ++n)
      hosts += std::string(n, 'a') + ".example##+js(bay-probe)\n";
    const char *hostRules = hosts.c_str();
    BayBlocker *other = bay_blocker_new(&hostRules, nullptr, 1);
    Require(bay_blocker_add_scriptlet_hosts(other, probe.bits.data(), probe.bits.size()), "filter export");
    bay_blocker_free(other);
    probe.valid = 1;
    Require(probe.MayInject("sub.video.co.uk"), "entity before a multi-label suffix");
    for (size_t n = 1; n <= 48; ++n)
      Require(probe.MayInject(std::string(n, 'a') + ".example"), "hash agrees with Rust for all word lengths");
    Require(probe.MayInject("odd.example.") && probe.MayInject("a.b.c.d.e.f.g.h.i"), "unusual hosts ask exactly");
    probe.valid = 0;
    Require(probe.MayInject("clean.example"), "an invalidated filter always asks");
    const char *opener = "https://opener.example/";
    Require(Filter("https://pop.example/ad", opener, opener, "popup", "GET", nullptr, nullptr), "a popup rule refuses the page");
    Require(!Filter("https://pop.example/a.png", opener, opener, "image", "GET", nullptr, nullptr), "and not the host's other requests");
    Require(!Filter("https://fine.example/", opener, opener, "popup", "GET", nullptr, nullptr), "another page opens");
    const char *page = "https://policy.example/";
    char *policy = ContentSecurityPolicy(page, page, page, "document");
    Require(policy && !strcmp(policy, "worker-src 'none'"), "a document gets its site's policy");
    free(policy);
    Require(!ContentSecurityPolicy(opener, opener, opener, "document"), "other sites get none");
    [NNCoreContentBlocker setAllowed:YES onHost:@"opener.example" completion:^(NSString *error) { Require(!error, "pause succeeds"); }];
    Require(!Filter("https://pop.example/ad", opener, opener, "popup", "GET", nullptr, nullptr), "a paused opener's popups open");
    [NNCoreContentBlocker setAllowed:YES onHost:@"policy.example" completion:^(NSString *error) { Require(!error, "pause succeeds"); }];
    Require(!ContentSecurityPolicy(page, page, page, "document"), "a paused site gets no policy");
    puts("PASS: popup rules refuse pages a page opens and documents get $csp, except where paused");

    // Response rules: $header and its plain exception, $permissions, ##^responseheader.
    const char *responses = "||cdn.example^$script,header=server:nginx\n@@||cdn.example/ok.js^$script\n\
                             *$doc,permissions=compute-pressure=()\nstream.example##^responseheader(set-cookie)\n";
    gEngine = std::make_shared<Engine>(bay_blocker_new(&responses, nullptr, 1));
    PublishLive();
    Require(gResponseFilter != nullptr, "response rules register a filter");
    const char *asset = "https://cdn.example/ad.js";
    char *answer = gResponseFilter(asset, "https://site.example/", "https://site.example/", "script", "GET", "1.2.3.4",
                                   "[[\"Server\",\"nginx\"]]");
    Require(answer && strstr(answer, "\"blocked\":true"), "a matching response header blocks");
    free(answer);
    const char *allowed = "https://cdn.example/ok.js";
    Require(!gResponseFilter(allowed, "https://site.example/", "https://site.example/", "script", "GET", "1.2.3.4",
                             "[[\"Server\",\"nginx\"]]"),
            "a plain exception allows it");
    const char *policyPage = "https://perms.example/";
    answer = gResponseFilter(policyPage, policyPage, policyPage, "document", "GET", nullptr, "[]");
    Require(answer && strstr(answer, "permissions-policy") && strstr(answer, "compute-pressure=()"),
            "a document gets its Permissions-Policy");
    free(answer);
    const char *stream = "https://stream.example/";
    Require(gCookieGate && !gCookieGate("cdn.example", policyPage), "other response rules skip the cookie client");
    Require(gCookieGate("stream.example", stream) && gCookieGate("sub.stream.example", policyPage),
            "the host and subdomains need the cookie client");
    Require(!gCookieGate("stream.example", opener), "a paused top page skips cookie filtering");
    answer = gResponseFilter(stream, stream, stream, "document", "GET", nullptr, "[[\"Set-Cookie\",\"a=b\"]]");
    Require(answer && strstr(answer, "\"remove\":[\"set-cookie\"]"), "a response header is removed");
    free(answer);
    const auto &hooks = bay_blocker::kFilterHooks;
    const char *site = "https://site.example/";
    int reads = 0;
    auto headers = [](void *context) {
      ++*static_cast<int *>(context);
      return "[[\"Server\",\"nginx\"]]";
    };
    auto *hop = hooks.prepare("https://other.example/app.js", site, "script", "GET", 0);
    Require(!hooks.response(hop, site, nullptr, &reads, headers) && reads == 0,
            "an unrelated response never asks Chromium to serialize its headers");
    hooks.release(hop);
    hop = hooks.prepare(asset, site, "script", "GET", 0);
    answer = hooks.response(hop, site, nullptr, &reads, headers);
    Require(answer && strstr(answer, "\"blocked\":true") && reads == 1, "the redirect target reads headers once");
    free(answer);
    Require(!hooks.response(hop, "https://policy.example/", nullptr, &reads, headers) && reads == 1,
            "a paused site skips headers even with an existing hop");
    hooks.release(hop);
    Require(hooks.discards_cookies(stream, site) && !hooks.discards_cookies(asset, site), "cookie policy is host specific");
    puts("PASS: desktop hooks skip unrelated headers and read matching headers once");
    puts("PASS: cookie policy checks the host without a response JSON round trip");
    const char *plain = "||ads.example^\n";
    gEngine = std::make_shared<Engine>(bay_blocker_new(&plain, nullptr, 1));
    PublishLive();
    Require(gResponseFilter == nullptr, "lists without response rules register none");
    Require(!gCookieGate("stream.example", stream), "a list update drops the old cookie rule");
    puts("PASS: response rules block, add and remove headers, and plain exceptions lift them");

    // Body rules: $replace and HTML filtering, gated per response, and lifted on a paused site.
    Require(gBodyGate == nullptr && gHeaderNames == nullptr, "lists without body or header rules register neither");
    const char *bodies = "||body.example^$replace=/advert/article/g\n\
                          page.example##^script:has-text(tracker)\n\
                          ||headers.example/a.js$script,3p,requestheader=Cookie:*secret*\n\
                          ||tracker.example^\n@@||excepted.example^$cname\n";
    gEngine = std::make_shared<Engine>(bay_blocker_new(&bodies, nullptr, 1));
    PublishLive();
    Require(gBodyGate && gBodyFilter, "body rules register a filter");
    const char *bodyURL = "https://body.example/text";
    const char *top = "https://body.example/";
    Require(gBodyGate(bodyURL, top, top, "xmlhttprequest", "GET", 200, "text/plain", ""), "a matching response is wanted");
    Require(!gBodyGate(bodyURL, top, top, "xmlhttprequest", "GET", 200, "image/png", ""), "a binary one isn't");
    Require(!gBodyGate(bodyURL, top, top, "xmlhttprequest", "GET", 200, "text/plain", "attachment"), "nor a download");
    Require(!gBodyGate("https://other.example/", top, top, "xmlhttprequest", "GET", 200, "text/plain", ""),
            "nor one no rule matches");
    size_t length = 0;
    const char *text = "an advert, an advert";
    uint8_t *filtered = gBodyFilter(bodyURL, top, top, "xmlhttprequest", "GET", "text/plain", (const uint8_t *)text,
                                    strlen(text), &length);
    Require(filtered && std::string((char *)filtered, length) == "an article, an article", "$replace rewrites a body");
    free(filtered);
    Require(!gBodyFilter(bodyURL, top, top, "xmlhttprequest", "GET", "text/plain", (const uint8_t *)"clean", 5, &length) &&
                length == 0,
            "a body nothing matches is left alone");
    const char *pageURL = "https://page.example/";
    const char *html = "<!doctype html><html><head><script>tracker()</script><script>site()</script></head></html>";
    Require(gBodyGate(pageURL, pageURL, pageURL, "document", "GET", 200, "text/html; charset=utf-8", ""),
            "an HTML rule wants a document");
    filtered = gBodyFilter(pageURL, pageURL, pageURL, "document", "GET", "text/html; charset=utf-8", (const uint8_t *)html,
                           strlen(html), &length);
    const std::string document((char *)filtered, length);
    Require(document.find("tracker()") == std::string::npos && document.find("site()") != std::string::npos,
            "HTML filtering removes the element and keeps the rest");
    free(filtered);
    char *names = gHeaderNames("https://headers.example/a.js", "https://site.example/", "https://site.example/", "script", "GET");
    Require(names && !strcmp(names, "[\"cookie\"]"), "$requestheader asks for the header it reads");
    free(names);
    Require(!gHeaderNames("https://headers.example/b.js", "https://site.example/", "https://site.example/", "script", "GET"),
            "and for nothing on other requests");
    Require(gHeaderFilter("https://headers.example/a.js", "https://site.example/", "https://site.example/", "script", "GET",
                          "[[\"Cookie\",\"a=secret\"]]"),
            "a matching header blocks");
    Require(!gHeaderFilter("https://headers.example/a.js", "https://site.example/", "https://site.example/", "script", "GET",
                           "[[\"Cookie\",\"a=b\"]]"),
            "another doesn't");
    Require(gCnameFilter("https://metrics.site.example/a.js", "x.tracker.example", "https://site.example/",
                         "https://site.example/", "script", "GET"),
            "a CNAME of a blocked host blocks");
    Require(!gCnameFilter("https://metrics.excepted.example/a.js", "x.tracker.example", "https://excepted.example/",
                          "https://excepted.example/", "script", "GET"),
            "a $cname exception lifts that for its site");
    Require(!gCnameFilter("https://site.example/", "x.tracker.example", "https://site.example/", "https://site.example/",
                          "document", "GET"),
            "a main frame isn't uncloaked");
    [NNCoreContentBlocker setAllowed:YES onHost:@"body.example" completion:^(NSString *error) { Require(!error, "pause succeeds"); }];
    Require(!gBodyGate(bodyURL, top, top, "xmlhttprequest", "GET", 200, "text/plain", ""), "a paused site's bodies stay");
    length = 123;
    Require(!gBodyFilter(bodyURL, top, top, "xmlhttprequest", "GET", "text/plain", (const uint8_t *)text,
                         strlen(text), &length) && length == 0,
            "pausing after the gate also leaves an in-flight body unchanged");
    length = 123;
    Require(!gBodyFilter(bodyURL, "", "", "xmlhttprequest", "GET", "text/plain", (const uint8_t *)text,
                         strlen(text), &length) && length == 0,
            "an in-flight body also checks its URL when no top frame is available");
    [NNCoreContentBlocker setAllowed:NO onHost:@"body.example" completion:^(NSString *error) { Require(!error, "unpause succeeds"); }];
    gEngine = std::make_shared<Engine>(bay_blocker_new(&plain, nullptr, 1));
    PublishLive();
    Require(gBodyGate == nullptr && gHeaderNames == nullptr, "and they go with their rules");
    puts("PASS: body rules rewrite what they should, $requestheader reads headers and CNAMEs are uncloaked");


    // Visits to pages the lists block.
    const char *pages = "||visit.example^$doc\n||hostonly.example^$all\n";
    gEngine = std::make_shared<Engine>(bay_blocker_new(&pages, nullptr, 1));
    PublishLive();
    Require(nncore_host::ContentBlockerBlocksPage(@"https://visit.example/"), "a $doc rule stops a visit");
    Require(Filter("https://www.hostonly.example/", "https://www.hostonly.example/", "https://www.hostonly.example/", "document", "GET", nullptr, nullptr),
            "and a subdomain of a hostname's rule");
    [NNCoreContentBlocker setPageAllowed:YES onHost:@"visit.example" remember:NO completion:^(NSString *error) { Require(!error, "visit anyway succeeds"); }];
    Require(!nncore_host::ContentBlockerBlocksPage(@"https://www.visit.example/"), "Visit Anyway covers the site");
    Require(![SavedSettings()[@"allowedPages"] containsObject:@"visit.example"], "Visit Anyway isn't saved");
    [NNCoreContentBlocker setPageAllowed:NO onHost:@"www.visit.example" remember:NO completion:^(NSString *error) { Require(!error, "ending it succeeds"); }];
    Require(nncore_host::ContentBlockerBlocksPage(@"https://visit.example/"), "blocking again ends what covers the host");
    [NNCoreContentBlocker setPageAllowed:YES onHost:@"visit.example" remember:YES completion:^(NSString *error) { Require(!error, "always allow succeeds"); }];
    Require([SavedSettings()[@"allowedPages"] containsObject:@"visit.example"], "Always Allow is saved");
    Require(!nncore_host::ContentBlockerBlocksPage(@"https://visit.example/"), "and lifts the block");
    Require(!Filter("https://visit.example/a.js", "https://visit.example/", "https://visit.example/", "document", "GET", nullptr, nullptr), "for documents");
    puts("PASS: visits to blocked pages stop, and Visit Anyway and Always Allow lift only that");
  }
}
