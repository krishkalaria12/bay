#import "NNCoreServices.h"

#import "NNCoreEngineBridge.h"
#import "NNCoreInternal.h"
#import "NNExtensionPackage.h"

#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#include <cmath>

namespace {

NSDictionary *Parse(NSString *json) {
  NSData *data = [json dataUsingEncoding:NSUTF8StringEncoding];
  id value = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  return [value isKindOfClass:NSDictionary.class] ? value : @{@"error" : @"bad reply from the engine"};
}

NSString *JSON(NSDictionary *value) {
  NSData *data = value ? [NSJSONSerialization dataWithJSONObject:value options:0 error:nil] : nil;
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
}

void (^gExtensionsHandler)(NSString *, NSDictionary *);

void Changed(NSString *profile, NSString *extensionId, NSString *event) {
  if (gExtensionsHandler && extensionId.length)
    gExtensionsHandler(@"changed", @{@"profile" : nncore_host::IsIncognito(profile) ? @"" : (profile ?: @""), @"id" : extensionId, @"event" : event});
}

NSString *ProfileDirectory(NSString *profile) {
  NSString *dir = profile.length && !nncore_host::IsIncognito(profile) ? [@"Profile " stringByAppendingString:profile] : @"Default";
  return [NNCoreHost.dataDirectory stringByAppendingPathComponent:dir];
}

// Where Chrome unpacked a store extension: <profile>/Extensions/<id>/<version>_<n>.
NSString *StoreFolder(NSString *profile, NSString *extensionId, id version) {
  if (!nn::ext::IsExtensionId(extensionId) || ![version isKindOfClass:NSString.class] || ![version length]) return nil;
  NSString *dir = [[ProfileDirectory(profile) stringByAppendingPathComponent:@"Extensions"] stringByAppendingPathComponent:extensionId];
  NSString *prefix = [version stringByAppendingString:@"_"];
  for (NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:dir error:nil])
    if ([name hasPrefix:prefix]) return [dir stringByAppendingPathComponent:name];
  return nil;
}

}  // namespace

@implementation NNCoreServices

+ (void)call:(NSString *)name profile:(NSString *)profile args:(NSDictionary *)args completion:(NNCoreResult)completion {
  [NNCoreEngineBridge call:name profile:profile args:JSON(args) completion:^(NSString *json) { completion(Parse(json)); }];
}

// MARK: Passwords

+ (void)exportPasswords:(NSString *)profile path:(NSString *)path completion:(NNCoreResult)completion {
  void (^run)(NSString *) = ^(NSString *target) {
    if (!target) return completion(@{@"status" : @"cancelled"});
    [self call:@"nn_passwords_export" profile:profile args:@{@"path" : target} completion:^(NSDictionary *result) {
      NSMutableDictionary *answer = [result mutableCopy];
      if ([result[@"status"] isEqual:@"succeeded"]) answer[@"path"] = target;
      completion(answer);
    }];
  };
  if (path.length) return run(path);
  // As packages/cefPatches: the user picks where (a background test instance answers from file-chooser.txt).
  NSSavePanel *panel = [NSSavePanel savePanel];
  panel.nameFieldStringValue = @"Bay Passwords.csv";
  panel.allowedContentTypes = @[ UTTypeCommaSeparatedText ];
  panel.canCreateDirectories = YES;
  panel.message = @"Anyone who can open this file can read your passwords.";
  [panel beginWithCompletionHandler:^(NSModalResponse response) { run(response == NSModalResponseOK ? panel.URL.path : nil); }];
}

// MARK: Extensions

+ (void (^)(NSString *, NSDictionary *))extensionsHandler {
  return gExtensionsHandler;
}

+ (void)setExtensionsHandler:(void (^)(NSString *, NSDictionary *))handler {
  gExtensionsHandler = [handler copy];
}

+ (void)listExtensions:(NSString *)profile completion:(NNCoreResult)completion {
  [self call:@"nn_extensions_list" profile:profile args:nil completion:^(NSDictionary *result) {
    if (result[@"error"]) return completion(result);
    NSArray *infos = result[@"extensions"];
    if (![infos isKindOfClass:NSArray.class]) return completion(@{@"error" : @"Unexpected extension list"});
    NSMutableArray *list = [NSMutableArray array];
    for (NSDictionary *info in infos) {
      if (![info isKindOfClass:NSDictionary.class]) continue;
      NSMutableDictionary *item = [info mutableCopy];
      for (NSString *key in item.allKeys)
        if (item[key] == NSNull.null) item[key] = nil;
      NSString *path = [info[@"path"] isKindOfClass:NSString.class] ? info[@"path"] : nil;
      NSString *folder = path ?: StoreFolder(profile, info[@"id"], info[@"version"]);
      NSDictionary *manifest = folder ? nn::ext::ReadManifest(folder) : nil;
      for (NSString *key in @[ @"popup", @"actionTitle", @"actionIcon", @"sidePanel", @"hasAction" ])
        if (manifest[key]) item[key] = manifest[key];
      item[@"incognitoSplit"] = @([manifest[@"incognitoSplit"] boolValue]);
      for (NSString *key in @[ @"siteAccess", @"optionsUrl", @"path", @"homepageUrl" ])
        if (!item[key]) item[key] = NSNull.null;
      const BOOL fromStore = [info[@"location"] isEqual:@"FROM_STORE"];
      item[@"fromWebStore"] = @(fromStore);
      item[@"webStoreUrl"] = fromStore ? [@"https://chromewebstore.google.com/detail/" stringByAppendingString:info[@"id"]] : NSNull.null;
      [list addObject:item];
    }
    completion(@{@"extensions" : list});
  }];
}

+ (NSDictionary *)inspectUnpacked:(NSString *)path {
  NSMutableDictionary *info = [nn::ext::ReadManifest(path) mutableCopy];
  if (!info[@"error"]) info[@"path"] = path;
  return info;
}

+ (void)run:(NSString *)name profile:(NSString *)profile args:(NSDictionary *)args event:(NSString *)event completion:(NNCoreResult)completion {
  NSString *extensionId = args[@"id"];
  [self call:name profile:profile args:args completion:^(NSDictionary *result) {
    if (event && !result[@"error"]) Changed(profile, extensionId, event);
    completion(result);
  }];
}

+ (void)installExtension:(NSString *)path profile:(NSString *)profile completion:(NNCoreResult)completion {
  [self call:@"nn_extensions_install" profile:profile args:@{@"path" : path ?: @""} completion:^(NSDictionary *result) {
    if ([result[@"id"] isKindOfClass:NSString.class]) Changed(profile, result[@"id"], @"installed");
    completion(result);
  }];
}

+ (void)setExtension:(NSString *)extensionId enabled:(BOOL)enabled profile:(NSString *)profile completion:(NNCoreResult)completion {
  [self run:@"nn_extensions_set_enabled" profile:profile args:@{@"id" : extensionId, @"enabled" : @(enabled)}
      event:enabled ? @"enabled" : @"disabled" completion:completion];
}

+ (void)uninstallExtension:(NSString *)extensionId profile:(NSString *)profile completion:(NNCoreResult)completion {
  [self run:@"nn_extensions_uninstall" profile:profile args:@{@"id" : extensionId} event:@"uninstalled" completion:completion];
}

+ (void)reloadExtension:(NSString *)extensionId profile:(NSString *)profile completion:(NNCoreResult)completion {
  [self run:@"nn_extensions_reload" profile:profile args:@{@"id" : extensionId} event:@"reloaded" completion:completion];
}

+ (void)configureExtension:(NSString *)extensionId profile:(NSString *)profile options:(NSDictionary *)options completion:(NNCoreResult)completion {
  NSMutableDictionary *args = [NSMutableDictionary dictionaryWithObject:extensionId forKey:@"id"];
  for (NSString *key in @[ @"pinned", @"incognito", @"fileAccess", @"siteAccess" ])
    if (options[key]) args[key] = options[key];
  [self run:@"nn_extensions_configure" profile:profile args:args event:@"configured" completion:completion];
}

+ (void)searchEngineList:(NSString *)profile completion:(NNCoreResult)completion {
  [self call:@"nn_search_engines_list" profile:profile args:nil completion:^(NSDictionary *result) {
    if (result[@"error"]) return completion(result);
    completion(@{@"list" : @{@"engines" : result[@"engines"] ?: @[]}});
  }];
}

// MARK: Downloads

void (^gDownloadsHandler)(NSDictionary *);
NSMutableDictionary<NSString *, NSString *> *DownloadProfiles() {
  static NSMutableDictionary *profiles = [NSMutableDictionary dictionary];
  return profiles;
}

+ (void (^)(NSDictionary *))downloadsHandler {
  return gDownloadsHandler;
}

+ (void)setDownloadsHandler:(void (^)(NSDictionary *))handler {
  gDownloadsHandler = [handler copy];
  static bool observing = false;
  if (observing) return;
  observing = true;
  [NNCoreEngineBridge observe:@"downloads.changed"
                      handler:^(NSDictionary *payload) {
                        NSDictionary *download = [payload[@"download"] isKindOfClass:NSDictionary.class] ? payload[@"download"] : nil;
                        if (!download) return;
                        NSMutableDictionary *d = [download mutableCopy];
                        d[@"profile"] = payload[@"profile"] ?: @"";
                        if ([d[@"id"] isKindOfClass:NSString.class]) DownloadProfiles()[d[@"id"]] = d[@"profile"];
                        if (gDownloadsHandler) gDownloadsHandler(d);
                      }];
}

+ (void)watchDownloads:(NSString *)profile {
  // The list starts the profile's events, and reports what's in flight now.
  [self call:@"nn_downloads_list" profile:profile args:nil completion:^(NSDictionary *result) {
    for (NSDictionary *download in [result[@"downloads"] isKindOfClass:NSArray.class] ? result[@"downloads"] : @[]) {
      if (![download isKindOfClass:NSDictionary.class]) continue;
      NSMutableDictionary *d = [download mutableCopy];
      d[@"profile"] = profile ?: @"";
      if ([d[@"id"] isKindOfClass:NSString.class]) DownloadProfiles()[d[@"id"]] = d[@"profile"];
      if (gDownloadsHandler) gDownloadsHandler(d);
    }
  }];
}

// MARK: Site settings

+ (void)siteSettings:(NSString *)profile origin:(NSString *)origin completion:(NNCoreResult)completion {
  [self call:@"nn_site_settings_get" profile:profile args:@{@"origin" : origin ?: @""} completion:^(NSDictionary *result) {
    completion([result[@"settings"] isKindOfClass:NSDictionary.class] ? result[@"settings"] : @{});
  }];
}

+ (void)clearSiteData:(NSString *)profile origin:(NSString *)origin completion:(NNCoreResult)completion {
  [self call:@"nn_site_data_clear" profile:profile args:@{@"origin" : origin ?: @""} completion:^(NSDictionary *result) {
    completion(result[@"error"] ? @{@"cookies" : @NO, @"storage" : @NO} : result);
  }];
}

// MARK: Tasks and components

+ (void)components:(void (^)(NSArray *))completion {
  [self call:@"nn_components_list" profile:@"" args:nil completion:^(NSDictionary *result) {
    completion([result[@"components"] isKindOfClass:NSArray.class] ? result[@"components"] : @[]);
  }];
}

// MARK: Browsing data

+ (void)clearBrowsingData:(NSString *)profile types:(NSArray<NSString *> *)types since:(double)sinceMs completion:(void (^)(NSArray<NSString *> *failed))completion {
  NNCoreProfile *p = nncore_host::LoadedProfile(profile);
  if ([p respondsToSelector:@selector(clearBrowsingData:since:whenDone:)]) {
    [p clearBrowsingData:types since:[NSDate dateWithTimeIntervalSince1970:sinceMs / 1000] whenDone:completion];
    return;
  }
  completion(types);
}

@end
