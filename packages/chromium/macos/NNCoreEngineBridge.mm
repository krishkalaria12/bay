#import "NNCoreEngineBridge.h"

#import "NNCoreInternal.h"

#import <dlfcn.h>
#include <mutex>
#include <stdlib.h>
#include <string>
#include <unordered_map>

#include "../../../engine/chromium/src/chrome/browser/bay/public/nn_engine.h"

namespace {

void (^gEventHandler)(NSString *, NSString *);

void *Symbol(const char *name) {
  if (!name) return nullptr;
  // The framework is linked: its exports are fixed for the process's life.
  // Cache lookups (including misses) to avoid repeated RTLD_DEFAULT dyld scans.
  static std::mutex mu;
  static std::unordered_map<std::string, void *> cache;
  std::lock_guard<std::mutex> lock(mu);
  if (auto it = cache.find(name); it != cache.end()) return it->second;
  void *sym = dlsym(RTLD_DEFAULT, name);
  cache.emplace(name, sym);
  return sym;
}

NSString *JSON(id value) {
  NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"{}";
}

void Replied(void *context, const char *json) {
  void (^completion)(NSString *) = (__bridge_transfer void (^)(NSString *))context;
  completion(json ? @(json) : JSON(@{@"error" : @"bad reply from the engine"}));
}

NSString *RealPath(NSString *path) {
  if (!path.length) return path ?: @"";
  const char *fs = path.fileSystemRepresentation;
  static std::mutex mu;
  static std::unordered_map<std::string, NSString *> cache;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (auto it = cache.find(fs); it != cache.end()) return it->second;
  }
  char resolved[PATH_MAX];
  if (!realpath(fs, resolved)) return path;
  NSString *out = @(resolved);
  std::lock_guard<std::mutex> lock(mu);
  if (cache.size() >= 128) cache.clear();
  cache.emplace(fs, out);
  return out;
}

// The app's profile name for a profile directory the engine names.
NSString *ProfileNamed(NSString *dir) {
  NSString *real = RealPath(dir);
  for (NNCoreProfile *profile in nncore_host::LoadedProfiles())
    if (!([profile respondsToSelector:@selector(offTheRecord)] && profile.offTheRecord) && [RealPath(profile.path) isEqualToString:real]) return nncore_host::ProfileName(profile);
  NSString *name = real.lastPathComponent;
  return [name hasPrefix:@"Profile "] ? [name substringFromIndex:8] : @"";
}

NSMutableDictionary<NSString *, NSMutableArray *> *Observers() {
  static NSMutableDictionary *observers = [NSMutableDictionary dictionary];
  return observers;
}

void Dispatch(void *, const char *topic, const char *json) {
  if (!topic) return;
  NSData *data = [@(json ?: "{}") dataUsingEncoding:NSUTF8StringEncoding];
  NSMutableDictionary *payload = [[NSJSONSerialization JSONObjectWithData:data options:0 error:nil] mutableCopy] ?: [NSMutableDictionary dictionary];
  if ([payload[@"profile"] isKindOfClass:NSString.class]) payload[@"profile"] = ProfileNamed(payload[@"profile"]);
  for (void (^observer)(NSDictionary *) in [Observers()[@(topic)] copy]) observer(payload);
  if (gEventHandler) gEventHandler(@(topic), JSON(payload));
}

void InstallSink() {
  static bool installed = false;
  if (installed) return;
  auto sink = (nn_engine_set_event_sink_t)Symbol("nn_engine_set_event_sink");
  if (!sink) return;
  installed = true;
  sink(Dispatch, nullptr);
}

}  // namespace

@implementation NNCoreEngineBridge

+ (void)call:(NSString *)name profile:(NSString *)profile args:(NSString *)args completion:(void (^)(NSString *))completion {
  auto call = (nn_engine_call_t)Symbol(name.UTF8String);
  if (!call) return completion(JSON(@{@"error" : [NSString stringWithFormat:@"the engine has no %@", name]}));
  NSString *data = nncore_host::IsIncognito(profile) ? @"" : (profile ?: @"");
  void (^done)(NSString *) = [completion copy];
  NSString *argsCopy = [args copy];
  nncore_host::WithProfile(data, ^(NNCoreProfile *p) {
    if (!p || !NNCoreHost.isStarted) return done(JSON(@{@"error" : @"profile not loaded"}));
    call(p.path.UTF8String, argsCopy.UTF8String, Replied, (__bridge_retained void *)done);
  });
}

+ (void)callWithSecret:(NSString *)name profile:(NSString *)profile args:(NSMutableData *)args completion:(void (^)(NSString *))completion {
  NSMutableData *secret = args;
  void (^wipe)(void) = ^{
    // Volatile stores: the compiler can't drop them as dead (memset_s needs __STDC_WANT_LIB_EXT1__ before any
    // <string.h>, which the pod's prefix header includes first).
    volatile unsigned char *bytes = (volatile unsigned char *)secret.mutableBytes;
    for (NSUInteger i = 0; i < secret.length; i++) bytes[i] = 0;
  };
  auto call = (nn_engine_call_t)Symbol(name.UTF8String);
  const char *bytes = (const char *)secret.bytes;
  if (!call || nncore_host::IsIncognito(profile) || !secret.length || bytes[secret.length - 1] != 0) {
    wipe();
    return completion(JSON(@{@"error" : !call ? [NSString stringWithFormat:@"the engine has no %@", name]
                                     : nncore_host::IsIncognito(profile) ? @"private profile" : @"bad arguments"}));
  }
  void (^done)(NSString *) = [completion copy];
  nncore_host::WithProfile(profile ?: @"", ^(NNCoreProfile *p) {
    if (!p || !NNCoreHost.isStarted || ([p respondsToSelector:@selector(offTheRecord)] && p.offTheRecord)) {
      wipe();
      return done(JSON(@{@"error" : @"profile not loaded"}));
    }
    // Exports parse their arguments before returning (public/nn_engine.h): the buffer can go now.
    call(p.path.UTF8String, (const char *)secret.mutableBytes, Replied, (__bridge_retained void *)done);
    wipe();
  });
}

+ (void)setEventHandler:(void (^)(NSString *, NSString *))handler {
  gEventHandler = [handler copy];
  InstallSink();
}

+ (void)observe:(NSString *)topic handler:(void (^)(NSDictionary<NSString *, id> *))handler {
  if (!Observers()[topic]) Observers()[topic] = [NSMutableArray array];
  [Observers()[topic] addObject:[handler copy]];
  InstallSink();
}

+ (BOOL)exports:(NSString *)name {
  return Symbol(name.UTF8String) != nullptr;
}

@end
